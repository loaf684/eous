import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  FolderOpen,
  Image as ImageIcon,
  Keyboard,
  Pencil,
  Star,
  Trash2,
  X,
} from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Switch } from "@/components/ui/Switch";
import { useCharacterCatalog } from "@/lib/characterCatalog";
import { compareModCategories } from "@/lib/modCategoryOrder";
import { useHotkeysStore } from "@/store/hotkeys";
import { useModsStore } from "@/store/mods";
import { usePreviewStore } from "@/store/preview";
import { useSettingsStore } from "@/store/settings";
import type { InstalledMod, ModHotkey } from "@/types/mods";
import { HotkeysSection, hotkeyKey, type HotkeyDraft } from "./detail/HotkeysSection";
import { ModInfoSection, RenameModDialog } from "./detail/ModInfoSection";
import {
  PreviewStage,
  warmModelViewerChunk,
  type ViewerMode,
} from "./detail/PreviewStage";
import { SectionHeading, useInertRef } from "./detail/Primitives";
import { ToggleActions, ToggleOptions } from "./detail/ToggleControls";

export { ToggleActions, ToggleOptions };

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

const TEXTURE_WARNING_PREFIX = "texture could not be decoded";
const MESH_WARNING_PREFIX = "mesh pairing";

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
  const savePreviewBytes = useModsStore((state) => state.savePreviewBytes);
  const setFavorite = useModsStore((state) => state.setFavorite);
  const setTags = useModsStore((state) => state.setTags);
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
  const pbrMaps = usePreviewStore((state) => state.pbrMaps);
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
  const setPbrMaps = usePreviewStore((state) => state.setPbrMaps);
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
  const [capturingSnapshot, setCapturingSnapshot] = useState(false);
  const captureRef = useRef<(() => Promise<Uint8Array | null>) | null>(null);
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
  const [hotkeyDrafts, setHotkeyDrafts] = useState<Record<string, HotkeyDraft>>({});
  const [savingHotkeys, setSavingHotkeys] = useState(false);
  const [dismissedDetailError, setDismissedDetailError] = useState<string | null>(null);
  const [dismissedHotkeyError, setDismissedHotkeyError] = useState<string | null>(null);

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

  const availableTags = useMemo(() => {
    const seen = new Map<string, string>();
    for (const item of allMods ?? []) {
      for (const tag of item.tags ?? []) {
        const key = tag.toLowerCase();
        if (!seen.has(key)) seen.set(key, tag);
      }
    }
    return [...seen.values()].sort((a, b) => a.localeCompare(b));
  }, [allMods]);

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

  useEffect(() => {
    if (!mod.enabled) return;
    if (!hotkeys || hotkeys.length === 0) return;
    void scanConflicts();
  }, [mod.folderName, mod.enabled, hotkeys, scanConflicts]);

  useEffect(() => {
    setActiveImage(0);
    setBrokenImages({});
  }, [mod.folderName]);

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
      if (expanded) {
        setExpanded(false);
        return;
      }
      onClose();
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, renameOpen, expanded]);

  const images = useMemo(() => {
    const local = (details?.previews ?? []).map((path) => convertFileSrc(path));
    if (local.length > 0) return local;

    const remote = mod.metadata?.thumbnailUrl;
    return remote ? [remote] : [];
  }, [details?.previews, mod.metadata?.thumbnailUrl]);

  useEffect(() => {
    setViewerMode(images.length > 0 ? "image" : "3d");
  }, [mod.folderName, images.length]);

  useEffect(() => {
    if (viewerMode !== "3d") return;
    warmModelViewerChunk();
    if (previewFolder === mod.folderName) return;
    void loadPreview(mod.folderName);
  }, [viewerMode, mod.folderName, previewFolder, loadPreview]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const tag = target?.tagName;
      const typing =
        tag === "INPUT" ||
        tag === "TEXTAREA" ||
        tag === "SELECT" ||
        Boolean(target?.isContentEditable);
      if (typing || renameOpen || capturingHotkey) return;
      if (event.ctrlKey || event.metaKey || event.altKey) return;

      if (viewerMode === "image" && images.length > 1) {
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
        return;
      }

      const has3dParts =
        preview?.modFolder === mod.folderName && preview.parts.length > 0;
      if (viewerMode !== "3d" || !has3dParts) return;

      const key = event.key.toLowerCase();
      if (key === "1") {
        event.preventDefault();
        setShadingMode("studio");
      } else if (key === "2") {
        event.preventDefault();
        setShadingMode("anime");
      } else if (key === "3") {
        event.preventDefault();
        setShadingMode("flat");
      } else if (key === "o") {
        event.preventDefault();
        setOutline(!outline);
      } else if (key === "w") {
        event.preventDefault();
        setWireframe(!wireframe);
      } else if (key === "m") {
        event.preventDefault();
        setPbrMaps(!pbrMaps);
      } else if (key === "g") {
        event.preventDefault();
        setShowFloor(!showFloor);
      } else if (key === "r") {
        event.preventDefault();
        triggerCameraPreset("front");
      } else if (key === "f") {
        event.preventDefault();
        setExpanded((current) => !current);
      } else if (event.code === "Space") {
        event.preventDefault();
        setTurntable(!turntable);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    viewerMode,
    images.length,
    renameOpen,
    capturingHotkey,
    outline,
    wireframe,
    pbrMaps,
    showFloor,
    turntable,
    setShadingMode,
    setOutline,
    setWireframe,
    setPbrMaps,
    setShowFloor,
    triggerCameraPreset,
    setTurntable,
    preview,
    mod.folderName,
  ]);

  const previewForMod = preview?.modFolder === mod.folderName ? preview : null;
  const previewBusy = previewLoading && previewFolder === mod.folderName;
  const previewFailure =
    previewError && previewFolder === mod.folderName ? previewError : null;
  const partsWithoutDiffuse =
    previewForMod?.parts.filter((part) => !part.texture).length ?? 0;

  const undecodedTextures = useMemo(
    () =>
      (previewForMod?.warnings ?? []).filter((warning) =>
        warning.startsWith(TEXTURE_WARNING_PREFIX),
      ),
    [previewForMod],
  );
  const mispairedParts = useMemo(
    () =>
      (previewForMod?.warnings ?? []).filter((warning) =>
        warning.startsWith(MESH_WARNING_PREFIX),
      ),
    [previewForMod],
  );

  const togglesOverridden = Object.keys(toggleValues).length > 0;
  const hasSavedToggles = Object.keys(savedValues).length > 0;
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

  const hasPreviewParts = (previewForMod?.parts.length ?? 0) > 0;
  const hasAuxMaps =
    previewForMod?.parts.some((part) => Boolean(part.lightMap || part.materialMap)) ??
    false;
  const stageExpanded = expanded && viewerMode === "3d" && hasPreviewParts;

  const handleCaptureSnapshot = async () => {
    if (capturingSnapshot || !captureRef.current) return;
    setCapturingSnapshot(true);
    try {
      const bytes = await captureRef.current();
      if (bytes && bytes.byteLength > 0) {
        const updated = await savePreviewBytes(mod.folderName, bytes);
        if (updated) {
          await loadDetails(mod.folderName, true);
        }
      }
    } finally {
      setCapturingSnapshot(false);
    }
  };

  useEffect(() => {
    if (!stageExpanded && expanded) setExpanded(false);
  }, [stageExpanded, expanded]);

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

  const resetCharacter = async () => {
    setSavingCharacter(true);
    const saved = await setCharacter(mod.folderName, null);
    setSavingCharacter(false);
    if (saved) setEditingCharacter(false);
  };

  const setHotkeyDraft = (hotkey: ModHotkey, patch: Partial<HotkeyDraft>) => {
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
            <IconButton
              label={mod.favorite ? "Remove from favorites" : "Add to favorites"}
              onClick={() => void setFavorite(mod.folderName, !mod.favorite)}
              className="shrink-0"
            >
              <Star
                className={
                  mod.favorite
                    ? "h-4 w-4 fill-amber-300 text-amber-300"
                    : "h-4 w-4 text-zinc-500"
                }
                aria-hidden
              />
            </IconButton>
            <IconButton label="Close details" onClick={onClose} className="shrink-0">
              <X className="h-4 w-4" aria-hidden />
            </IconButton>
          </div>
        </header>

        <div className="min-h-0 flex-1 overflow-y-auto">
          <PreviewStage
            mod={mod}
            viewerMode={viewerMode}
            onViewerModeChange={setViewerMode}
            stageExpanded={stageExpanded}
            onToggleExpanded={() => setExpanded((current) => !current)}
            images={images}
            activeImage={activeImage}
            onActiveImageChange={setActiveImage}
            brokenImages={brokenImages}
            onMarkBrokenImage={(url) =>
              setBrokenImages((current) => ({ ...current, [url]: true }))
            }
            previewForMod={previewForMod}
            previewBusy={previewBusy}
            previewFailure={previewFailure}
            hasPreviewParts={hasPreviewParts}
            partsWithoutDiffuse={partsWithoutDiffuse}
            mispairedParts={mispairedParts}
            undecodedTextures={undecodedTextures}
            hiddenParts={hiddenParts}
            wireframe={wireframe}
            outline={outline}
            pbrMaps={pbrMaps}
            hasAuxMaps={hasAuxMaps}
            shadingMode={shadingMode}
            backdrop={backdrop}
            turntable={turntable}
            showFloor={showFloor}
            yawOffset={yawOffset}
            cameraPreset={cameraPreset}
            captureRef={captureRef}
            capturingSnapshot={capturingSnapshot}
            togglesDirty={togglesDirty}
            togglesOverridden={togglesOverridden}
            toggleValues={toggleValues}
            savedValues={savedValues}
            toggleSearch={toggleSearch}
            onToggleSearchChange={setToggleSearch}
            filteredToggles={filteredToggles}
            railCollapsed={railCollapsed}
            onRailCollapsedChange={setRailCollapsed}
            toggleActions={toggleActions}
            onReloadPreview={() => void reloadPreview()}
            onSetShadingMode={setShadingMode}
            onSetBackdrop={setBackdrop}
            onTriggerCameraPreset={triggerCameraPreset}
            onSetTurntable={setTurntable}
            onRotateYaw90={rotateYaw90}
            onSetShowFloor={setShowFloor}
            onSetOutline={setOutline}
            onSetPbrMaps={setPbrMaps}
            onSetWireframe={setWireframe}
            onCaptureSnapshot={() => void handleCaptureSnapshot()}
            onSelectToggle={(name, value) => void setToggle(name, value)}
            onTogglePart={togglePart}
            onSoloPart={soloPart}
            onShowAllParts={() => setAllPartsVisible(true)}
          />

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

            <ModInfoSection
              mod={mod}
              details={details}
              detailLoading={detailLoading}
              detailError={detailError}
              dismissedDetailError={dismissedDetailError}
              onDismissDetailError={setDismissedDetailError}
              onRetryDetails={() => void loadDetails(mod.folderName, true)}
              editingCharacter={editingCharacter}
              characterDraft={characterDraft}
              characterOptions={characterOptions}
              savingCharacter={savingCharacter}
              onStartEditCharacter={() => {
                setCharacterDraft(
                  mod.character === "Uncategorized" ? "" : mod.character,
                );
                setEditingCharacter(true);
              }}
              onCharacterDraftChange={setCharacterDraft}
              onSubmitCharacter={() => void submitCharacter()}
              onResetCharacter={() => void resetCharacter()}
              onCancelCharacter={() => setEditingCharacter(false)}
              gameBananaId={gameBananaId}
              availableTags={availableTags}
              onSaveTags={(tags) => setTags(mod.folderName, tags)}
            />

            <HotkeysSection
              modEnabled={mod.enabled}
              hotkeys={hotkeys}
              hotkeyGroups={hotkeyGroups}
              hotkeyLoading={hotkeyLoading}
              hotkeyError={hotkeyError}
              dismissedHotkeyError={dismissedHotkeyError}
              onDismissError={setDismissedHotkeyError}
              onRescan={() => void loadHotkeys(mod.folderName, true)}
              modConflicts={modConflicts}
              isScanningConflicts={isScanningConflicts}
              captureNoModifiers={captureNoModifiers}
              onCaptureNoModifiersChange={setCaptureNoModifiers}
              capturingHotkey={capturingHotkey}
              onCapturingHotkeyChange={setCapturingHotkey}
              hotkeyDrafts={hotkeyDrafts}
              savingHotkeys={savingHotkeys}
              onUpdateDraft={setHotkeyDraft}
              onDiscardOne={(key) =>
                setHotkeyDrafts((current) => {
                  const next = { ...current };
                  delete next[key];
                  return next;
                })
              }
            />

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
              <span className="font-mono text-amber-300">{dirtyDrafts.length}</span>{" "}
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

      <RenameModDialog
        open={renameOpen}
        draft={renameDraft}
        renaming={renaming}
        onDraftChange={setRenameDraft}
        onClose={() => setRenameOpen(false)}
        onSubmit={() => void submitRename()}
      />
    </div>
  );
}
