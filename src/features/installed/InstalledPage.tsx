import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  useRef,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import {
  Activity,
  AlertTriangle,
  ArchiveRestore,
  ArrowDownToLine,
  ArrowUpDown,
  FileArchive,
  FolderOpen,
  FolderPlus,
  Gamepad2,
  HelpCircle,
  Keyboard,
  LayoutGrid,
  Loader2,
  RefreshCw,
  Rows3,
  Star,
  Tag,
  Users,
} from "lucide-react";
import { useNavigate, useSearchParams } from "react-router-dom";

import { Button } from "@/components/ui/Button";
import { CharacterAvatar } from "@/components/ui/CharacterAvatar";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Notice } from "@/components/ui/Notice";
import { Panel } from "@/components/ui/Panel";
import { api } from "@/lib/api";
import { useCharacterCatalog } from "@/lib/characterCatalog";
import { cn } from "@/lib/cn";
import { toUserMessage } from "@/lib/errors";
import { compareModCategories } from "@/lib/modCategoryOrder";
import { useInstallerStore } from "@/store/installer";
import { useLoadoutsStore } from "@/store/loadouts";
import { useModsStore } from "@/store/mods";
import { useSettingsStore } from "@/store/settings";
import { toast } from "@/store/toasts";
import { useUpdatesStore } from "@/store/updates";
import type { InstalledMod, ModScanProgress } from "@/types/mods";
import { BulkActionBar } from "./BulkActionBar";
import { HashConflicts } from "./HashConflicts";
import { HealthPanel } from "./HealthPanel";
import { LoadoutsPanel } from "./LoadoutsPanel";
import { ModCard, ModRow } from "./ModCard";
import { ModDetailPanel } from "./ModDetailPanel";
import { UpdatesPanel } from "./UpdatesPanel";

interface CharacterGroup {
  character: string;
  mods: InstalledMod[];
}

type ViewMode = "grid" | "list";
type ModFilter = "all" | "enabled" | "disabled";
type SortMode = "character" | "favorite" | "name" | "enabled" | "hotkeys";
type ToolTab = "conflicts" | "updates" | "loadouts" | "health";

const VIEW_KEY = "zzmm.installed.view";
const SIZE_KEY = "zzmm.installed.cardSize";
const GROUP_KEY = "zzmm.installed.group";
const SORT_KEY = "zzmm.installed.sort";
const MIN_CARD_SIZE = 200;
const MAX_CARD_SIZE = 360;
/** The slider moves in these steps: five card sizes, no in-between values. */
const CARD_SIZE_TICK = 40;

function readSortMode(): SortMode {
  try {
    const stored = localStorage.getItem(SORT_KEY);
    if (
      stored === "character" ||
      stored === "favorite" ||
      stored === "name" ||
      stored === "enabled" ||
      stored === "hotkeys"
    ) {
      return stored;
    }
  } catch {
    // ignore
  }
  return "character";
}

function readViewMode(): ViewMode {
  try {
    return localStorage.getItem(VIEW_KEY) === "list" ? "list" : "grid";
  } catch {
    return "grid";
  }
}

function readCardSize(): number {
  try {
    const value = Number(localStorage.getItem(SIZE_KEY));
    return Number.isFinite(value) && value >= MIN_CARD_SIZE && value <= MAX_CARD_SIZE
      ? snapCardSize(value)
      : 240;
  } catch {
    return 240;
  }
}

function readGroupByCharacter(): boolean {
  try {
    return localStorage.getItem(GROUP_KEY) === "1";
  } catch {
    return false;
  }
}

function snapCardSize(value: number): number {
  const steps = Math.round((value - MIN_CARD_SIZE) / CARD_SIZE_TICK);
  const snapped = MIN_CARD_SIZE + steps * CARD_SIZE_TICK;
  return Math.min(MAX_CARD_SIZE, Math.max(MIN_CARD_SIZE, snapped));
}

function groupMods(mods: InstalledMod[]): CharacterGroup[] {
  const groups = new Map<string, InstalledMod[]>();

  for (const mod of mods) {
    const character = mod.character.trim() || "Uncategorized";
    const list = groups.get(character) ?? [];
    list.push(mod);
    groups.set(character, list);
  }

  return [...groups.entries()]
    .map(([character, entries]) => ({
      character,
      mods: [...entries].sort((a, b) =>
        a.displayName.localeCompare(b.displayName),
      ),
    }))
    .sort((a, b) => compareModCategories(a.character, b.character));
}

function samePath(a: string | null, b: string | null): boolean {
  if (!a || !b) return false;
  const normalize = (value: string) => value.replace(/[\\/]+$/, "").toLowerCase();
  return normalize(a) === normalize(b);
}

/**
 * Arrow-key navigation inside one visible collection. Cards keep their normal
 * tab order, but Up/Down move a whole row and Left/Right one card, which is
 * what people expect from a library of this size.
 */
function handleCollectionKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
  const target = event.target as HTMLElement;
  if (!target.hasAttribute("data-mod-item")) return;

  const items = Array.from(
    event.currentTarget.querySelectorAll<HTMLElement>("[data-mod-item]"),
  );
  const index = items.indexOf(target);
  if (index < 0) return;

  const columns = Math.max(
    1,
    items.filter((item) => item.offsetTop === items[0].offsetTop).length,
  );

  let next: number;
  switch (event.key) {
    case "ArrowRight":
      next = index + 1;
      break;
    case "ArrowLeft":
      next = index - 1;
      break;
    case "ArrowDown":
      next = index + columns;
      break;
    case "ArrowUp":
      next = index - columns;
      break;
    case "Home":
      next = 0;
      break;
    case "End":
      next = items.length - 1;
      break;
    default:
      return;
  }

  event.preventDefault();
  if (next < 0) next = index;
  if (next >= items.length) next = items.length - 1;
  items[next]?.focus();
}

