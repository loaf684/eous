import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  Box,
  CalendarDays,
  Check,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  FolderOpen,
  HardDrive,
  Image as ImageIcon,
  Keyboard,
  Layers,
  Loader2,
  Maximize2,
  Minimize2,
  PanelLeftClose,
  PanelLeftOpen,
  Pencil,
  RefreshCw,
  RotateCcw,
  RotateCw,
  Search,
  Tag,
  Trash2,
  Undo2,
  User,
  X,
  type LucideIcon,
} from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Notice } from "@/components/ui/Notice";
import { SuggestionInput } from "@/components/ui/SuggestionInput";
import { Switch } from "@/components/ui/Switch";
import { KeyCapture } from "@/features/hotkeys/KeyCapture";
import { cn } from "@/lib/cn";

const ModelViewer = lazy(() =>
  import("@/features/preview/ModelViewer").then((module) => ({
    default: module.ModelViewer,
  })),
);
import { useCharacterCatalog } from "@/lib/characterCatalog";
import { compareModCategories } from "@/lib/modCategoryOrder";
import { formatBytes, formatIsoDate } from "@/lib/format";
import { useHotkeysStore } from "@/store/hotkeys";
import { useModsStore } from "@/store/mods";
import { usePreviewStore } from "@/store/preview";
import { useSettingsStore } from "@/store/settings";
import type { InstalledMod, ModHotkey } from "@/types/mods";
import type {
  CameraPreset,
  MeshPart,
  PreviewToggle,
  PreviewToggleSave,
  PreviewToggleSync,
  ShadingMode,
  StageBackdrop,
} from "@/types/preview";
import { describeHotkey } from "./hotkeyLabels";

interface ModDetailPanelProps {
  mod: InstalledMod;
  busy: boolean;
  onClose: () => void;
  onToggle: (enabled: boolean) => void;
  onOpen: () => void;
  onDelete: () => void;
  onRenamed: (baseName: string) => void;
  onPrev?: () => void;
  onNext?: () => void;
  position?: { index: number; total: number };
}

const SHADING_OPTIONS: { value: ShadingMode; label: string; title: string }[] = [
  { value: "studio", label: "Studio", title: "3-point studio PBR lighting + subtle rim" },
  { value: "anime", label: "Anime", title: "Stylized warm-shadow cel shading + rim" },
  { value: "flat", label: "Flat", title: "Unlit diffuse texture view" },
];

const BACKDROP_OPTIONS: { value: StageBackdrop; label: string; swatch: string }[] = [
  { value: "dark", label: "Dark studio backdrop", swatch: "bg-[#1a212c]" },
  { value: "neutral", label: "Neutral mid-grey backdrop", swatch: "bg-[#434a56]" },
  { value: "light", label: "Light studio backdrop", swatch: "bg-[#dde2eb]" },
];

const CAMERA_PRESETS: { value: CameraPreset; label: string }[] = [
  { value: "front", label: "Front" },
  { value: "back", label: "Back" },
  { value: "face", label: "Face" },
];

type ViewerMode = "image" | "3d";

/**
 * The loader's stable prefix for a texture that failed to decode. Matches
 * `finish_texture_path` in `src-tauri/src/mesh_loader/commands.rs`, whose
 * pipeline test pins the same sentence.
 */
const TEXTURE_WARNING_PREFIX = "texture could not be decoded";
/** A part whose index buffer does not belong to its vertex buffer. */
const MESH_WARNING_PREFIX = "mesh pairing";

const HOTKEY_TYPES = ["activate", "hold", "toggle", "cycle"] as const;

function hotkeyKey(hotkey: ModHotkey): string {
  return `${hotkey.file}::${hotkey.section}::${hotkey.line}`;
}

/**
 * The option buttons for one preview toggle. Kept apart from the label so the
 * compact strip and the many-toggle grid can lay them out cleanly with organic
 * pill widths (never clipping multi-digit indices or On/Off text).
 */
export function ToggleOptions({
  toggle,
  selected,
  busy,
  onSelect,
  layout = "inline",
}: {
  toggle: PreviewToggle;
  selected: string;
  busy: boolean;
  onSelect: (value: string) => void;
  layout?: "inline" | "rail";
}) {
  // A plain 0/1 pair reads better as Off/On than as two bare numbers.
  const binary =
    toggle.options.length === 2 &&
    toggle.options[0] === "0" &&
    toggle.options[1] === "1";

  const renderOption = (option: string) => {
    const active = selected === option;
    const display = binary ? (option === "1" ? "On" : "Off") : option;

    return (
      <button
        key={option}
        type="button"
        disabled={busy}
        onClick={active ? undefined : () => onSelect(option)}
        aria-pressed={active}
        aria-label={`${toggle.label}: ${display}`}
        title={active ? "Selected" : `Switch ${toggle.label} to ${display}`}
        className={cn(
          "min-w-[24px] rounded-full px-1.5 py-0.5 text-center text-[10px] font-medium transition-colors disabled:opacity-40",
          active
            ? "cursor-default bg-acid-400/20 text-acid-300 shadow-[inset_0_0_0_1px_rgba(202,255,66,0.28)]"
            : "text-zinc-500 hover:bg-white/5 hover:text-zinc-200",
        )}
      >
        {display}
      </button>
    );
  };

  if (layout !== "rail") {
    return (
      <div className="inline-flex max-w-full flex-wrap items-center gap-0.5 rounded-full border border-ink-700 bg-ink-950/50 p-0.5">
        {toggle.options.map(renderOption)}
      </div>
    );
  }

  return (
    <div className="inline-flex max-w-full flex-wrap items-center justify-end gap-0.5 rounded-xl border border-ink-700/90 bg-ink-950/50 p-0.5">
      {toggle.options.map(renderOption)}
    </div>
  );
}

/**
 * Where a toggle change went, shown next to Reset. When the game is running,
 * the backend keeps re-applying only this mod's keys after 3DMigoto rewrites
 * `d3dx_user.ini`; the watcher reports when it repaired a rewrite and when it
 * gave up, so the note never claims more than the file actually holds.
 */