function ModCollection({
  mods,
  layout,
  busyFolder,
  selectedBaseName,
  checkedFolders,
  onSelect,
  onCheckToggle,
  onToggleFavorite,
  onToggle,
  onOpen,
  onDelete,
}: {
  mods: InstalledMod[];
  layout: ViewMode;
  busyFolder: string | null;
  selectedBaseName: string | null;
  checkedFolders: Set<string>;
  onSelect: (mod: InstalledMod, event: MouseEvent<HTMLElement>) => void;
  onCheckToggle: (mod: InstalledMod, event: MouseEvent<HTMLButtonElement>) => void;
  onToggleFavorite: (mod: InstalledMod) => void;
  onToggle: (mod: InstalledMod, enabled: boolean) => void;
  onOpen: (mod: InstalledMod) => void;
  onDelete: (mod: InstalledMod) => void;
}) {
  const selectionActive = checkedFolders.size > 0;

  if (layout === "grid") {
    return (
      <div
        className="grid gap-3"
        onKeyDown={handleCollectionKeyDown}
        style={{
          // Follows the slider's CSS variable so dragging does not re-render
          // every card; the committed size is only a fallback.
          gridTemplateColumns:
            "repeat(auto-fill, minmax(var(--card-size, 230px), 1fr))",
        }}
      >
        {mods.map((mod) => (
          <ModCard
            key={mod.folderName}
            mod={mod}
            busy={busyFolder === mod.folderName}
            selected={selectedBaseName === mod.baseName}
            checked={checkedFolders.has(mod.folderName)}
            selectionActive={selectionActive}
            onSelect={(event) => onSelect(mod, event)}
            onCheckToggle={(event) => onCheckToggle(mod, event)}
            onToggleFavorite={() => onToggleFavorite(mod)}
            onToggle={(enabled) => onToggle(mod, enabled)}
            onOpen={() => onOpen(mod)}
            onDelete={() => onDelete(mod)}
          />
        ))}
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-1.5" onKeyDown={handleCollectionKeyDown}>
      {mods.map((mod) => (
        <ModRow
          key={mod.folderName}
          mod={mod}
          busy={busyFolder === mod.folderName}
          selected={selectedBaseName === mod.baseName}
          checked={checkedFolders.has(mod.folderName)}
          selectionActive={selectionActive}
          onSelect={(event) => onSelect(mod, event)}
          onCheckToggle={(event) => onCheckToggle(mod, event)}
          onToggleFavorite={() => onToggleFavorite(mod)}
          onToggle={(enabled) => onToggle(mod, enabled)}
          onOpen={() => onOpen(mod)}
          onDelete={() => onDelete(mod)}
        />
      ))}
    </div>
  );
}

/** Placeholder cards for the first scan, so the page does not flash empty. */
function ScanSkeleton({ cardSize }: { cardSize: number }) {
  return (
    <div
      aria-hidden
      className="mt-4 grid gap-3"
      style={{
        gridTemplateColumns: `repeat(auto-fill, minmax(${cardSize}px, 1fr))`,
      }}
    >
      {Array.from({ length: 8 }, (_, index) => (
        <div
          key={index}
          className="overflow-hidden rounded-2xl border border-ink-800 bg-ink-900/80"
        >
          <div className="aspect-[16/10] animate-pulse bg-ink-850 motion-reduce:animate-none" />
          <div className="space-y-2 px-3.5 pb-3.5 pt-3">
            <div className="h-3 w-3/4 animate-pulse rounded bg-ink-800 motion-reduce:animate-none" />
            <div className="h-2.5 w-1/3 animate-pulse rounded bg-ink-800 motion-reduce:animate-none" />
          </div>
        </div>
      ))}
    </div>
  );
}

export function InstalledPage() {
  const view = useSettingsStore((state) => state.view);
  const activeGame = view?.games.find((entry) => entry.active);
  const loadError = useSettingsStore((state) => state.loadError);
  const reloadSettings = useSettingsStore((state) => state.load);

  const pickFolders = useInstallerStore((state) => state.pickFolders);
  const pickArchives = useInstallerStore((state) => state.pickArchives);
  const isInstalling = useInstallerStore((state) => state.isInstalling);

  const updatesAvailableCount = useUpdatesStore(
    (state) =>
      state.result?.updates.filter((item) => item.hasUpdate).length ?? 0,
  );

  const result = useModsStore((state) => state.result);
  const isScanning = useModsStore((state) => state.isScanning);
  const progress = useModsStore((state) => state.progress);
  const scanError = useModsStore((state) => state.scanError);
  const busyFolder = useModsStore((state) => state.busyFolder);
  const scan = useModsStore((state) => state.scan);
  const setModEnabled = useModsStore((state) => state.setEnabled);
  const setModFavorite = useModsStore((state) => state.setFavorite);
  const applyStates = useModsStore((state) => state.applyStates);
  const bulkDelete = useModsStore((state) => state.bulkDelete);
  const bulkSetCharacter = useModsStore((state) => state.bulkSetCharacter);
  const bulkAddTag = useModsStore((state) => state.bulkAddTag);
  const removeMod = useModsStore((state) => state.remove);
  const openModFolder = useModsStore((state) => state.openFolder);
  const loadLoadouts = useLoadoutsStore((state) => state.load);
  const catalog = useCharacterCatalog();

  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();
  const [pendingDelete, setPendingDelete] = useState<InstalledMod | null>(null);
  const [pendingBulkDelete, setPendingBulkDelete] = useState<string[] | null>(null);
  const [selectedBaseName, setSelectedBaseName] = useState<string | null>(null);
  const [checkedFolders, setCheckedFolders] = useState<Set<string>>(() => new Set());
  const lastCheckedRef = useRef<string | null>(null);
  const [dismissedScanError, setDismissedScanError] = useState<string | null>(
    null,
  );
  const [characterFilter, setCharacterFilter] = useState(
    searchParams.get("character") ?? "all",
  );
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const [tagFilter, setTagFilter] = useState<string>("all");
  const [hotkeysOnly, setHotkeysOnly] = useState(false);
  const [conflictsOnly, setConflictsOnly] = useState(false);
  const [uncategorizedOnly, setUncategorizedOnly] = useState(false);
  const [sortMode, setSortMode] = useState<SortMode>(readSortMode);
  const [viewMode, setViewMode] = useState<ViewMode>(readViewMode);
  const [cardSize, setCardSize] = useState<number>(readCardSize);
  const pageRef = useRef<HTMLDivElement>(null);

  // A drag used to push every pixel through React state, which re-rendered the
  // whole library for each step and felt sticky. The grid follows a CSS
  // variable that is written straight to the DOM while dragging; the committed
  // state (and localStorage) only updates when the drag ends.
  const previewCardSize = useCallback((value: number) => {
    const root = pageRef.current;
    if (!root) return;
    root.style.setProperty("--card-size", `${value}px`);
    root.style.setProperty(
      "--slider-fill",
      `${((value - MIN_CARD_SIZE) / (MAX_CARD_SIZE - MIN_CARD_SIZE)) * 100}%`,
    );
  }, []);
  const [groupByCharacter, setGroupByCharacter] = useState<boolean>(
    readGroupByCharacter,
  );
  const [tool, setTool] = useState<ToolTab | null>(null);

  // The sidebar owns the primary library filters. Reading them from the URL
  // keeps the sidebar, deep links, and this page in sync.
  const query = searchParams.get("q") ?? "";
  const stateParam = searchParams.get("state");
  const filter: ModFilter =
    stateParam === "enabled" || stateParam === "disabled" ? stateParam : "all";

  const chooseCharacter = useCallback(
    (value: string) => {
      setCharacterFilter(value);
      const next = new URLSearchParams(searchParams);
      if (value === "all") next.delete("character");
      else next.set("character", value);
      setSearchParams(next, { replace: true });
    },
    [searchParams, setSearchParams],
  );

  // Sidebar character links deep-link into this filter.
  useEffect(() => {
    setCharacterFilter(searchParams.get("character") ?? "all");
  }, [searchParams]);

  const modsDir = view?.settings.modsDir ?? null;
  const folderValid = view?.modsDirState.valid ?? false;
  const currentResult =
    result && samePath(result.modsDir, modsDir) ? result : null;
  const allMods = currentResult?.mods ?? [];

  useEffect(() => {
    try {
      localStorage.setItem(VIEW_KEY, viewMode);
    } catch {
      // Private browsing / storage disabled: keep the in-memory preference.
    }
  }, [viewMode]);

  useEffect(() => {
    try {
      localStorage.setItem(SIZE_KEY, String(cardSize));
    } catch {
      // Private browsing / storage disabled: keep the in-memory preference.
    }
  }, [cardSize]);

  useEffect(() => {
    try {
      localStorage.setItem(GROUP_KEY, groupByCharacter ? "1" : "0");
    } catch {
      // Private browsing / storage disabled: keep the in-memory preference.
    }
  }, [groupByCharacter]);

  useEffect(() => {
    try {
      localStorage.setItem(SORT_KEY, sortMode);
    } catch {
      // ignore
    }
  }, [sortMode]);

  const filteredMods = useMemo(() => {
    const needle = query.trim().toLowerCase();

    return allMods.filter((mod) => {
      if (filter === "enabled" && !mod.enabled) return false;
      if (filter === "disabled" && mod.enabled) return false;
      if (
        characterFilter !== "all" &&
        (mod.character.trim() || "Uncategorized") !== characterFilter
      ) {
        return false;
      }
      if (favoritesOnly && !mod.favorite) return false;
      if (
        tagFilter !== "all" &&
        !mod.tags.some((t) => t.toLowerCase() === tagFilter.toLowerCase())
      ) {
        return false;
      }
      if (hotkeysOnly && mod.hotkeyCount === 0) return false;
      if (conflictsOnly && !mod.hasConflict) return false;
      if (
        uncategorizedOnly &&
        (mod.character.trim() || "Uncategorized") !== "Uncategorized"
      ) {
        return false;
      }
      if (!needle) return true;
      return (
        mod.displayName.toLowerCase().includes(needle) ||
        mod.folderName.toLowerCase().includes(needle) ||
        mod.character.toLowerCase().includes(needle) ||
        mod.tags.some((tag) => tag.toLowerCase().includes(needle))
      );
    });
  }, [
    allMods,
    characterFilter,
    conflictsOnly,
    favoritesOnly,
    filter,
    hotkeysOnly,
    query,
    tagFilter,
    uncategorizedOnly,
  ]);

  const characters = useMemo(() => {
    const seen = new Set<string>();
    for (const mod of allMods) {
      seen.add(mod.character.trim() || "Uncategorized");
    }

    return [...seen].sort(compareModCategories);
  }, [allMods]);

  const favoriteMods = useMemo(
    () => allMods.filter((mod) => mod.favorite).length,
    [allMods],
  );
  const availableTags = useMemo(() => {
    const seen = new Map<string, string>();
    for (const mod of allMods) {
      for (const tag of mod.tags) {
        const key = tag.toLowerCase();
        if (!seen.has(key)) seen.set(key, tag);
      }
    }
    return [...seen.values()].sort((a, b) => a.localeCompare(b));
  }, [allMods]);
  const characterOptions = useMemo(() => {
    const seen = new Set<string>();
    const names: string[] = [];
    const add = (value: string) => {
      const trimmed = value.trim();
      if (!trimmed || trimmed === "Uncategorized" || seen.has(trimmed)) return;
      seen.add(trimmed);
      names.push(trimmed);
    };
    for (const entry of catalog) {
      if (entry.kind !== "system") add(entry.name);
    }
    for (const item of allMods) add(item.character);
    return names.sort(compareModCategories);
  }, [allMods, catalog]);

  const hotkeyMods = useMemo(
    () => allMods.filter((mod) => mod.hotkeyCount > 0).length,
    [allMods],
  );
  const conflictMods = useMemo(
    () => allMods.filter((mod) => mod.hasConflict).length,
    [allMods],
  );
  const uncategorizedMods = useMemo(
    () =>
      allMods.filter(
        (mod) => (mod.character.trim() || "Uncategorized") === "Uncategorized",
      ).length,
    [allMods],
  );

  // Counts in the header follow the active filters, so "enabled / disabled"
  // never contradicts the number of mods actually on screen.
  const filteredEnabledCount = useMemo(
    () => filteredMods.filter((mod) => mod.enabled).length,
    [filteredMods],
  );

  const groups = useMemo(() => groupMods(filteredMods), [filteredMods]);

  const flatMods = useMemo(
    () =>
      [...filteredMods].sort((a, b) => {
        if (sortMode === "favorite") {
          if (a.favorite !== b.favorite) return a.favorite ? -1 : 1;
          return a.displayName.localeCompare(b.displayName);
        }
        if (sortMode === "name") {
          return a.displayName.localeCompare(b.displayName);
        }
        if (sortMode === "enabled") {
          if (a.enabled !== b.enabled) return a.enabled ? -1 : 1;
          return a.displayName.localeCompare(b.displayName);
        }
        if (sortMode === "hotkeys") {
          if (b.hotkeyCount !== a.hotkeyCount) {
            return b.hotkeyCount - a.hotkeyCount;
          }
          return a.displayName.localeCompare(b.displayName);
        }
        const aCharacter = a.character.trim() || "Uncategorized";
        const bCharacter = b.character.trim() || "Uncategorized";
        if (aCharacter !== bCharacter) {
          return compareModCategories(aCharacter, bCharacter);
        }
        return a.displayName.localeCompare(b.displayName);
      }),
    [filteredMods, sortMode],
  );

  const orderedVisibleMods = useMemo(
    () =>
      groupByCharacter
        ? groups.flatMap((group) => group.mods)
        : flatMods,
    [groupByCharacter, groups, flatMods],
  );

  // A character override or rescan can remove the selected group.
  useEffect(() => {
    if (allMods.length === 0 || characterFilter === "all") return;
    if (!characters.includes(characterFilter)) chooseCharacter("all");
  }, [allMods.length, characterFilter, characters, chooseCharacter]);

  // Prune stale bulk selections after rescans/renames/deletes.
  useEffect(() => {
    setCheckedFolders((current) => {
      if (current.size === 0) return current;
      const present = new Set(allMods.map((mod) => mod.folderName));
      const next = new Set<string>();
      for (const folder of current) {
        if (present.has(folder)) next.add(folder);
      }
      return next.size === current.size ? current : next;
    });
  }, [allMods]);

  // Escape clears active multi-select when detail panel is closed.
  useEffect(() => {
    if (checkedFolders.size === 0 || selectedBaseName !== null) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setCheckedFolders(new Set());
        lastCheckedRef.current = null;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [checkedFolders.size, selectedBaseName]);

  const toggleBulkFolder = useCallback(
    (mod: InstalledMod, shiftKey: boolean) => {
      setCheckedFolders((current) => {
        const next = new Set(current);
        if (shiftKey && lastCheckedRef.current) {
          const anchor = orderedVisibleMods.findIndex(
            (item) => item.folderName === lastCheckedRef.current,
          );
          const target = orderedVisibleMods.findIndex(
            (item) => item.folderName === mod.folderName,
          );
          if (anchor >= 0 && target >= 0) {
            const [lo, hi] = anchor < target ? [anchor, target] : [target, anchor];
            for (let i = lo; i <= hi; i += 1) {
              next.add(orderedVisibleMods[i].folderName);
            }
            return next;
          }
        }
        if (next.has(mod.folderName)) next.delete(mod.folderName);
        else next.add(mod.folderName);
        lastCheckedRef.current = mod.folderName;
        return next;
      });
    },
    [orderedVisibleMods],
  );

  const handleCardSelect = useCallback(
    (mod: InstalledMod, event: MouseEvent<HTMLElement>) => {
      if (event.shiftKey || event.ctrlKey || event.metaKey || checkedFolders.size > 0) {
        event.preventDefault();
        toggleBulkFolder(mod, event.shiftKey);
        return;
      }
      setSelectedBaseName(mod.baseName);
    },
    [checkedFolders.size, toggleBulkFolder],
  );

  const hasActiveFilters =
    query.trim().length > 0 ||
    filter !== "all" ||
    characterFilter !== "all" ||
    favoritesOnly ||
    tagFilter !== "all" ||
    hotkeysOnly ||
    conflictsOnly ||
    uncategorizedOnly;

  const clearFilters = () => {
    const next = new URLSearchParams(searchParams);
    next.delete("q");
    next.delete("state");
    next.delete("character");
    setSearchParams(next, { replace: true });
    setFavoritesOnly(false);
    setTagFilter("all");
    setHotkeysOnly(false);
    setConflictsOnly(false);
    setUncategorizedOnly(false);
  };

  // The base name is stable across enable/disable renames, so the panel stays
  // open when the DISABLED_ prefix is added or removed.
  const selectedMod = selectedBaseName
    ? (allMods.find((mod) => mod.baseName === selectedBaseName) ?? null)
    : null;

  useEffect(() => {
    if (!selectedBaseName) return;
    if (!allMods.some((mod) => mod.baseName === selectedBaseName)) {
      setSelectedBaseName(null);
    }
  }, [allMods, selectedBaseName]);

  useEffect(() => {
    if (modsDir && folderValid) void scan();
  }, [modsDir, folderValid, scan]);

  // Conflicts stay behind the toolbar tab; the count is enough to make them
  // discoverable without pushing the library down on every visit.
  const conflictCount = currentResult?.conflicts.length ?? 0;

  return (
    <div
      ref={pageRef}
      className="mx-auto w-full max-w-[1500px] px-8 py-8"
      style={
        {
          "--card-size": `${cardSize}px`,
          "--slider-fill": `${
            ((cardSize - MIN_CARD_SIZE) / (MAX_CARD_SIZE - MIN_CARD_SIZE)) * 100
          }%`,
        } as CSSProperties
      }
    >
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5">
            <h1 className="font-display text-[21px] font-semibold tracking-tight text-zinc-50">
              Installed
            </h1>
            <p className="text-[12px] text-zinc-500">
              {currentResult
                ? hasActiveFilters
                  ? `${filteredMods.length} of ${allMods.length} mods · ${filteredEnabledCount} enabled · ${filteredMods.length - filteredEnabledCount} disabled`
                  : `${allMods.length} ${allMods.length === 1 ? "mod" : "mods"} · ${currentResult.enabledCount} enabled · ${currentResult.disabledCount} disabled`
                : `Manage the mods ${activeGame?.id ?? "XXMI"} loads from your Mods folder.`}
            </p>
          </div>
          {hasActiveFilters ? (
            <p className="mt-1 text-[11px] text-zinc-600">
              Filtered by{" "}
              {[
                query.trim() ? `“${query.trim()}”` : null,
                filter === "all"
                  ? null
                  : filter === "enabled"
                    ? "enabled only"
                    : "disabled only",
                characterFilter !== "all" ? characterFilter : null,
                favoritesOnly ? "favorites" : null,
                tagFilter !== "all" ? `tag:${tagFilter}` : null,
                hotkeysOnly ? "with hotkeys" : null,
                conflictsOnly ? "with conflicts" : null,
                uncategorizedOnly ? "uncategorized" : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          ) : null}
        </div>

        <div className="flex flex-wrap shrink-0 gap-1.5">
          <Button
            size="sm"
            variant="primary"
            onClick={() => void pickFolders()}
            disabled={!folderValid || isInstalling}
            title="Copy unpacked mod folder(s) into the active Mods directory"
          >
            <FolderPlus className="h-3.5 w-3.5" aria-hidden />
            Install folder
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={() => void pickArchives()}
            disabled={!folderValid || isInstalling}
            title="Extract .zip, .7z, or .rar mod archive(s) into the Mods directory"
          >
            <FileArchive className="h-3.5 w-3.5" aria-hidden />
            Install archive
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => void openModFolder()}
            disabled={!folderValid}
          >
            <FolderOpen className="h-3.5 w-3.5" aria-hidden />
            Open folder
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={() => void scan()}
            loading={isScanning}
            disabled={!folderValid}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden />
            Rescan
          </Button>
        </div>
      </header>

{!view ? (
        <Panel
          className="mt-6"
          eyebrow={loadError ? "Unavailable" : "Loading"}
          title={
            loadError ? "Could not read settings" : "Reading local configuration"
          }
          action={
            loadError ? (
              <Button
                size="sm"
                variant="outline"
                onClick={() => void reloadSettings()}
              >
                Try again
              </Button>
            ) : undefined
          }
        >
          {loadError ? (
            <p className="max-w-xl text-[12px] leading-relaxed text-zinc-500">
              {loadError}
            </p>
          ) : (
            <div className="flex items-center gap-3 py-4 text-[12px] text-zinc-400">
              <Loader2
                className="h-4 w-4 animate-spin text-acid-400"
                aria-hidden
              />
              Reading local configuration...
            </div>
          )}
        </Panel>
      ) : !modsDir || !folderValid ? (
        <Panel
          className="mt-6"
          eyebrow="Not linked"
          title={modsDir ? "Mods folder unavailable" : "No Mods folder configured"}
        >
          <div className="flex flex-col items-start gap-3">
            <p className="max-w-xl text-[12px] leading-relaxed text-zinc-500">
              {modsDir
                ? view.modsDirState.message ??
                  "The configured Mods folder cannot be read."
                : "Eous reads the Mods folder of the active game. Link it once and this page will fill in automatically."}
            </p>
            <Button variant="primary" onClick={() => navigate("/settings")}>
              Open settings
            </Button>
          </div>
        </Panel>
      ) : (
        <>
          <div className="sticky top-0 z-20 -mx-8 mt-4 border-b border-ink-800/70 bg-ink-950/90 px-8 py-2 backdrop-blur">
            <div className="flex flex-wrap items-center gap-1.5">
              {favoriteMods > 0 || favoritesOnly ? (
                <FilterChip
                  active={favoritesOnly}
                  label="Favorites"
                  count={favoriteMods}
                  hint="Show pinned favorite mods"
                  onClick={() => setFavoritesOnly((current) => !current)}
                >
                  <Star
                    className={cn(
                      "h-3.5 w-3.5",
                      favoritesOnly && "fill-amber-300 text-amber-300",
                    )}
                    aria-hidden
                  />
                </FilterChip>
              ) : null}

              {availableTags.length > 0 ? (
                <label className="inline-flex h-9 items-center gap-1.5 rounded-lg border border-ink-700 bg-ink-900 px-2.5 text-[11px] text-zinc-400">
                  <Tag className="h-3.5 w-3.5 text-zinc-500" aria-hidden />
                  <select
                    aria-label="Filter by tag"
                    value={tagFilter}
                    onChange={(event) => setTagFilter(event.target.value)}
                    className="cursor-pointer bg-ink-900 text-[11px] text-zinc-300 focus:outline-none"
                  >
                    <option value="all">All tags</option>
                    {availableTags.map((tag) => (
                      <option key={tag} value={tag}>
                        {tag}
                      </option>
                    ))}
                  </select>
                </label>
              ) : null}

              <FilterChip
                active={hotkeysOnly}
                label="Hotkeys"
                count={hotkeyMods}
                hint="Show only mods that bind hotkeys"
                onClick={() => setHotkeysOnly((current) => !current)}
              >
                <Keyboard className="h-3.5 w-3.5" aria-hidden />
              </FilterChip>

              {conflictMods > 0 ? (
                <FilterChip
                  active={conflictsOnly}
                  label="Conflicting"
                  count={conflictMods}
                  hint="Filter library to mods with hash conflicts"
                  onClick={() => setConflictsOnly((current) => !current)}
                  tone="hot"
                >
                  <AlertTriangle className="h-3.5 w-3.5" aria-hidden />
                </FilterChip>
              ) : null}

              {uncategorizedMods > 0 ? (
                <FilterChip
                  active={uncategorizedOnly}
                  label="Uncategorized"
                  count={uncategorizedMods}
                  hint="Show mods without an identified character"
                  onClick={() => setUncategorizedOnly((current) => !current)}
                >
                  <HelpCircle className="h-3.5 w-3.5" aria-hidden />
                </FilterChip>
              ) : null}

              {hasActiveFilters ? (
                <button
                  type="button"
                  onClick={clearFilters}
                  className="h-8 rounded-lg px-2 text-[11px] text-zinc-500 transition-colors hover:bg-ink-900 hover:text-zinc-300"
                >
                  Reset
                </button>
              ) : null}

              <span
                aria-hidden
                className="mx-1 hidden h-4 w-px bg-ink-800 sm:block"
              />

              <ToolTabButton
                active={tool === "updates"}
                onClick={() =>
                  setTool((current) =>
                    current === "updates" ? null : "updates",
                  )
                }
              >
                <ArrowDownToLine className="h-3.5 w-3.5" aria-hidden />
                Updates
                {updatesAvailableCount > 0 ? (
                  <span className="rounded-full bg-acid-400/15 px-1.5 py-0.5 font-mono text-[10px] leading-none text-acid-300">
                    {updatesAvailableCount}
                  </span>
                ) : null}
              </ToolTabButton>
              <ToolTabButton
                active={tool === "loadouts"}
                onClick={() =>
                  setTool((current) =>
                    current === "loadouts" ? null : "loadouts",
                  )
                }
              >
                <ArchiveRestore className="h-3.5 w-3.5" aria-hidden />
                Loadouts
              </ToolTabButton>
              <ToolTabButton
                active={tool === "health"}
                onClick={() =>
                  setTool((current) =>
                    current === "health" ? null : "health",
                  )
                }
              >
                <Activity className="h-3.5 w-3.5" aria-hidden />
                Health
              </ToolTabButton>
              {conflictCount > 0 ? (
                <ToolTabButton
                  active={tool === "conflicts"}
                  tone="hot"
                  onClick={() =>
                    setTool((current) =>
                      current === "conflicts" ? null : "conflicts",
                    )
                  }
                >
                  <AlertTriangle className="h-3.5 w-3.5" aria-hidden />
                  Resolve
                  <span className="rounded-full bg-hot-500/15 px-1.5 py-0.5 font-mono text-[10px] leading-none text-hot-400">
                    {conflictCount}
                  </span>
                </ToolTabButton>
              ) : null}

              <div className="ml-auto flex items-center gap-1.5 pl-2">
                {!groupByCharacter ? (
                  <label className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-ink-700 bg-ink-900 px-2 text-[11px] text-zinc-400">
                    <ArrowUpDown className="h-3 w-3 text-zinc-500" aria-hidden />
                    <select
                      aria-label="Sort mods"
                      value={sortMode}
                      onChange={(event) =>
                        setSortMode(event.target.value as SortMode)
                      }
                      className="cursor-pointer bg-ink-900 text-[11px] text-zinc-300 focus:outline-none"
                    >
                      <option value="character">Character</option>
                      <option value="favorite">Favorites first</option>
                      <option value="name">Name A–Z</option>
                      <option value="enabled">Enabled first</option>
                      <option value="hotkeys">Most hotkeys</option>
                    </select>
                  </label>
                ) : null}

                <button
                  type="button"
                  onClick={() => setGroupByCharacter((current) => !current)}
                  aria-pressed={groupByCharacter}
                  title="Group by character"
                  className={cn(
                    "inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-[11px] font-medium transition-colors duration-150",
                    groupByCharacter
                      ? "border-acid-400/50 bg-acid-400/10 text-acid-300"
                      : "border-ink-700 bg-ink-900 text-zinc-500 hover:border-ink-500 hover:text-zinc-300",
                  )}
                >
                  <Users className="h-3.5 w-3.5" aria-hidden />
                  <span className="hidden lg:inline">Group</span>
                </button>

                <label
                  className={cn(
                    "hidden items-center gap-2 md:flex",
                    viewMode === "list" && "opacity-40",
                  )}
                  title="Card size"
                >
                  <span className="text-[10px] uppercase tracking-[0.14em] text-zinc-600">
                    Size
                  </span>
                  <input
                    type="range"
                    min={MIN_CARD_SIZE}
                    max={MAX_CARD_SIZE}
                    step={CARD_SIZE_TICK}
                    defaultValue={cardSize}
                    onInput={(event) =>
                      previewCardSize(Number(event.currentTarget.value))
                    }
                    onPointerUp={(event) =>
                      setCardSize(Number(event.currentTarget.value))
                    }
                    onKeyUp={(event) =>
                      setCardSize(Number(event.currentTarget.value))
                    }
                    onBlur={(event) =>
                      setCardSize(Number(event.currentTarget.value))
                    }
                    disabled={viewMode === "list"}
                    aria-label="Card size"
                    aria-valuetext={`${cardSize} pixels`}
                    className="size-slider w-28 cursor-pointer"
                  />
                </label>

                <div className="flex items-center rounded-lg border border-ink-700 bg-ink-900 p-0.5">
                  <ViewButton
                    active={viewMode === "grid"}
                    label="Grid view"
                    onClick={() => setViewMode("grid")}
                  >
                    <LayoutGrid className="h-3.5 w-3.5" aria-hidden />
                  </ViewButton>
                  <ViewButton
                    active={viewMode === "list"}
                    label="List view"
                    onClick={() => setViewMode("list")}
                  >
                    <Rows3 className="h-3.5 w-3.5" aria-hidden />
                  </ViewButton>
                </div>
              </div>
            </div>

            {isScanning ? <ScanProgressBar progress={progress} /> : null}
          </div>

          {scanError && dismissedScanError !== scanError ? (
            <Notice
              className="mt-5"
              title="Could not read the Mods folder"
              message={scanError}
              onDismiss={() => setDismissedScanError(scanError)}
              action={
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => void scan()}
                >
                  Try again
                </Button>
              }
            />
          ) : null}

          {currentResult ? (
            <>
              {/* Kept mounted so the one-per-session update check still runs. */}
              <div className={cn("mt-3", tool === "updates" ? "" : "hidden")}>
                <UpdatesPanel enabled={folderValid} />
              </div>
              <div className={cn("mt-3", tool === "loadouts" ? "" : "hidden")}>
                <LoadoutsPanel enabled={folderValid} />
              </div>
              {tool === "health" ? (
                <div className="mt-3">
                  <HealthPanel
                    enabled={folderValid}
                    busyFolder={busyFolder}
                    onInspect={(baseName) => setSelectedBaseName(baseName)}
                    onDisable={(folderName) => setModEnabled(folderName, false)}
                    onOpenFolder={(folderName) => void openModFolder(folderName)}
                  />
                </div>
              ) : null}
              {conflictCount > 0 ? (
                <div
                  className={cn(
                    "mt-3",
                    tool === "conflicts" ? "" : "hidden",
                  )}
                >
                  <HashConflicts
                    conflicts={currentResult.conflicts}
                    mods={allMods}
                    busyFolder={busyFolder}
                    onInspect={(baseName) => setSelectedBaseName(baseName)}
                    onDisable={(folderName) => setModEnabled(folderName, false)}
                  />
                </div>
              ) : null}

              {allMods.length === 0 ? (
                <Panel className="mt-6" eyebrow="Empty" title="No mods found yet">
                  <div className="flex flex-col items-center gap-3 py-8 text-center">
                    <Gamepad2 className="h-8 w-8 text-zinc-700" aria-hidden />
                    <p className="max-w-md text-[12px] leading-relaxed text-zinc-500">
                      This folder has no mod subfolders. Drag unpacked mod
                      folders or .zip, .7z, or .rar archives anywhere into the
                      window, or install one below.
                    </p>
                    <div className="flex flex-wrap justify-center gap-2">
                      <Button
                        variant="primary"
                        onClick={() => void pickFolders()}
                        disabled={isInstalling}
                      >
                        <FolderPlus className="h-3.5 w-3.5" aria-hidden />
                        Install folder
                      </Button>
                      <Button
                        variant="outline"
                        onClick={() => void pickArchives()}
                        disabled={isInstalling}
                      >
                        <FileArchive className="h-3.5 w-3.5" aria-hidden />
                        Install archive
                      </Button>
                      <Button
                        variant="ghost"
                        onClick={() => void openModFolder()}
                      >
                        <FolderOpen className="h-3.5 w-3.5" aria-hidden />
                        Open Mods folder
                      </Button>
                    </div>
                  </div>
                </Panel>
              ) : filteredMods.length === 0 ? (
                <Panel
                  className="mt-6"
                  eyebrow="No matches"
                  title="Nothing matches your filters"
                  action={
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={clearFilters}
                    >
                      Clear filters
                    </Button>
                  }
                >
                  <p className="text-[12px] leading-relaxed text-zinc-500">
                    Try a different name, character, or enabled state.
                  </p>
                </Panel>
              ) : (
                <div className="mt-4 pb-10">
                  {groupByCharacter ? (
                    <div className="space-y-5">
                      {groups.map((group) => (
                        <section key={group.character}>
                          <div className="mb-2 flex items-center gap-2">
                            <CharacterAvatar
                              character={group.character}
                              active
                            />
                            <h2 className="text-[11px] font-medium uppercase tracking-[0.14em] text-zinc-400">
                              {group.character}
                            </h2>
                            <span className="font-mono text-[10px] text-zinc-600">
                              {group.mods.length}
                            </span>
                            <span
                              aria-hidden
                              className="h-px flex-1 bg-ink-800/70"
                            />
                          </div>

                          <ModCollection
                            mods={group.mods}
                            layout={viewMode}
                            busyFolder={busyFolder}
                            selectedBaseName={selectedBaseName}
                            checkedFolders={checkedFolders}
                            onSelect={handleCardSelect}
                            onCheckToggle={(mod, event) =>
                              toggleBulkFolder(mod, event.shiftKey)
                            }
                            onToggleFavorite={(mod) =>
                              void setModFavorite(mod.folderName, !mod.favorite)
                            }
                            onToggle={(mod, enabled) =>
                              void setModEnabled(mod.folderName, enabled)
                            }
                            onOpen={(mod) => void openModFolder(mod.folderName)}
                            onDelete={(mod) => setPendingDelete(mod)}
                          />
                        </section>
                      ))}
                    </div>
                  ) : (
                    <ModCollection
                      mods={flatMods}
                      layout={viewMode}
                      busyFolder={busyFolder}
                      selectedBaseName={selectedBaseName}
                      checkedFolders={checkedFolders}
                      onSelect={handleCardSelect}
                      onCheckToggle={(mod, event) =>
                        toggleBulkFolder(mod, event.shiftKey)
                      }
                      onToggleFavorite={(mod) =>
                        void setModFavorite(mod.folderName, !mod.favorite)
                      }
                      onToggle={(mod, enabled) =>
                        void setModEnabled(mod.folderName, enabled)
                      }
                      onOpen={(mod) => void openModFolder(mod.folderName)}
                      onDelete={(mod) => setPendingDelete(mod)}
                    />
                  )}

                  {hasActiveFilters ? (
                    <p className="mt-5 text-center text-[11px] text-zinc-600">
                      Showing {filteredMods.length} of {allMods.length} mods
                    </p>
                  ) : null}
                </div>
              )}
            </>
          ) : isScanning ? (
            <ScanSkeleton cardSize={cardSize} />
          ) : !scanError ? (
            <Panel className="mt-6" title="No scan yet">
              <Button onClick={() => void scan()}>Scan Mods folder</Button>
            </Panel>
          ) : null}
        </>
      )}

      {selectedMod ? (() => {
        const index = orderedVisibleMods.findIndex(
          (entry) => entry.baseName === selectedMod.baseName,
        );
        const prevMod = index > 0 ? orderedVisibleMods[index - 1] : null;
        const nextMod =
          index >= 0 && index + 1 < orderedVisibleMods.length
            ? orderedVisibleMods[index + 1]
            : null;
        return (
          <ModDetailPanel
            mod={selectedMod}
            busy={busyFolder === selectedMod.folderName}
            onClose={() => setSelectedBaseName(null)}
            onToggle={(enabled) =>
              void setModEnabled(selectedMod.folderName, enabled)
            }
            onOpen={() => void openModFolder(selectedMod.folderName)}
            onDelete={() => setPendingDelete(selectedMod)}
            onRenamed={(baseName) => setSelectedBaseName(baseName)}
            onPrev={
              prevMod ? () => setSelectedBaseName(prevMod.baseName) : undefined
            }
            onNext={
              nextMod ? () => setSelectedBaseName(nextMod.baseName) : undefined
            }
            position={
              index >= 0
                ? { index: index + 1, total: orderedVisibleMods.length }
                : undefined
            }
          />
        );
      })() : null}

      <BulkActionBar
        selectedCount={checkedFolders.size}
        visibleCount={orderedVisibleMods.length}
        busy={Boolean(busyFolder)}
        characterOptions={characterOptions}
        availableTags={availableTags}
        onSelectAllVisible={() =>
          setCheckedFolders(new Set(orderedVisibleMods.map((mod) => mod.folderName)))
        }
        onClear={() => {
          setCheckedFolders(new Set());
          lastCheckedRef.current = null;
        }}
        onEnable={() => {
          const updates = [...checkedFolders].map((folderName) => ({
            folderName,
            enabled: true,
          }));
          void applyStates(updates).then(() => setCheckedFolders(new Set()));
        }}
        onDisable={() => {
          const updates = [...checkedFolders].map((folderName) => ({
            folderName,
            enabled: false,
          }));
          void applyStates(updates).then(() => setCheckedFolders(new Set()));
        }}
        onAssignCharacter={async (character) => {
          const ok = await bulkSetCharacter([...checkedFolders], character);
          if (ok) setCheckedFolders(new Set());
        }}
        onAddTag={async (tag) => {
          const ok = await bulkAddTag([...checkedFolders], tag);
          if (ok) setCheckedFolders(new Set());
        }}
        onSaveLoadout={async (name) => {
          try {
            const summary = await api.mods.saveLoadoutFromSelection(name, [
              ...checkedFolders,
            ]);
            await loadLoadouts();
            toast.success(
              `Loadout “${summary.name}” saved`,
              `${summary.enabledCount} selected mod${summary.enabledCount === 1 ? "" : "s"} enabled in loadout.`,
            );
            setCheckedFolders(new Set());
          } catch (error) {
            toast.error("Could not save loadout", toUserMessage(error));
          }
        }}
        onDelete={() => setPendingBulkDelete([...checkedFolders])}
      />

      <ConfirmDialog
        open={pendingBulkDelete !== null}
        title={`Delete ${pendingBulkDelete?.length ?? 0} selected mods?`}
        description={`All ${pendingBulkDelete?.length ?? 0} selected mod folders will be permanently deleted from ${modsDir ?? "the Mods folder"}. This cannot be undone.`}
        confirmLabel={`Delete ${pendingBulkDelete?.length ?? 0} folders`}
        destructive
        onCancel={() => setPendingBulkDelete(null)}
        onConfirm={() => {
          const targets = pendingBulkDelete;
          setPendingBulkDelete(null);
          if (targets && targets.length > 0) {
            void bulkDelete(targets).then(() => setCheckedFolders(new Set()));
          }
        }}
      />

      <ConfirmDialog
        open={pendingDelete !== null}
        title="Delete this mod?"
        description={
          pendingDelete
            ? `${pendingDelete.displayName} will be permanently deleted from ${modsDir ?? "the Mods folder"}. This cannot be undone.`
            : ""
        }
        confirmLabel="Delete folder"
        destructive
        onCancel={() => setPendingDelete(null)}
        onConfirm={() => {
          const mod = pendingDelete;
          setPendingDelete(null);
          if (mod) {
            if (mod.baseName === selectedBaseName) setSelectedBaseName(null);
            void removeMod(mod.folderName);
          }
        }}
      />
    </div>
  );
}

function FilterChip({
  active,
  label,
  count,
  hint,
  tone = "default",
  onClick,
  children,
}: {
  active: boolean;
  label: string;
  count: number;
  hint?: string;
  tone?: "default" | "hot";
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      title={hint}
      className={cn(
        "inline-flex h-9 items-center gap-1.5 rounded-lg border px-2.5 text-[11px] font-medium transition-colors duration-150",
        active
          ? tone === "hot"
            ? "border-hot-500/50 bg-hot-500/10 text-hot-400"
            : "border-acid-400/50 bg-acid-400/10 text-acid-300"
          : "border-ink-700 bg-ink-900 text-zinc-500 hover:border-ink-500 hover:text-zinc-300",
      )}
    >
      {children}
      <span className="hidden sm:inline">{label}</span>
      <span className="font-mono text-[10px] text-zinc-600">
        {count}
        <span className="sr-only"> mods</span>
      </span>
    </button>
  );
}

function ToolTabButton({
  active,
  tone = "default",
  onClick,
  children,
}: {
  active: boolean;
  tone?: "default" | "hot";
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-expanded={active}
      className={cn(
        "inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-[11px] font-medium transition-colors duration-150",
        active
          ? tone === "hot"
            ? "border-hot-500/50 bg-hot-500/10 text-hot-400"
            : "border-ink-600 bg-ink-800 text-zinc-100"
          : "border-transparent text-zinc-500 hover:bg-ink-900 hover:text-zinc-300",
      )}
    >
      {children}
    </button>
  );
}

function ViewButton({
  active,
  label,
  onClick,
  children,
}: {
  active: boolean;
  label: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      title={label}
      aria-label={label}
      aria-pressed={active}
      className={cn(
        "flex h-8 w-8 items-center justify-center rounded-md transition-colors duration-150",
        active
          ? "bg-ink-700 text-zinc-100"
          : "text-zinc-500 hover:text-zinc-300",
      )}
    >
      {children}
    </button>
  );
}

function ScanProgressBar({ progress }: { progress: ModScanProgress | null }) {
  const percent =
    progress && progress.total > 0
      ? Math.round((progress.scanned / progress.total) * 100)
      : 0;

  return (
    <div className="mt-2.5">
      <div className="flex items-center justify-between gap-3">
        <span className="flex items-center gap-2 text-[11px] text-zinc-400">
          <Loader2 className="h-3 w-3 animate-spin text-acid-400" aria-hidden />
          Scanning Mods folder…
        </span>
        <span className="font-mono text-[10px] text-zinc-600">
          {progress && progress.total > 0
            ? `${progress.scanned} / ${progress.total}`
            : "…"}
        </span>
      </div>

      <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-ink-800">
        <div
          className={cn(
            "h-full rounded-full bg-acid-400 transition-[width] duration-150",
            percent === 0 && "w-1/3 animate-pulse",
          )}
          style={percent > 0 ? { width: `${percent}%` } : undefined}
        />
      </div>
    </div>
  );
}