function ToggleSaveStatus({
  saved,
  sync,
}: {
  saved: PreviewToggleSave | null;
  sync: PreviewToggleSync | null;
}) {
  const refused = saved
    ? [
        saved.missing.length > 0
          ? `not declared by this mod: ${saved.missing.join(", ")}`
          : null,
        saved.ambiguous.length > 0
          ? `declared in several INIs: ${saved.ambiguous.join(", ")}`
          : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : "";

  if (refused) {
    return (
      <span
        className="text-[9px] text-amber-400"
        title="These toggles stayed in the preview only; the game's file was not changed for them."
      >
        {refused}
      </span>
    );
  }

  if (sync?.state === "bound" || sync?.state === "locked") {
    return (
      <span
        className="text-[9px] text-amber-400"
        title={sync.message}
      >
        {sync.state === "bound"
          ? "Saved · game keeps rewriting it"
          : "Saved · file locked"}
      </span>
    );
  }

  if (sync?.state === "applied") {
    return (
      <span
        className="text-[9px] text-acid-300/80"
        title={sync.message}
      >
        Saved · kept while the game runs
      </span>
    );
  }

  return (
    <span
      className="text-[9px] text-zinc-600"
      title={
        saved?.gameRunning
          ? "3DMigoto rewrites d3dx_user.ini on F10 and exit; Eous re-applies only this mod's saved values after each rewrite."
          : "Saved in the app and in d3dx_user.ini."
      }
    >
      {saved?.gameRunning ? "Saved · kept while the game runs" : "Saved"}
    </span>
  );
}

/**
 * What the staged toggle values stand for, and the controls that resolve them.
 *
 * Changing a toggle only changes the preview: the game keeps loading whatever is
 * saved until the user presses Save. **Reset** is therefore the undo — it drops
 * the staged values and puts the preview back on the values the game loads.
 * Save stays disabled while nothing differs, so no button claims a write it
 * would not make.
 */
export function ToggleActions({
  staged,
  dirty,
  hasSaved,
  saved,
  sync,
  busy,
  onSave,
  onDiscard,
}: {
  /** True while any staged value differs from what the preview would show. */
  staged: boolean;
  /** True when the staged values differ from the saved ones. */
  dirty: boolean;
  /** True when the app holds saved values for this mod. */
  hasSaved: boolean;
  saved: PreviewToggleSave | null;
  sync: PreviewToggleSync | null;
  busy: boolean;
  onSave: () => void;
  onDiscard: () => void;
}) {
  if (!staged && !saved && !hasSaved) return null;

  return (
    <div className="ml-auto flex shrink-0 items-center gap-2">
      {dirty ? (
        <span
          className="text-[9px] uppercase tracking-[0.12em] text-amber-200/90"
          title="The preview shows these values. The game still loads the saved ones until you save."
        >
          Not saved
        </span>
      ) : (
        <ToggleSaveStatus saved={saved} sync={sync} />
      )}
      <button
        type="button"
        onClick={onSave}
        disabled={!dirty || busy}
        className={cn(
          "rounded-full border px-2 py-0.5 text-[9px] font-medium uppercase tracking-[0.12em] transition-colors disabled:cursor-default disabled:opacity-40",
          dirty
            ? "border-acid-400/40 bg-acid-400/10 text-acid-300 hover:bg-acid-400/20"
            : "border-transparent text-zinc-600",
        )}
        title={
          dirty
            ? "Write these values where the game reads them (the mod's d3dx_user.ini)"
            : "Nothing staged: the game already loads these values"
        }
      >
        Save
      </button>
      {dirty ? (
        <button
          type="button"
          onClick={onDiscard}
          disabled={busy}
          className="rounded-full px-2 py-0.5 text-[9px] font-medium uppercase tracking-[0.12em] text-zinc-300 transition-colors hover:text-zinc-50 disabled:opacity-40"
          title="Discard unsaved preview toggles and revert to saved values"
        >
          Discard
        </button>
      ) : null}
    </div>
  );
}

interface PartChipsProps {
  parts: MeshPart[];
  hiddenParts: string[];
  onToggle: (name: string) => void;
  onSolo: (name: string) => void;
}

/** Part visibility chips: click to toggle, Alt+click to solo one part. */
function PartChips({ parts, hiddenParts, onToggle, onSolo }: PartChipsProps) {
  return (
    <>
      {parts.map((part) => {
        const visible = !hiddenParts.includes(part.name);
        return (
          <button
            key={part.name}
            type="button"
            onClick={(event) => {
              if (event.altKey || event.shiftKey) onSolo(part.name);
              else onToggle(part.name);
            }}
            aria-pressed={visible}
            className={cn(
              "rounded-full border px-2 py-0.5 text-[10px] transition-colors",
              visible
                ? "border-acid-400/40 bg-acid-400/10 text-acid-300"
                : "border-ink-700 text-zinc-600 hover:text-zinc-400",
            )}
            title={`${part.triangleCount.toLocaleString()} triangles · Click to toggle · Alt+click to solo`}
          >
            {part.name}
          </button>
        );
      })}
    </>
  );
}

export function ModDetailPanel({
  mod,
  busy,
  onClose,
  onToggle,
  onOpen,
  onDelete,
  onRenamed,
  onPrev,
  onNext,
  position,
}: ModDetailPanelProps) {
  const activeGame = useSettingsStore(
    (state) => state.view?.games.find((game) => game.active) ?? null,
  );
  const details = useModsStore((state) => state.details[mod.folderName]);
  const detailLoading = useModsStore(
    (state) => state.detailLoading === mod.folderName,
  );
  const detailError = useModsStore((state) => state.detailError);
  const hotkeys = useModsStore((state) => state.hotkeys[mod.folderName]);
  const hotkeyLoading = useModsStore(
    (state) => state.hotkeyLoading === mod.folderName,
  );
  const hotkeyError = useModsStore((state) => state.hotkeyError);
  const loadDetails = useModsStore((state) => state.loadDetails);
  const loadHotkeys = useModsStore((state) => state.loadHotkeys);
  const saveHotkeys = useModsStore((state) => state.saveHotkeys);
  const saveNotes = useModsStore((state) => state.saveNotes);
  const renameMod = useModsStore((state) => state.rename);
  const changePreview = useModsStore((state) => state.changePreview);
  const setCharacter = useModsStore((state) => state.setCharacter);
  const openUrl = useModsStore((state) => state.openUrl);
  const allMods = useModsStore((state) => state.result?.mods);

  const conflicts = useHotkeysStore((state) => state.conflicts);
  const isScanningConflicts = useHotkeysStore(
    (state) => state.isScanningConflicts,
  );
  const scanConflicts = useHotkeysStore((state) => state.scanConflicts);

  const preview = usePreviewStore((state) => state.preview);
  const previewFolder = usePreviewStore((state) => state.modFolder);
  const previewLoading = usePreviewStore((state) => state.isLoading);
  const previewError = usePreviewStore((state) => state.error);
  const loadPreview = usePreviewStore((state) => state.load);
  const reloadPreview = usePreviewStore((state) => state.reload);
  const hiddenParts = usePreviewStore((state) => state.hiddenParts);
  const wireframe = usePreviewStore((state) => state.wireframe);
  const outline = usePreviewStore((state) => state.outline);
  const shadingMode = usePreviewStore((state) => state.shadingMode);
  const backdrop = usePreviewStore((state) => state.backdrop);
  const turntable = usePreviewStore((state) => state.turntable);
  const showFloor = usePreviewStore((state) => state.showFloor);
  const yawOffset = usePreviewStore((state) => state.yawOffset);
  const cameraPreset = usePreviewStore((state) => state.cameraPreset);
  const toggleValues = usePreviewStore((state) => state.toggleValues);
  const savedValues = usePreviewStore((state) => state.savedValues);
  const toggleSave = usePreviewStore((state) => state.toggleSave);
  const toggleSync = usePreviewStore((state) => state.toggleSync);
  const togglePart = usePreviewStore((state) => state.togglePart);
  const setAllPartsVisible = usePreviewStore((state) => state.setAllPartsVisible);
  const resetParts = usePreviewStore((state) => state.resetParts);
  const setWireframe = usePreviewStore((state) => state.setWireframe);
  const setOutline = usePreviewStore((state) => state.setOutline);
  const setShadingMode = usePreviewStore((state) => state.setShadingMode);
  const setBackdrop = usePreviewStore((state) => state.setBackdrop);
  const setTurntable = usePreviewStore((state) => state.setTurntable);
  const setShowFloor = usePreviewStore((state) => state.setShowFloor);
  const rotateYaw90 = usePreviewStore((state) => state.rotateYaw90);
  const triggerCameraPreset = usePreviewStore((state) => state.triggerCameraPreset);
  const setToggle = usePreviewStore((state) => state.setToggle);
  const saveToggles = usePreviewStore((state) => state.saveToggles);
  const discardToggles = usePreviewStore((state) => state.discardToggles);

  const [railCollapsed, setRailCollapsed] = useState(false);
  const [toggleSearch, setToggleSearch] = useState("");

  const [activeImage, setActiveImage] = useState(0);
  const [brokenImages, setBrokenImages] = useState<Record<string, boolean>>({});
  const [notesDraft, setNotesDraft] = useState("");
  const [savingNotes, setSavingNotes] = useState(false);
  const [changingPreview, setChangingPreview] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [renameOpen, setRenameOpen] = useState(false);
  const [renameDraft, setRenameDraft] = useState("");
  const [editingCharacter, setEditingCharacter] = useState(false);
  const [characterDraft, setCharacterDraft] = useState("");
  const [savingCharacter, setSavingCharacter] = useState(false);
  const [viewerMode, setViewerMode] = useState<ViewerMode>("image");
  const [expanded, setExpanded] = useState(false);
  const [capturingHotkey, setCapturingHotkey] = useState<string | null>(null);
  const [captureNoModifiers, setCaptureNoModifiers] = useState(false);
  const [hotkeyDrafts, setHotkeyDrafts] = useState<
    Record<string, { binding: string; actionType: string }>
  >({});
  const [savingHotkeys, setSavingHotkeys] = useState(false);
  const [dismissedDetailError, setDismissedDetailError] = useState<string | null>(
    null,
  );
  const [dismissedHotkeyError, setDismissedHotkeyError] = useState<string | null>(
    null,
  );

  // What the character picker offers: the backend's own catalog, so a manual
  // choice uses the same spelling automatic detection does, plus the custom
  // labels already present in this library.
  const catalog = useCharacterCatalog();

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
    for (const item of allMods ?? []) add(item.character);

    return names.sort(compareModCategories);
  }, [allMods, catalog]);

  const gameBananaId = mod.metadata?.gameBananaModId ?? null;
  const sourceUrl = gameBananaId
    ? `https://gamebanana.com/mods/${gameBananaId}`
    : null;

  useEffect(() => {
    void loadDetails(mod.folderName);
    void loadHotkeys(mod.folderName);
  }, [mod.folderName, loadDetails, loadHotkeys]);

  useEffect(() => {
    setEditingCharacter(false);
    setCapturingHotkey(null);
    setHotkeyDrafts({});
    setToggleSearch("");
    setDismissedDetailError(null);
    setDismissedHotkeyError(null);
  }, [mod.folderName]);

  // Conflict checks compare every enabled mod. Only scan once this mod is known
  // to have bindings, so opening an outfit-free mod stays cheap.
  useEffect(() => {
    if (!mod.enabled) return;
    if (!hotkeys || hotkeys.length === 0) return;
    void scanConflicts();
  }, [mod.folderName, mod.enabled, hotkeys, scanConflicts]);

  useEffect(() => {
    setActiveImage(0);
    setBrokenImages({});
  }, [mod.folderName]);

  // Closing the panel puts every part back on and drops the staged toggle values.
  // Both are the look this panel is giving the mod, not a property of the mod:
  // the next time it opens, the whole model is on screen wearing what the game
  // loads (the mesh itself stays cached, so the preview comes back instantly).
  useEffect(
    () => () => {
      resetParts();
      void usePreviewStore.getState().resetStaged();
    },
    [resetParts],
  );

  useEffect(() => {
    setNotesDraft(details?.notes ?? "");
  }, [mod.folderName, details?.notes]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (renameOpen) {
        setRenameOpen(false);
        return;
      }
      // Escape restores the docked preview before it closes the whole panel.
      if (expanded) {
        setExpanded(false);
        return;
      }
      onClose();
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, renameOpen, expanded]);

  // Rust returns only root-level images whose name contains "preview", so a
  // texture cannot enter the carousel. Chain: local previews, GameBanana
  // remote thumbnail, then "No preview image".
  const images = useMemo(() => {
    const local = (details?.previews ?? []).map((path) => convertFileSrc(path));
    if (local.length > 0) return local;

    const remote = mod.metadata?.thumbnailUrl;
    return remote ? [remote] : [];
  }, [details?.previews, mod.metadata?.thumbnailUrl]);

  // Show the render when the mod has no image, otherwise let the user switch.
  useEffect(() => {
    setViewerMode(images.length > 0 ? "image" : "3d");
  }, [mod.folderName, images.length]);

  // Build the mesh and warm the 3D chunk only when the 3D tab is visible.
  useEffect(() => {
    if (viewerMode !== "3d") return;
    void import("@/features/preview/ModelViewer");
    if (previewFolder === mod.folderName) return;
    void loadPreview(mod.folderName);
  }, [viewerMode, mod.folderName, previewFolder, loadPreview]);

  const visibleImage = images[activeImage];
  const showImage = Boolean(visibleImage) && !brokenImages[visibleImage];
  const previewForMod = preview?.modFolder === mod.folderName ? preview : null;
  const previewBusy = previewLoading && previewFolder === mod.folderName;
  const previewFailure =
    previewError && previewFolder === mod.folderName ? previewError : null;
  // Parts the mod ships no colour map for: the game's own textures are
  // encrypted, so the viewer can only show them in the neutral material. Saying
  // how many keeps a grey model from reading as a broken render.
  const partsWithoutDiffuse =
    previewForMod?.parts.filter((part) => !part.texture).length ?? 0;

  // A texture that failed to decode is user-actionable: the part is drawn
  // untextured, so say why instead of leaving a grey part unexplained.
  const undecodedTextures = useMemo(
    () =>
      (previewForMod?.warnings ?? []).filter((warning) =>
        warning.startsWith(TEXTURE_WARNING_PREFIX),
      ),
    [previewForMod],
  );

  // A part drawn from an index buffer that belongs to another variant's vertex
  // layout shows up as triangles smeared across the stage. Say so instead of
  // leaving the shape unexplained.
  const mispairedParts = useMemo(
    () =>
      (previewForMod?.warnings ?? []).filter((warning) =>
        warning.startsWith(MESH_WARNING_PREFIX),
      ),
    [previewForMod],
  );
  // A handful of controls reads well as one strip. Menu mods expose 12-25 of
  // them, and a wrapping strip for those buries the panel: more than 8 get a
  // bounded, scrollable two-column list instead.
  const toggleCount = previewForMod?.toggles.length ?? 0;
  const compactToggles = toggleCount <= 8;
  const togglesOverridden = Object.keys(toggleValues).length > 0;
  const hasSavedToggles = Object.keys(savedValues).length > 0;
  // Staged values differ from what the game loads: the Save button appears and
  // the status says the preview is ahead of the game. Only values the user
  // actually staged count — an empty stage means the preview already shows what
  // the game loads, so nothing is dirty and Save stays disabled. A stored value
  // the mesh does not gate is not something the user can act on here either.
  const togglesDirty = useMemo(() => {
    const offered = new Set((previewForMod?.toggles ?? []).map((toggle) => toggle.name));
    for (const [name, value] of Object.entries(toggleValues)) {
      if (!offered.has(name)) continue;
      if (value !== (savedValues[name] ?? "")) return true;
    }
    return false;
  }, [toggleValues, savedValues, previewForMod]);
  const showToggleActions =
    togglesOverridden || Boolean(toggleSave) || hasSavedToggles;

  const filteredToggles = useMemo(() => {
    const all = previewForMod?.toggles ?? [];
    const term = toggleSearch.trim().toLowerCase();
    if (!term) return all;
    return all.filter(
      (toggle) =>
        toggle.label.toLowerCase().includes(term) ||
        toggle.name.toLowerCase().includes(term),
    );
  }, [previewForMod?.toggles, toggleSearch]);

  const soloPart = useCallback(
    (name: string) => {
      const parts = previewForMod?.parts ?? [];
      if (parts.length <= 1) return;
      const others = parts.filter((part) => part.name !== name).map((part) => part.name);
      const alreadySolo =
        hiddenParts.length === others.length &&
        others.every((other) => hiddenParts.includes(other));
      if (alreadySolo) {
        setAllPartsVisible(true);
      } else {
        setAllPartsVisible(true);
        for (const other of others) togglePart(other);
      }
    },
    [previewForMod?.parts, hiddenParts, setAllPartsVisible, togglePart],
  );

  // Keyboard shortcuts: Escape closes expanded stage/panel; Left/Right arrows
  // step through preview images when viewing the image carousel.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const tag = (event.target as HTMLElement | null)?.tagName;
      const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
      if (!typing && viewerMode === "image" && images.length > 1) {
        if (event.key === "ArrowLeft") {
          event.preventDefault();
          setActiveImage((current) =>
            current === 0 ? images.length - 1 : current - 1,
          );
        } else if (event.key === "ArrowRight") {
          event.preventDefault();
          setActiveImage((current) =>
            current === images.length - 1 ? 0 : current + 1,
          );
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [viewerMode, images.length]);

  const toggleActions = showToggleActions ? (
    <ToggleActions
      staged={togglesOverridden}
      dirty={togglesDirty}
      hasSaved={hasSavedToggles}
      saved={toggleSave}
      sync={toggleSync}
      busy={previewBusy}
      onSave={() => void saveToggles()}
      onDiscard={() => void discardToggles()}
    />
  ) : null;

  // The expanded stage belongs to the 3D viewer only; switching to the image
  // carousel or losing the mesh docks it back into the panel. A preview with no
  // parts has nothing to show full-window, so it is not expandable at all.
  const hasPreviewParts = (previewForMod?.parts.length ?? 0) > 0;
  const stageExpanded =
    expanded && viewerMode === "3d" && hasPreviewParts;

  useEffect(() => {
    if (!stageExpanded && expanded) setExpanded(false);
  }, [stageExpanded, expanded]);

  // Expanded, the stage covers the rest of the panel. `inert` keeps the covered
  // header, controls and footer out of the tab order and the accessibility tree
  // instead of leaving them focusable behind the overlay.
  const headerInertRef = useInertRef(stageExpanded);
  const controlsInertRef = useInertRef(stageExpanded);
  const footerInertRef = useInertRef(stageExpanded);

  const hotkeyGroups = useMemo(() => {
    const groups = new Map<string, ModHotkey[]>();
    for (const hotkey of hotkeys ?? []) {
      const list = groups.get(hotkey.file) ?? [];
      list.push(hotkey);
      groups.set(hotkey.file, list);
    }
    return [...groups.entries()];
  }, [hotkeys]);

  const hotkeysByKey = useMemo(() => {
    const map = new Map<string, ModHotkey>();
    for (const hotkey of hotkeys ?? []) map.set(hotkeyKey(hotkey), hotkey);
    return map;
  }, [hotkeys]);

  // Edits live in a draft map so the user can change several bindings before
  // committing them with the single footer action.
  const dirtyDrafts = useMemo(
    () =>
      Object.entries(hotkeyDrafts).filter(([key, draft]) => {
        const hotkey = hotkeysByKey.get(key);
        if (!hotkey) return false;
        return (
          draft.binding !== hotkey.binding ||
          draft.actionType !== hotkey.actionType
        );
      }),
    [hotkeyDrafts, hotkeysByKey],
  );

  const modConflicts = useMemo(() => {
    if (!conflicts || !mod.enabled) return [];

    return conflicts.conflicts
      .map((conflict) => ({
        ...conflict,
        others: conflict.entries.filter(
          (entry) => entry.folderName !== mod.folderName,
        ),
      }))
      .filter(
        (conflict) =>
          conflict.others.length > 0 &&
          conflict.entries.some((entry) => entry.folderName === mod.folderName),
      );
  }, [conflicts, mod.enabled, mod.folderName]);

  const notesDirty = notesDraft.trim() !== (details?.notes ?? "").trim();

  const handleSaveNotes = async () => {
    setSavingNotes(true);
    const saved = await saveNotes(mod.folderName, notesDraft);
    setSavingNotes(false);
    if (saved) setNotesDraft(notesDraft.trim());
  };

  const handleChangePreview = async () => {
    setChangingPreview(true);
    const changed = await changePreview(mod.folderName);
    setChangingPreview(false);

    if (changed) {
      setBrokenImages({});
      setActiveImage(0);
      await loadDetails(mod.folderName, true);
    }
  };

  const submitRename = async () => {
    const nextName = renameDraft.trim();
    if (!nextName || nextName === mod.baseName) {
      setRenameOpen(false);
      return;
    }

    setRenaming(true);
    const renamedTo = await renameMod(mod.folderName, nextName);
    setRenaming(false);

    if (renamedTo) {
      setRenameOpen(false);
      onRenamed(renamedTo);
    }
  };

  const submitCharacter = async () => {
    setSavingCharacter(true);
    const saved = await setCharacter(
      mod.folderName,
      characterDraft.trim() || null,
    );
    setSavingCharacter(false);
    if (saved) setEditingCharacter(false);
  };

  // Drop the manual choice and go back to automatic detection.
  const resetCharacter = async () => {
    setSavingCharacter(true);
    const saved = await setCharacter(mod.folderName, null);
    setSavingCharacter(false);
    if (saved) setEditingCharacter(false);
  };

  const setHotkeyDraft = (
    hotkey: ModHotkey,
    patch: Partial<{ binding: string; actionType: string }>,
  ) => {
    const key = hotkeyKey(hotkey);
    setHotkeyDrafts((current) => {
      const base = current[key] ?? {
        binding: hotkey.binding,
        actionType: hotkey.actionType,
      };
      return { ...current, [key]: { ...base, ...patch } };
    });
  };

  const discardHotkeyDrafts = () => {
    setHotkeyDrafts({});
    setCapturingHotkey(null);
  };

  const handleSaveHotkeys = async () => {
    if (dirtyDrafts.length === 0) return;

    const edits = dirtyDrafts.flatMap(([key, draft]) => {
      const hotkey = hotkeysByKey.get(key);
      return hotkey
        ? [{ hotkey, binding: draft.binding, actionType: draft.actionType }]
        : [];
    });

    setSavingHotkeys(true);
    const saved = await saveHotkeys(mod.folderName, edits);
    setSavingHotkeys(false);

    if (saved) {
      setHotkeyDrafts({});
      setCapturingHotkey(null);
    }
  };

  return (
    <div
      // Stops below the window's title bar so the window controls stay
      // clickable while the drawer is open (`top-8` = the bar's height).
      className="fixed inset-x-0 bottom-0 top-8 z-[55] flex bg-ink-950/70 backdrop-blur-sm"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !renaming) onClose();
      }}
    >
      <aside
        role="dialog"
        aria-modal="true"
        aria-label={`${mod.displayName} details`}
        className="ml-auto flex h-full w-full max-w-[660px] animate-panel-in flex-col border-l border-ink-700/80 bg-gradient-to-b from-ink-950 via-ink-950 to-ink-900/95 shadow-pop"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <header
          ref={headerInertRef}
          className="flex shrink-0 items-start justify-between gap-3 border-b border-ink-800/80 px-6 py-5"
        >
          <div className="min-w-0">
            <p className="eyebrow">{mod.character.trim() || "Uncategorized"}</p>
            <h2
              className="mt-1.5 truncate font-display text-xl font-semibold leading-tight text-zinc-50"
              title={mod.displayName}
            >
              {mod.displayName}
            </h2>
            <div className="mt-2 flex flex-wrap items-center gap-1.5">
              <Badge tone={mod.enabled ? "acid" : "muted"}>
                {mod.enabled ? "Enabled" : "Disabled"}
              </Badge>
              {!mod.linked ? <Badge tone="cyan">Unlinked</Badge> : null}
              {mod.hasConflict ? <Badge tone="hot">Hash conflict</Badge> : null}
              {mod.hotkeyCount > 0 ? (
                <Badge tone="acid">
                  <Keyboard className="mr-1 h-2.5 w-2.5" aria-hidden />
                  {mod.hotkeyCount} hotkey{mod.hotkeyCount === 1 ? "" : "s"}
                </Badge>
              ) : null}
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-1">
            {onPrev || onNext ? (
              <div className="mr-1 flex items-center gap-0.5 rounded-lg border border-ink-800 bg-ink-900/70 p-0.5">
                <IconButton
                  label="Previous mod"
                  onClick={onPrev}
                  disabled={!onPrev}
                  className="h-6 w-6"
                >
                  <ChevronLeft className="h-3.5 w-3.5" aria-hidden />
                </IconButton>
                {position ? (
                  <span className="px-1.5 font-mono text-[10px] text-zinc-500">
                    {position.index}/{position.total}
                  </span>
                ) : null}
                <IconButton
                  label="Next mod"
                  onClick={onNext}
                  disabled={!onNext}
                  className="h-6 w-6"
                >
                  <ChevronRight className="h-3.5 w-3.5" aria-hidden />
                </IconButton>
              </div>
            ) : null}
            <IconButton label="Close details" onClick={onClose} className="shrink-0">
              <X className="h-4 w-4" aria-hidden />
            </IconButton>
          </div>
        </header>

        <div className="min-h-0 flex-1 overflow-y-auto">
          <section
            aria-label="Preview"
            className={
              // `fixed` and `relative` are both position utilities; Tailwind
              // emits `.fixed` first, so they must never be applied together.
              //
              // Expanded, the stage fills the drawer's overlay with `inset-0`.
              // That overlay is already inset by the title bar's height, and it
              // is the stage's containing block (its `backdrop-blur` is what
              // makes a fixed child resolve against it), so the bar stays clear
              // without repeating the offset here.
              stageExpanded
                ? "fixed inset-0 z-[75] flex flex-col bg-ink-950"
                : "relative"
            }
          >
            <div
              className={cn(
                "relative w-full overflow-hidden bg-gradient-to-b from-ink-850 to-ink-950",
                stageExpanded
                  ? "min-h-0 flex-1 border-0"
                  : "aspect-[16/10] border-b border-ink-800/80",
              )}
            >
              {viewerMode === "3d" ? (
                <div className="absolute inset-0">
                  {previewForMod && previewForMod.parts.length > 0 ? (
                    <Suspense
                      fallback={
                        <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                          <Loader2
                            className="h-5 w-5 animate-spin text-acid-400"
                            aria-hidden
                          />
                          <p className="text-[11px] text-zinc-500">
                            Loading 3D viewer…
                          </p>
                        </div>
                      }
                    >
                      <ModelViewer
                        parts={previewForMod.parts}
                        textures={previewForMod.textures}
                        hiddenParts={hiddenParts}
                        wireframe={wireframe}
                        outline={outline}
                        shadingMode={shadingMode}
                        backdrop={backdrop}
                        turntable={turntable}
                        showFloor={showFloor}
                        yawOffset={yawOffset}
                        cameraPreset={cameraPreset}
                        importer={previewForMod.importer}
                        frameKey={mod.folderName}
                        className="h-full w-full border-0"
                      />
                    </Suspense>
                  ) : previewBusy ? (
                    <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                      <Loader2
                        className="h-5 w-5 animate-spin text-acid-400"
                        aria-hidden
                      />
                      <p className="text-[11px] text-zinc-500">
                        Decoding mesh buffers…
                      </p>
                    </div>
                  ) : previewFailure ? (
                    <div className="flex h-full flex-col items-center justify-center gap-2 px-8 text-center">
                      <Box className="h-5 w-5 text-zinc-600" aria-hidden />
                      <p className="text-[11px] font-medium text-zinc-400">
                        3D preview unavailable
                      </p>
                      <p className="max-h-16 overflow-y-auto text-[10px] leading-relaxed text-zinc-600">
                        {previewFailure}
                      </p>
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => void reloadPreview()}
                      >
                        Try again
                      </Button>
                    </div>
                  ) : (
                    <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                      <Box className="h-5 w-5 text-zinc-600" aria-hidden />
                      <p className="text-[11px] text-zinc-500">
                        No mesh buffers found in this mod.
                      </p>
                    </div>
                  )}
                </div>
              ) : showImage ? (
                <img
                  src={visibleImage}
                  alt={`${mod.displayName} preview`}
                  className="h-full w-full object-contain"
                  onError={() =>
                    setBrokenImages((current) => ({
                      ...current,
                      [visibleImage]: true,
                    }))
                  }
                />
              ) : (
                <div className="flex h-full w-full flex-col items-center justify-center gap-2 bg-gradient-to-br from-ink-800 via-ink-850 to-ink-900 text-center">
                  <span className="font-display text-5xl font-bold text-acid-400/25">
                    {(mod.displayName.trim() || mod.baseName)
                      .slice(0, 1)
                      .toUpperCase()}
                  </span>
                  <span className="text-[10px] uppercase tracking-[0.16em] text-zinc-600">
                    No preview image
                  </span>
                </div>
              )}

              {stageExpanded ? (
                <div
                  className="pointer-events-none absolute left-1/2 top-3 z-10 max-w-[45%] -translate-x-1/2 truncate rounded-full border border-white/10 bg-ink-950/75 px-3 py-1 text-[10px] font-medium text-zinc-300 backdrop-blur"
                  title={mod.displayName}
                >
                  {mod.displayName}
                </div>
              ) : null}

              {viewerMode === "3d" && previewBusy && previewForMod ? (
                <div className="pointer-events-none absolute left-1/2 top-12 z-20 flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-acid-400/30 bg-ink-950/85 px-3 py-1 text-[10px] font-medium text-acid-300 shadow-pop backdrop-blur">
                  <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
                  Updating mesh…
                </div>
              ) : null}

              {viewerMode === "3d" && previewForMod && hasPreviewParts ? (
                <div
                  className={cn(
                    "absolute bottom-3 left-1/2 z-10 flex max-w-[calc(100%-1.5rem)] -translate-x-1/2 flex-wrap items-center justify-center gap-1 rounded-full border border-white/10 bg-ink-950/80 px-2 py-1 shadow-pop backdrop-blur",
                    stageExpanded && !railCollapsed && "left-[calc(50%+138px)]",
                  )}
                >
                  <div className="flex items-center gap-0.5" role="group" aria-label="Shading mode">
                    {SHADING_OPTIONS.map((option) => (
                      <StageToggle
                        key={option.value}
                        active={shadingMode === option.value}
                        label={option.label}
                        title={option.title}
                        onClick={() => setShadingMode(option.value)}
                      />
                    ))}
                  </div>
                  <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
                  <div className="flex items-center gap-1 px-0.5" role="group" aria-label="Backdrop">
                    {BACKDROP_OPTIONS.map((option) => (
                      <button
                        key={option.value}
                        type="button"
                        onClick={() => setBackdrop(option.value)}
                        aria-label={option.label}
                        aria-pressed={backdrop === option.value}
                        title={option.label}
                        className={cn(
                          "h-3.5 w-3.5 rounded-full border transition-transform",
                          option.swatch,
                          backdrop === option.value
                            ? "scale-110 border-acid-400 ring-1 ring-acid-400/50"
                            : "border-white/25 hover:scale-105",
                        )}
                      />
                    ))}
                  </div>
                  <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
                  <div className="flex items-center gap-0.5" role="group" aria-label="Camera angle">
                    {CAMERA_PRESETS.map((preset) => (
                      <button
                        key={preset.value}
                        type="button"
                        onClick={() => triggerCameraPreset(preset.value)}
                        title={`Move camera to ${preset.label.toLowerCase()} view`}
                        className="rounded-full px-1.5 py-0.5 text-[9px] font-medium uppercase tracking-[0.1em] text-zinc-400 transition-colors hover:bg-white/5 hover:text-zinc-100"
                      >
                        {preset.label}
                      </button>
                    ))}
                    <button
                      type="button"
                      onClick={() => triggerCameraPreset("front")}
                      title="Reset camera framing"
                      aria-label="Reset camera framing"
                      className="rounded-full p-1 text-zinc-400 transition-colors hover:bg-white/5 hover:text-zinc-100"
                    >
                      <RotateCcw className="h-3 w-3" aria-hidden />
                    </button>
                  </div>
                  <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
                  <button
                    type="button"
                    onClick={() => setTurntable(!turntable)}
                    aria-pressed={turntable}
                    title={turntable ? "Stop turntable spin" : "Spin model slowly (turntable)"}
                    className={cn(
                      "inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-[9px] font-medium uppercase tracking-[0.1em] transition-colors",
                      turntable
                        ? "bg-acid-400/15 text-acid-300"
                        : "text-zinc-400 hover:bg-white/5 hover:text-zinc-100",
                    )}
                  >
                    <RotateCw className={cn("h-3 w-3", turntable && "animate-spin")} aria-hidden />
                    {stageExpanded ? <span>Spin</span> : null}
                  </button>
                  <button
                    type="button"
                    onClick={rotateYaw90}
                    title="Rotate model 90° (for sideways exports)"
                    className="rounded-full px-1.5 py-0.5 font-mono text-[9px] text-zinc-400 transition-colors hover:bg-white/5 hover:text-zinc-100"
                  >
                    90°
                  </button>
                  <button
                    type="button"
                    onClick={() => setShowFloor(!showFloor)}
                    aria-pressed={showFloor}
                    title={showFloor ? "Hide studio floor & contact shadow" : "Show studio floor & contact shadow"}
                    className={cn(
                      "rounded-full p-1 transition-colors",
                      showFloor
                        ? "bg-acid-400/15 text-acid-300"
                        : "text-zinc-500 hover:bg-white/5 hover:text-zinc-200",
                    )}
                  >
                    <Layers className="h-3 w-3" aria-hidden />
                  </button>
                </div>
              ) : null}

              {viewerMode === "3d" && mispairedParts.length > 0 ? (
                <p
                  className="absolute bottom-14 right-3 z-10 max-w-[calc(100%-1.5rem)] rounded-md border border-amber-400/25 bg-ink-950/80 px-2 py-1 text-[10px] leading-relaxed text-amber-200/90 backdrop-blur"
                  title={mispairedParts.join("\n")}
                >
                  {`${mispairedParts.length} part${
                    mispairedParts.length === 1 ? "" : "s"
                  } does not match its index buffer.`}
                </p>
              ) : null}

              {viewerMode === "3d" && undecodedTextures.length > 0 ? (
                <p
                  className="absolute bottom-14 left-3 z-10 max-w-[calc(100%-1.5rem)] rounded-md border border-amber-400/25 bg-ink-950/80 px-2 py-1 text-[10px] leading-relaxed text-amber-200/90 backdrop-blur"
                  title={undecodedTextures.join("\n")}
                >
                  {`${undecodedTextures.length} texture${
                    undecodedTextures.length === 1 ? "" : "s"
                  } could not be decoded and ${
                    undecodedTextures.length === 1 ? "is" : "are"
                  } shown untextured.`}
                </p>
              ) : null}

              {stageExpanded ? null : (
              <div className="absolute left-3 top-3 z-10 inline-flex rounded-full border border-white/10 bg-ink-950/75 p-0.5 backdrop-blur">
                <ViewerTab
                  active={viewerMode === "image"}
                  onClick={() => setViewerMode("image")}
                >
                  <ImageIcon className="h-3 w-3" aria-hidden />
                  Image
                </ViewerTab>
                <ViewerTab
                  active={viewerMode === "3d"}
                  onClick={() => setViewerMode("3d")}
                >
                  <Box className="h-3 w-3" aria-hidden />
                  3D
                </ViewerTab>
              </div>
              )}

              {viewerMode === "3d" && previewForMod ? (
                <div className="absolute right-3 top-3 z-10 flex items-center gap-1 rounded-full border border-white/10 bg-ink-950/75 p-1 backdrop-blur">
                  {previewForMod.togglesApplied ? (
                    <span
                      className={cn(
                        "rounded-full px-2 py-1 font-mono text-[8px] uppercase tracking-[0.12em]",
                        togglesDirty
                          ? "bg-amber-400/15 text-amber-200"
                          : "bg-acid-400/15 text-acid-300",
                      )}
                      title={
                        togglesDirty
                          ? "Rendered with staged toggle values that the game does not load yet; press Save to write them"
                          : togglesOverridden
                            ? "Rendered with toggle values saved for this mod"
                            : "Rendered with the in-game toggle state (d3dx_user.ini and INI defaults)"
                      }
                    >
                      {togglesDirty ? "unsaved" : togglesOverridden ? "custom" : "in-game"}
                    </span>
                  ) : null}
                  {partsWithoutDiffuse > 0 ? (
                    <span
                      className="rounded-full bg-amber-400/15 px-2 py-1 font-mono text-[8px] uppercase tracking-[0.12em] text-amber-200"
                      title={`${partsWithoutDiffuse} of ${previewForMod.parts.length} part${
                        previewForMod.parts.length === 1 ? "" : "s"
                      } ship no colour map in this mod. The game's own textures are not readable, so ${partsWithoutDiffuse === 1 ? "it is" : "they are"} drawn in the neutral material.`}
                    >
                      {partsWithoutDiffuse} no diffuse
                    </span>
                  ) : null}
                  {/* Group the informational badges, the view switches and the
                      actions so five controls do not read at one weight. */}
                  {previewForMod.togglesApplied || partsWithoutDiffuse > 0 ? (
                    <span
                      aria-hidden
                      className="mx-0.5 h-3.5 w-px bg-white/10"
                    />
                  ) : null}
                  <StageToggle
                    // While Wire is on the ink shell is not drawn at all (it
                    // would fill the gap between the wires), so the pill shows
                    // what is on screen. The stored preference is kept.
                    active={outline && !wireframe}
                    label="Outline"
                    title={
                      wireframe
                        ? "The ink outline is hidden while Wire is on"
                        : outline
                          ? "Hide the ink outline"
                          : "Show the ink outline"
                    }
                    onClick={() => setOutline(!outline)}
                  />
                  <StageToggle
                    active={wireframe}
                    label="Wire"
                    title="Show part wireframes"
                    onClick={() => setWireframe(!wireframe)}
                  />
                  <span aria-hidden className="mx-0.5 h-3.5 w-px bg-white/10" />
                  <IconButton
                    label="Rebuild 3D preview"
                    onClick={() => void reloadPreview()}
                  >
                    <RefreshCw className="h-3 w-3" aria-hidden />
                  </IconButton>
                  {/* Nothing to fill the window with when the mod ships no
                      mesh buffers; the docked placeholder stays. */}
                  {hasPreviewParts ? (
                    <IconButton
                      label={
                        stageExpanded
                          ? "Restore the preview into the panel"
                          : "Expand the 3D preview to the whole window"
                      }
                      onClick={() => setExpanded((current) => !current)}
                    >
                      {stageExpanded ? (
                        <Minimize2 className="h-3 w-3" aria-hidden />
                      ) : (
                        <Maximize2 className="h-3 w-3" aria-hidden />
                      )}
                    </IconButton>
                  ) : null}
                </div>
              ) : null}

              {viewerMode === "image" && images.length > 1 ? (
                <>
                  <CarouselButton
                    side="left"
                    label="Previous image"
                    onClick={() =>
                      setActiveImage((current) =>
                        current === 0 ? images.length - 1 : current - 1,
                      )
                    }
                  />
                  <CarouselButton
                    side="right"
                    label="Next image"
                    onClick={() =>
                      setActiveImage((current) =>
                        current === images.length - 1 ? 0 : current + 1,
                      )
                    }
                  />
                  <span className="absolute bottom-2 right-2 rounded-full border border-white/10 bg-ink-950/70 px-2 py-0.5 font-mono text-[10px] text-zinc-300 backdrop-blur">
                    {activeImage + 1} / {images.length}
                  </span>
                </>
              ) : null}
            </div>

            {viewerMode === "image" && images.length > 1 ? (
              <div className="flex gap-2 overflow-x-auto border-b border-ink-800/80 px-6 py-3">
                {images.map((image, index) => (
                  <button
                    key={image}
                    type="button"
                    onClick={() => setActiveImage(index)}
                    aria-label={`Show image ${index + 1}`}
                    aria-pressed={index === activeImage}
                    className={cn(
                      "h-12 w-20 shrink-0 overflow-hidden rounded-lg border transition-colors",
                      index === activeImage
                        ? "border-acid-400"
                        : "border-ink-700 hover:border-ink-500",
                    )}
                  >
                    {brokenImages[image] ? (
                      <span className="flex h-full w-full items-center justify-center bg-ink-850 text-zinc-700">
                        <ImageIcon className="h-4 w-4" aria-hidden />
                      </span>
                    ) : (
                      <img
                        src={image}
                        alt=""
                        loading="lazy"
                        className="h-full w-full object-cover"
                        onError={() =>
                          setBrokenImages((current) => ({
                            ...current,
                            [image]: true,
                          }))
                        }
                      />
                    )}
                  </button>
                ))}
              </div>
            ) : null}

            {viewerMode === "3d" && previewForMod && previewFailure ? (
              <p className="border-b border-ink-800/80 px-6 py-1.5 text-[10px] text-red-400">
                {previewFailure}
              </p>
            ) : null}

            {viewerMode === "3d" &&
            previewForMod &&
            (previewForMod.toggles.length > 0 ||
              (stageExpanded && previewForMod.parts.length > 1)) ? (
              stageExpanded ? (
                railCollapsed ? (
                  <button
                    type="button"
                    onClick={() => setRailCollapsed(false)}
                    className="absolute left-3 top-3 z-10 inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-ink-950/80 px-3 py-1.5 text-[10px] font-medium uppercase tracking-[0.12em] text-zinc-300 shadow-pop backdrop-blur transition-colors hover:border-acid-400/40 hover:text-zinc-50"
                    title="Show toggles & parts sidebar"
                  >
                    <PanelLeftOpen className="h-3.5 w-3.5 text-acid-300" aria-hidden />
                    {toggleCount > 0 ? `Toggles (${toggleCount})` : "Parts"}
                  </button>
                ) : (
                  <aside className="absolute bottom-3 left-3 top-3 z-10 flex w-[276px] flex-col overflow-hidden rounded-xl border border-white/10 bg-ink-950/85 shadow-pop backdrop-blur">
                    <div className="flex items-center justify-between gap-2 border-b border-white/5 px-3 py-2">
                      <div className="flex items-center gap-2">
                        <span className="text-[10px] font-medium uppercase tracking-[0.14em] text-zinc-400">
                          {toggleCount > 0 ? "In-game toggles" : "Parts"}
                        </span>
                        <span className="font-mono text-[10px] text-zinc-600">
                          {toggleCount > 0 ? toggleCount : previewForMod.parts.length}
                        </span>
                      </div>
                      <IconButton
                        label="Collapse sidebar"
                        onClick={() => setRailCollapsed(true)}
                        className="h-6 w-6"
                      >
                        <PanelLeftClose className="h-3.5 w-3.5" aria-hidden />
                      </IconButton>
                    </div>
                    {toggleCount > 8 ? (
                      <div className="border-b border-white/5 px-3 py-1.5">
                        <label className="flex h-7 items-center gap-1.5 rounded-lg border border-white/10 bg-ink-900/70 px-2">
                          <Search className="h-3 w-3 shrink-0 text-zinc-500" aria-hidden />
                          <input
                            type="search"
                            value={toggleSearch}
                            onChange={(event) => setToggleSearch(event.target.value)}
                            placeholder="Filter toggles…"
                            aria-label="Filter in-game toggles"
                            className="h-full w-full bg-transparent text-[11px] text-zinc-200 placeholder:text-zinc-600 focus:outline-none"
                          />
                          {toggleSearch ? (
                            <button
                              type="button"
                              onClick={() => setToggleSearch("")}
                              aria-label="Clear toggle filter"
                              className="text-zinc-500 hover:text-zinc-200"
                            >
                              <X className="h-3 w-3" aria-hidden />
                            </button>
                          ) : null}
                        </label>
                      </div>
                    ) : null}
                    {toggleCount > 0 ? (
                      <div className="min-h-0 flex-1 overflow-y-auto px-3 py-1">
                        {filteredToggles.map((toggle) => {
                          const currentVal = toggleValues[toggle.name] ?? toggle.value;
                          const rowDirty =
                            toggleValues[toggle.name] !== undefined &&
                            toggleValues[toggle.name] !== (savedValues[toggle.name] ?? "");
                          return (
                            <div
                              key={toggle.name}
                              className="flex flex-wrap items-center gap-x-2 gap-y-1.5 border-b border-white/5 py-1.5 last:border-b-0"
                              title={`$${toggle.name}`}
                            >
                              <span className="flex min-w-0 grow items-center gap-1.5 break-words text-[10px] font-medium uppercase leading-snug tracking-[0.1em] text-zinc-300">
                                {rowDirty ? (
                                  <span
                                    aria-hidden
                                    className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-300"
                                    title="Modified (not saved)"
                                  />
                                ) : null}
                                {toggle.label}
                              </span>
                              <div className="ml-auto flex min-w-0">
                                <ToggleOptions
                                  toggle={toggle}
                                  layout="rail"
                                  selected={currentVal}
                                  busy={previewBusy}
                                  onSelect={(value) =>
                                    void setToggle(toggle.name, value)
                                  }
                                />
                              </div>
                            </div>
                          );
                        })}
                        {filteredToggles.length === 0 ? (
                          <p className="py-4 text-center text-[11px] text-zinc-500">
                            No toggles match “{toggleSearch}”.
                          </p>
                        ) : null}
                      </div>
                    ) : null}
                    {previewForMod.parts.length > 1 ? (
                      <div
                        className={cn(
                          "px-3 py-2",
                          toggleCount > 0 && "border-t border-white/5",
                        )}
                      >
                        <div className="mb-1.5 flex items-center justify-between gap-2">
                          <span className="text-[10px] uppercase tracking-[0.14em] text-zinc-500">
                            Parts
                          </span>
                          <div className="flex items-center gap-2">
                            {hiddenParts.length > 0 ? (
                              <button
                                type="button"
                                onClick={() => setAllPartsVisible(true)}
                                className="text-[9px] uppercase tracking-[0.1em] text-acid-300 hover:text-acid-200"
                              >
                                Show all
                              </button>
                            ) : null}
                            <span className="font-mono text-[10px] text-zinc-600">
                              {previewForMod.parts.length}
                            </span>
                          </div>
                        </div>
                        <div className="flex max-h-28 flex-wrap gap-1.5 overflow-y-auto">
                          <PartChips
                            parts={previewForMod.parts}
                            hiddenParts={hiddenParts}
                            onToggle={togglePart}
                            onSolo={soloPart}
                          />
                        </div>
                      </div>
                    ) : null}
                    {toggleActions ? (
                      <div className="border-t border-white/5 px-3 py-2">
                        {toggleActions}
                      </div>
                    ) : null}
                  </aside>
                )
              ) : compactToggles ? (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-ink-800/80 px-6 py-2.5">
                  <span className="text-[10px] uppercase tracking-[0.14em] text-zinc-600">
                    In-game toggles
                  </span>
                  <span className="font-mono text-[10px] text-zinc-600">
                    {toggleCount}
                  </span>
                  {previewForMod.toggles.map((toggle) => {
                    const rowDirty =
                      toggleValues[toggle.name] !== undefined &&
                      toggleValues[toggle.name] !== (savedValues[toggle.name] ?? "");
                    return (
                      <div
                        key={toggle.name}
                        className="flex items-center gap-1.5"
                        title={`$${toggle.name}`}
                      >
                        <span className="flex items-center gap-1 text-[10px] uppercase tracking-[0.12em] text-zinc-400">
                          {rowDirty ? (
                            <span
                              aria-hidden
                              className="h-1.5 w-1.5 rounded-full bg-amber-300"
                            />
                          ) : null}
                          {toggle.label}
                        </span>
                        <ToggleOptions
                          toggle={toggle}
                          selected={toggleValues[toggle.name] ?? toggle.value}
                          busy={previewBusy}
                          onSelect={(value) => void setToggle(toggle.name, value)}
                        />
                      </div>
                    );
                  })}
                  {toggleActions}
                </div>
              ) : (
                <div className="border-b border-ink-800/80 px-6 py-2.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-[10px] uppercase tracking-[0.14em] text-zinc-600">
                      In-game toggles
                    </span>
                    <span className="font-mono text-[10px] text-zinc-600">
                      {toggleCount}
                    </span>
                    <label className="ml-1 flex h-6 w-36 items-center gap-1 rounded-md border border-ink-800 bg-ink-900/70 px-2">
                      <Search className="h-2.5 w-2.5 shrink-0 text-zinc-600" aria-hidden />
                      <input
                        type="search"
                        value={toggleSearch}
                        onChange={(event) => setToggleSearch(event.target.value)}
                        placeholder="Filter…"
                        aria-label="Filter in-game toggles"
                        className="h-full w-full bg-transparent text-[10px] text-zinc-300 placeholder:text-zinc-600 focus:outline-none"
                      />
                    </label>
                    {toggleActions}
                  </div>
                  <div className="mt-2 grid max-h-48 grid-cols-1 gap-x-6 gap-y-1.5 overflow-y-auto pr-1 sm:grid-cols-2">
                    {filteredToggles.map((toggle) => {
                      const rowDirty =
                        toggleValues[toggle.name] !== undefined &&
                        toggleValues[toggle.name] !== (savedValues[toggle.name] ?? "");
                      return (
                        <div
                          key={toggle.name}
                          className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1"
                          title={`$${toggle.name}`}
                        >
                          <span className="flex min-w-0 grow items-center gap-1.5 break-words text-[10px] uppercase leading-snug tracking-[0.1em] text-zinc-400">
                            {rowDirty ? (
                              <span
                                aria-hidden
                                className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-300"
                              />
                            ) : null}
                            {toggle.label}
                          </span>
                          <div className="ml-auto">
                            <ToggleOptions
                              toggle={toggle}
                              selected={toggleValues[toggle.name] ?? toggle.value}
                              busy={previewBusy}
                              onSelect={(value) =>
                                void setToggle(toggle.name, value)
                              }
                            />
                          </div>
                        </div>
                      );
                    })}
                    {filteredToggles.length === 0 ? (
                      <p className="col-span-full py-2 text-[11px] text-zinc-500">
                        No toggles match “{toggleSearch}”.
                      </p>
                    ) : null}
                  </div>
                </div>
              )
            ) : null}

            {viewerMode === "3d" &&
            previewForMod &&
            !stageExpanded &&
            previewForMod.parts.length > 1 ? (
              <div className="flex flex-wrap items-center gap-1.5 border-b border-ink-800/80 px-6 py-2.5">
                <span
                  className="mr-1 text-[10px] uppercase tracking-[0.14em] text-zinc-600"
                  title="Click a part chip to toggle · Alt+click to solo"
                >
                  Parts
                </span>
                <PartChips
                  parts={previewForMod.parts}
                  hiddenParts={hiddenParts}
                  onToggle={togglePart}
                  onSolo={soloPart}
                />
                {hiddenParts.length > 0 ? (
                  <button
                    type="button"
                    onClick={() => setAllPartsVisible(true)}
                    className="ml-auto text-[10px] uppercase tracking-[0.12em] text-acid-300 hover:text-acid-200"
                  >
                    Show all
                  </button>
                ) : null}
              </div>
            ) : null}
          </section>

          <div ref={controlsInertRef} className="space-y-6 px-6 py-6">
            <section aria-label="Actions">
              <div className="flex flex-wrap items-center gap-2 rounded-2xl border border-ink-800/80 bg-ink-900/55 p-2">
                <div className="flex min-w-0 flex-1 items-center gap-2.5 px-1.5">
                  <Switch
                    checked={mod.enabled}
                    onCheckedChange={onToggle}
                    disabled={busy}
                    label={`${mod.enabled ? "Disable" : "Enable"} ${mod.displayName}`}
                  />
                  <div className="min-w-0">
                    <p className="text-[12px] font-medium text-zinc-200">
                      {mod.enabled
                        ? `Enabled in ${activeGame?.id ?? "XXMI"}`
                        : `Disabled in ${activeGame?.id ?? "XXMI"}`}
                    </p>
                    <p className="truncate text-[10px] text-zinc-500">
                      {mod.enabled
                        ? "The folder loads with the game."
                        : "The DISABLED_ prefix keeps it out of the game."}
                    </p>
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-end gap-1">
                  <Button variant="ghost" size="sm" onClick={onOpen} disabled={busy}>
                    <FolderOpen className="h-3.5 w-3.5" aria-hidden />
                    Open
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      setRenameDraft(mod.baseName);
                      setRenameOpen(true);
                    }}
                    disabled={busy}
                  >
                    <Pencil className="h-3.5 w-3.5" aria-hidden />
                    Rename
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void handleChangePreview()}
                    loading={changingPreview}
                    disabled={busy}
                  >
                    <ImageIcon className="h-3.5 w-3.5" aria-hidden />
                    Preview
                  </Button>
                  {sourceUrl ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => void openUrl(sourceUrl)}
                    >
                      <ExternalLink className="h-3.5 w-3.5" aria-hidden />
                      GameBanana
                    </Button>
                  ) : null}
                  <IconButton
                    label="Delete mod"
                    tone="danger"
                    onClick={onDelete}
                    disabled={busy}
                    className="ml-1"
                  >
                    <Trash2 className="h-3.5 w-3.5" aria-hidden />
                  </IconButton>
                </div>
              </div>
            </section>

            <section aria-label="Information">
              <SectionHeading
                title="Information"
                action={
                  detailLoading ? (
                    <Loader2
                      className="h-3.5 w-3.5 animate-spin text-acid-400"
                      aria-hidden
                    />
                  ) : undefined
                }
              />

              {detailError && dismissedDetailError !== detailError ? (
                <Notice
                  className="mt-2"
                  message={detailError}
                  onDismiss={() => setDismissedDetailError(detailError)}
                  action={
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => void loadDetails(mod.folderName, true)}
                    >
                      Try again
                    </Button>
                  }
                />
              ) : null}

              <dl className="mt-2 grid grid-cols-2 gap-x-6 gap-y-4 rounded-2xl border border-ink-800/70 bg-ink-900/45 px-4 py-4">
                <div className="min-w-0">
                  <dt className="flex items-center gap-1 text-[9px] uppercase tracking-[0.14em] text-zinc-600">
                    <User className="h-2.5 w-2.5" aria-hidden />
                    Character
                  </dt>
                  <dd className="mt-1">
                    {editingCharacter ? (
                      <form
                        className="flex items-center gap-1"
                        onSubmit={(event) => {
                          event.preventDefault();
                          void submitCharacter();
                        }}
                      >
                        <SuggestionInput
                          value={characterDraft}
                          onChange={setCharacterDraft}
                          suggestions={characterOptions}
                          maxLength={80}
                          placeholder="Character or category"
                          ariaLabel="Character or category"
                          autoFocus
                          className="min-w-0 flex-1"
                          inputClassName="h-7 rounded-lg border-ink-600 bg-ink-950 px-2 text-[11px]"
                        />
                        <button
                          type="submit"
                          disabled={savingCharacter}
                          aria-label="Save character"
                          className="rounded p-1 text-acid-300 transition-colors hover:text-acid-200 disabled:opacity-50"
                        >
                          {savingCharacter ? (
                            <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
                          ) : (
                            <Check className="h-3 w-3" aria-hidden />
                          )}
                        </button>
                        <button
                          type="button"
                          onClick={() => void resetCharacter()}
                          disabled={savingCharacter}
                          aria-label="Reset to automatic detection"
                          title="Reset to automatic detection"
                          className="rounded p-1 text-zinc-500 transition-colors hover:text-acid-300 disabled:opacity-50"
                        >
                          <RefreshCw className="h-3 w-3" aria-hidden />
                        </button>
                        <button
                          type="button"
                          onClick={() => setEditingCharacter(false)}
                          aria-label="Cancel character edit"
                          className="rounded p-1 text-zinc-500 transition-colors hover:text-zinc-300"
                        >
                          <X className="h-3 w-3" aria-hidden />
                        </button>
                      </form>
                    ) : (
                      <span className="inline-flex max-w-full items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() => {
                            setCharacterDraft(
                              mod.character === "Uncategorized"
                                ? ""
                                : mod.character,
                            );
                            setEditingCharacter(true);
                          }}
                          title="Change character or category"
                          className="group inline-flex min-w-0 items-center gap-1 text-[12px] text-zinc-300 transition-colors hover:text-acid-300"
                        >
                          <span className="truncate">
                            {mod.character || "Uncategorized"}
                          </span>
                          <Pencil
                            className="h-2.5 w-2.5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100"
                            aria-hidden
                          />
                        </button>
                        {mod.characterManual ? (
                          <span
                            title="Chosen by you; rescans keep this category"
                            className="shrink-0 rounded border border-ink-600 bg-ink-800/70 px-1 py-0.5 font-display text-[8px] uppercase tracking-[0.12em] text-zinc-500"
                          >
                            manual
                          </span>
                        ) : null}
                      </span>
                    )}
                  </dd>
                </div>
                <InfoItem
                  icon={User}
                  label="Author"
                  value={mod.metadata?.author?.trim() || "—"}
                />
                <InfoItem
                  icon={Tag}
                  label="Version"
                  value={mod.metadata?.version?.trim() || "—"}
                />
                <InfoItem
                  icon={CalendarDays}
                  label="Installed"
                  value={formatIsoDate(details?.installedAt)}
                />
                <InfoItem
                  icon={HardDrive}
                  label="Folder size"
                  value={details ? formatBytes(details.folderSize) : "…"}
                />
                <InfoItem
                  icon={ExternalLink}
                  label="Source"
                  value={
                    gameBananaId ? `GameBanana #${gameBananaId}` : "Local / unknown"
                  }
                />
                <div className="col-span-2 min-w-0">
                  <dt className="text-[9px] uppercase tracking-[0.14em] text-zinc-600">
                    Folder
                  </dt>
                  <dd
                    className="mt-1 truncate font-mono text-[10px] text-zinc-500"
                    title={mod.folderName}
                  >
                    {mod.folderName}
                  </dd>
                </div>
              </dl>
            </section>

            <section aria-label="Hotkeys">
              <SectionHeading
                title={
                  <span className="flex items-center gap-2">
                    Hotkeys
                    {hotkeys && hotkeys.length > 0 ? (
                      <span className="font-mono text-[10px] normal-case tracking-normal text-zinc-600">
                        {hotkeys.length}
                      </span>
                    ) : null}
                    {modConflicts.length > 0 ? (
                      <Badge tone="hot">Conflict</Badge>
                    ) : null}
                  </span>
                }
                action={
                  <div className="flex items-center gap-3">
                    <label
                      className="flex cursor-pointer items-center gap-1.5 text-[10px] text-zinc-500 transition-colors hover:text-zinc-300"
                      title="Write NO_MODIFIERS so presses with Ctrl/Alt/Shift don't trigger the binding"
                    >
                      <input
                        type="checkbox"
                        checked={captureNoModifiers}
                        onChange={(event) =>
                          setCaptureNoModifiers(event.target.checked)
                        }
                        className="h-3 w-3 rounded accent-acid-400"
                      />
                      No modifiers
                    </label>
                    <IconButton
                      label="Rescan hotkeys"
                      onClick={() => void loadHotkeys(mod.folderName, true)}
                    >
                      <RefreshCw className="h-3 w-3" aria-hidden />
                    </IconButton>
                  </div>
                }
              />

              {hotkeyLoading && !hotkeys ? (
                <div className="mt-3 flex items-center gap-2 text-[11px] text-zinc-500">
                  <Loader2
                    className="h-3.5 w-3.5 animate-spin text-acid-400"
                    aria-hidden
                  />
                  Reading hotkeys…
                </div>
              ) : null}

              {hotkeyError && dismissedHotkeyError !== hotkeyError ? (
                <Notice
                  className="mt-2"
                  message={hotkeyError}
                  onDismiss={() => setDismissedHotkeyError(hotkeyError)}
                  action={
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => void loadHotkeys(mod.folderName, true)}
                    >
                      Try again
                    </Button>
                  }
                />
              ) : null}

              {modConflicts.length > 0 ? (
                <div className="mt-2 rounded-xl border border-hot-500/25 bg-hot-500/[0.04] p-3">
                  <p className="flex items-center gap-1.5 text-[11px] font-medium text-hot-400">
                    <AlertTriangle className="h-3.5 w-3.5" aria-hidden />
                    {modConflicts.length} hotkey conflict
                    {modConflicts.length === 1 ? "" : "s"} with enabled mods
                  </p>
                  <ul className="mt-1.5 space-y-1">
                    {modConflicts.slice(0, 4).map((conflict, index) => (
                      <li
                        key={`${conflict.key}-${conflict.binding}-${index}`}
                        className="text-[10px] leading-relaxed text-zinc-400"
                      >
                        <span className="font-mono text-hot-300">
                          {conflict.binding || conflict.key}
                        </span>
                        <span className="text-zinc-600"> — </span>
                        {[
                          ...new Set(
                            conflict.others.map((entry) => entry.displayName),
                          ),
                        ].join(", ")}
                      </li>
                    ))}
                  </ul>
                </div>
              ) : isScanningConflicts && mod.enabled ? (
                <p className="mt-2 flex items-center gap-1.5 text-[10px] text-zinc-600">
                  <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
                  Checking other enabled mods…
                </p>
              ) : null}

              {!hotkeyLoading && hotkeys && hotkeys.length === 0 ? (
                <p className="mt-2 rounded-xl border border-dashed border-ink-800 px-3 py-3 text-[11px] text-zinc-600">
                  No `[Key…]` bindings found in this mod&apos;s INI files.
                </p>
              ) : null}

              {hotkeyGroups.length > 0 ? (
                <div className="mt-2 overflow-hidden rounded-2xl border border-ink-800/80 bg-ink-900/40">
                  <div className="divide-y divide-ink-800/70">
                    {hotkeyGroups.map(([file, entries]) => (
                      <div key={file} className="px-3.5 py-3">
                        <p
                          className="truncate font-mono text-[10px] text-zinc-600"
                          title={file}
                        >
                          {file}
                        </p>
                        <ul className="mt-2 space-y-1">
                          {entries.map((hotkey) => {
                            const key = hotkeyKey(hotkey);
                            const draft = hotkeyDrafts[key] ?? {
                              binding: hotkey.binding,
                              actionType: hotkey.actionType,
                            };
                            const dirty =
                              draft.binding !== hotkey.binding ||
                              draft.actionType !== hotkey.actionType;
                            return (
                              <li
                                key={key}
                                className={cn(
                                  "group rounded-xl px-2 py-2 transition-colors",
                                  dirty
                                    ? "bg-amber-400/[0.04] ring-1 ring-inset ring-amber-400/20"
                                    : "hover:bg-ink-900/70",
                                )}
                              >
                                <div className="flex items-center gap-2">
                                  <KeyCapture
                                    value={draft.binding}
                                    capturing={capturingHotkey === key}
                                    noModifiers={captureNoModifiers}
                                    disabled={savingHotkeys}
                                    onToggle={() =>
                                      setCapturingHotkey((current) =>
                                        current === key ? null : key,
                                      )
                                    }
                                    onCommit={(binding) => {
                                      setHotkeyDraft(hotkey, { binding });
                                      setCapturingHotkey(null);
                                    }}
                                  />
                                  <span aria-hidden className="text-zinc-700">
                                    →
                                  </span>
                                  <span
                                    className="min-w-0 flex-1 truncate text-[11px] text-zinc-300"
                                    title={describeHotkey(
                                      hotkey.section,
                                      hotkey.description,
                                    )}
                                  >
                                    {describeHotkey(
                                      hotkey.section,
                                      hotkey.description,
                                    )}
                                  </span>
                                  {hotkey.options > 1 ? (
                                    <span className="shrink-0 font-mono text-[9px] text-zinc-600">
                                      {hotkey.options} options
                                    </span>
                                  ) : null}
                                  {dirty ? (
                                    <IconButton
                                      label={`Discard change to ${hotkey.section}`}
                                      onClick={() =>
                                        setHotkeyDrafts((current) => {
                                          const next = { ...current };
                                          delete next[key];
                                          return next;
                                        })
                                      }
                                    >
                                      <Undo2 className="h-3 w-3" aria-hidden />
                                    </IconButton>
                                  ) : null}
                                </div>
                                <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 pl-2 font-mono text-[9px] text-zinc-600">
                                  <span>[{hotkey.section}]</span>
                                  <label
                                    className="inline-flex items-center gap-1"
                                    title="How the key press is interpreted"
                                  >
                                    <span className="sr-only">Action type</span>
                                    <select
                                      value={draft.actionType}
                                      disabled={savingHotkeys}
                                      onChange={(event) =>
                                        setHotkeyDraft(hotkey, {
                                          actionType: event.target.value,
                                        })
                                      }
                                      className="h-5 rounded border border-ink-700 bg-ink-900 px-1 font-mono text-[9px] uppercase tracking-[0.1em] text-zinc-300 transition-colors hover:border-ink-600 focus:border-acid-400/60 focus:outline-none disabled:opacity-50"
                                    >
                                      {HOTKEY_TYPES.map((type) => (
                                        <option
                                          key={type}
                                          value={type}
                                          className="bg-ink-900 text-zinc-200"
                                        >
                                          {type}
                                        </option>
                                      ))}
                                      {draft.actionType === "custom" ? (
                                        <option
                                          value="custom"
                                          disabled
                                          className="bg-ink-900 text-zinc-500"
                                        >
                                          custom
                                        </option>
                                      ) : null}
                                    </select>
                                  </label>
                                  {dirty ? (
                                    <span className="rounded border border-amber-400/25 px-1 py-0.5 uppercase tracking-[0.1em] text-amber-300/80">
                                      pending
                                    </span>
                                  ) : null}
                                  {hotkey.condition ? (
                                    <span
                                      className="min-w-0 truncate text-cyan-300/60"
                                      title={hotkey.condition}
                                    >
                                      if {hotkey.condition}
                                    </span>
                                  ) : null}
                                </div>
                              </li>
                            );
                          })}
                        </ul>
                      </div>
                    ))}
                  </div>
                </div>
              ) : null}
            </section>

            <section aria-label="Notes">
              <SectionHeading
                title="Notes"
                action={
                  notesDirty ? (
                    <span className="text-[10px] text-amber-300/80">Unsaved</span>
                  ) : undefined
                }
              />
              <textarea
                value={notesDraft}
                onChange={(event) => setNotesDraft(event.target.value)}
                rows={4}
                placeholder="Add your own notes about this mod…"
                className="mt-2 w-full resize-y rounded-xl border border-ink-800 bg-ink-900/50 px-3.5 py-2.5 text-[12px] leading-relaxed text-zinc-200 placeholder:text-zinc-600 focus:border-ink-600 focus:outline-none"
              />
              <div className="mt-2 flex justify-end">
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => void handleSaveNotes()}
                  loading={savingNotes}
                  disabled={!notesDirty}
                >
                  Save notes
                </Button>
              </div>
            </section>
          </div>
        </div>

        {dirtyDrafts.length > 0 ? (
          <footer
            ref={footerInertRef}
            className="flex shrink-0 items-center justify-between gap-3 border-t border-amber-400/20 bg-ink-950/95 px-6 py-3 shadow-[0_-12px_30px_-24px_rgba(0,0,0,0.9)] backdrop-blur"
          >
            <p className="min-w-0 text-[11px] text-zinc-400">
              <span className="font-mono text-amber-300">
                {dirtyDrafts.length}
              </span>{" "}
              unsaved hotkey{dirtyDrafts.length === 1 ? "" : "s"}
              <span className="ml-1.5 hidden text-zinc-600 sm:inline">
                · edits stay local until you save
              </span>
            </p>
            <div className="flex shrink-0 items-center gap-2">
              <Button
                variant="ghost"
                size="sm"
                onClick={discardHotkeyDrafts}
                disabled={savingHotkeys}
              >
                Discard
              </Button>
              <Button
                variant="primary"
                size="sm"
                onClick={() => void handleSaveHotkeys()}
                loading={savingHotkeys}
              >
                Save all
              </Button>
            </div>
          </footer>
        ) : null}
      </aside>

      {renameOpen ? (
        <div
          // Above the expanded stage (z-[75]) so the dialog is never buried
          // under the full-window preview.
          className="fixed inset-0 z-[80] flex items-center justify-center bg-ink-950/70 p-6 backdrop-blur-sm"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget && !renaming) {
              setRenameOpen(false);
            }
          }}
        >
          <form
            className="w-full max-w-md animate-fade-in rounded-2xl border border-ink-700 bg-ink-900 p-5 shadow-pop"
            onSubmit={(event) => {
              event.preventDefault();
              void submitRename();
            }}
          >
            <h3 className="font-display text-[15px] font-semibold text-zinc-100">
              Rename mod folder
            </h3>
            <p className="mt-1.5 text-[11px] leading-relaxed text-zinc-500">
              Only the folder name changes. The current enabled or disabled state
              is preserved.
            </p>
            <input
              value={renameDraft}
              onChange={(event) => setRenameDraft(event.target.value)}
              autoFocus
              disabled={renaming}
              aria-label="New mod folder name"
              className="mt-4 h-9 w-full rounded-lg border border-ink-700 bg-ink-950/60 px-3 text-[12px] text-zinc-200 focus:border-acid-400/60 focus:outline-none"
            />
            <div className="mt-4 flex justify-end gap-2">
              <Button
                variant="ghost"
                onClick={() => setRenameOpen(false)}
                disabled={renaming}
              >
                Cancel
              </Button>
              <Button
                type="submit"
                variant="primary"
                loading={renaming}
                disabled={!renameDraft.trim()}
              >
                Rename
              </Button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
}

/**
 * `inert` takes a subtree out of the tab order and the accessibility tree.
 * React 18 has no typed prop for the attribute, so the callback ref writes it
 * onto the node. A callback ref also runs when the node mounts, which matters
 * for the footer: it only exists while hotkey edits are pending, and an effect
 * keyed on `active` alone would leave it focusable. Chromium 102+ implements
 * the attribute; the app's WebView2 floor is 105.
 */
function useInertRef(active: boolean) {
  return useCallback(
    (node: HTMLElement | null) => {
      if (!node) return;
      if (active) node.setAttribute("inert", "");
      else node.removeAttribute("inert");
    },
    [active],
  );
}

function ViewerTab({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      className={cn(
        "inline-flex h-7 items-center gap-1.5 rounded-full px-2.5 text-[10px] font-medium transition-colors",
        active
          ? "bg-zinc-100 text-ink-950"
          : "text-zinc-400 hover:text-zinc-100",
      )}
    >
      {children}
    </button>
  );
}

function StageToggle({
  active,
  label,
  title,
  onClick,
}: {
  active: boolean;
  label: string;
  title: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      title={title}
      className={cn(
        "rounded-full px-2 py-1 text-[9px] font-medium uppercase tracking-[0.12em] transition-colors",
        active
          ? "bg-acid-400/15 text-acid-300"
          : "text-zinc-500 hover:text-zinc-200",
      )}
    >
      {label}
    </button>
  );
}

function SectionHeading({
  title,
  action,
}: {
  title: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-2">
      <h3 className="flex items-center gap-2 text-[11px] font-medium uppercase tracking-[0.14em] text-zinc-500">
        {title}
      </h3>
      {action}
    </div>
  );
}

function InfoItem({
  icon: Icon,
  label,
  value,
}: {
  icon: LucideIcon;
  label: string;
  value: string;
}) {
  return (
    <div className="min-w-0">
      <dt className="flex items-center gap-1 text-[9px] uppercase tracking-[0.14em] text-zinc-600">
        <Icon className="h-2.5 w-2.5" aria-hidden />
        {label}
      </dt>
      <dd className="mt-1 truncate text-[12px] text-zinc-300" title={value}>
        {value}
      </dd>
    </div>
  );
}

function CarouselButton({
  side,
  label,
  onClick,
}: {
  side: "left" | "right";
  label: string;
  onClick: () => void;
}) {
  const Icon = side === "left" ? ChevronLeft : ChevronRight;

  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      className={cn(
        "absolute top-1/2 flex h-8 w-8 -translate-y-1/2 items-center justify-center rounded-full border border-white/10 bg-ink-950/70 text-zinc-200 backdrop-blur transition-colors hover:bg-ink-900",
        side === "left" ? "left-2" : "right-2",
      )}
    >
      <Icon className="h-4 w-4" aria-hidden />
    </button>
  );
}
