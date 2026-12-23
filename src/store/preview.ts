import { create } from "zustand";

import { whenMeshoptReady } from "@/features/preview/meshopt";
import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import type {
  CameraPreset,
  MeshPreview,
  PreviewToggle,
  PreviewToggleSave,
  PreviewToggleSync,
  ShadingMode,
  StageBackdrop,
} from "@/types/preview";

const SHADING_KEY = "zzmm.preview.shading";
const BACKDROP_KEY = "zzmm.preview.backdrop";
const PBR_MAPS_KEY = "zzmm.preview.pbrMaps";

function readPbrMaps(): boolean {
  try {
    const v = localStorage.getItem(PBR_MAPS_KEY);
    return v !== "0";
  } catch {
    return true;
  }
}

function readShadingMode(): ShadingMode {
  try {
    const v = localStorage.getItem(SHADING_KEY);
    return v === "anime" || v === "flat" ? v : "studio";
  } catch {
    return "studio";
  }
}

function readBackdrop(): StageBackdrop {
  try {
    const v = localStorage.getItem(BACKDROP_KEY);
    return v === "neutral" || v === "light" ? v : "dark";
  } catch {
    return "dark";
  }
}

interface PreviewStore {
  modFolder: string | null;
  preview: MeshPreview | null;
  isLoading: boolean;
  error: string | null;

  hiddenParts: string[];
  wireframe: boolean;
  outline: boolean;
  pbrMaps: boolean;
  shadingMode: ShadingMode;
  backdrop: StageBackdrop;
  turntable: boolean;
  showFloor: boolean;
  yawOffset: number;
  cameraPreset: { preset: CameraPreset; seq: number } | null;
  /**
   * Explicit `$variable` choices staged by the panel, keyed by lower-cased
   * variable name. They change the preview only: the mod's `d3dx_user.ini` is
   * written when the user saves, so a value the user is still trying on never
   * reaches the game.
   */
  toggleValues: Record<string, string>;
  /**
   * The values already saved for this mod (the app's per-mod store, and the
   * game's `d3dx_user.ini` when the save went through), so the panel can say
   * whether the staged ones still differ.
   */
  savedValues: Record<string, string>;
  /**
   * Initial values reported by the preview when the mod first opened, so
   * reverting a staged toggle back to its baseline clears the dirty indicator.
   */
  initialValues: Record<string, string>;
  /**
   * The last save's outcome for the loaded mod, so the panel can say where the
   * values went and which toggles it could not place.
   */
  toggleSave: PreviewToggleSave | null;
  /**
   * The last status from the watcher that keeps the saved values in
   * `d3dx_user.ini` while the game runs; null until it reports something.
   */
  toggleSync: PreviewToggleSync | null;

  load: (folderName: string) => Promise<void>;
  /**
   * Drop the mod on screen and its staged values. A profile switch leaves every
   * mod behind, so nothing about the previous one may stay on screen.
   */
  clear: () => void;
  reload: () => Promise<void>;
  setToggle: (name: string, value: string) => Promise<void>;
  saveToggles: () => Promise<void>;
  /** Drop the staged values and go back to the ones the game already loads. */
  discardToggles: () => Promise<void>;
  /**
   * Drop the staged values without staging the saved ones. The panel calls this
   * as it closes, so a variant tried out there never carries into the next open.
   */
  resetStaged: () => Promise<void>;
  setToggleSync: (status: PreviewToggleSync) => void;
  togglePart: (name: string) => void;
  setAllPartsVisible: (visible: boolean) => void;
  /** Show every part again; the panel calls this as it closes. */
  resetParts: () => void;
  setWireframe: (wireframe: boolean) => void;
  setOutline: (outline: boolean) => void;
  setPbrMaps: (enabled: boolean) => void;
  setShadingMode: (mode: ShadingMode) => void;
  setBackdrop: (backdrop: StageBackdrop) => void;
  setTurntable: (turntable: boolean) => void;
  setShowFloor: (showFloor: boolean) => void;
  rotateYaw90: () => void;
  triggerCameraPreset: (preset: CameraPreset) => void;
}

/**
 * ZZZ mods ship `$Socks` and `$Legs` as two variants of the same region: the
 * stocking draw carries the lower legs with it, and the leg draw is the bare
 * version of exactly that piece. Flipping one without the other therefore either
 * leaves a hole below the knee or draws two leg meshes on top of each other, so
 * the preview stages them as one pair: socks on shows stockings, socks off shows
 * the mod's bare legs.
 *
 * Only a mod that offers both as binary switches is paired; anything else is
 * left exactly as the INI declares it.
 */
const LEG_PAIR = new Set(["socks", "legs"]);

function legPairCompanion(
  name: string,
  value: string,
  toggles: PreviewToggle[],
  staged: Record<string, string>,
): Record<string, string> | null {
  if (!LEG_PAIR.has(name) || (value !== "0" && value !== "1")) return null;

  const partner = toggles.find((entry) => LEG_PAIR.has(entry.name) && entry.name !== name);
  if (!partner) return null;
  if (!partner.options.every((option) => option === "0" || option === "1")) return null;

  const partnerValue = staged[partner.name] ?? partner.value;
  const wanted = value === "1" ? "0" : "1";
  return partnerValue === wanted ? null : { [partner.name]: wanted };
}

export const usePreviewStore = create<PreviewStore>((set, get) => {
  // A newer build supersedes any older one still decoding; only the latest
  // response may land, so quick toggle clicks never show a stale variant.
  let request = 0;
  // A newer load supersedes an older one still reading the stored values, so
  // switching mods quickly cannot start a build for the mod that was left.
  let loadRequest = 0;

  /**
   * Fill in the switches the mod offers, once the model is on screen.
   *
   * The list costs a re-walk of every INI per candidate value - on a mod with
   * many selectors that is tens of seconds - so it is never in the path that
   * puts the model on screen.
   */
  const loadControls = async (folderName: string, ticket: number) => {
    try {
      const controls = await api.preview.controls(folderName, get().toggleValues);
      if (ticket !== request || get().modFolder !== folderName) return;

      // Only toggles the mesh actually offers are tracked: a stored value for a
      // variable the mod no longer exposes must not mark the strip dirty.
      const offered = new Set(controls.map((toggle) => toggle.name));
      const preview = get().preview;
      const existingInitial = get().initialValues;
      const nextInitial =
        Object.keys(existingInitial).length > 0
          ? existingInitial
          : Object.fromEntries(controls.map((toggle) => [toggle.name, toggle.value]));
      set({
        preview: preview ? { ...preview, toggles: controls } : preview,
        initialValues: nextInitial,
        toggleValues: Object.fromEntries(
          Object.entries(get().toggleValues).filter(([name]) => offered.has(name)),
        ),
      });
    } catch (error) {
      // Losing the switches only costs the strip; the mesh is already drawn and
      // stays usable, so the failure is reported rather than thrown.
      if (ticket !== request || get().modFolder !== folderName) return;
      set({ error: toUserMessage(error) });
    }
  };

  const build = async (
    folderName: string,
    toggleValues: Record<string, string>,
    keepPreview: boolean,
  ) => {
    const ticket = ++request;
    // Restore the last accepted choice if a rebuild fails, so the controls and
    // the kept mesh stay in agreement.
    const previousToggles = keepPreview ? get().toggleValues : {};
    // A rebuild's mesh response carries no control list (`loadControls` asks
    // for it separately after the mesh lands). Keep the list the panel already
    // shows while that probe runs, or every toggle click makes the strip vanish
    // and reappear, shifting the rows under the pointer.
    const retainedToggles = keepPreview ? get().preview?.toggles ?? [] : [];
    set({
      modFolder: folderName,
      isLoading: true,
      error: null,
      toggleValues,
      ...(keepPreview ? {} : { preview: null }),
    });

    try {
      // The mesh arrives encoded: the decoder that reads it is fetched while
      // the backend is still building the preview, so the first open pays for
      // both at once and every later part decode is synchronous.
      const [preview] = await Promise.all([
        api.preview.load(folderName, toggleValues),
        whenMeshoptReady(),
      ]);
      if (ticket !== request || get().modFolder !== folderName) return;
      // A toggle change can add or drop parts: prune hidden names that the new
      // mesh no longer contains so a stale entry never hides a future part.
      const visible = new Set(preview.parts.map((part) => part.name));
      const hiddenParts = get().hiddenParts.filter((name) => visible.has(name));
      set({
        preview:
          retainedToggles.length > 0
            ? { ...preview, toggles: retainedToggles }
            : preview,
        isLoading: false,
        hiddenParts,
        // The switches arrive separately (see `loadControls`), so the staged
        // values are pruned once they do.
        toggleValues,
      });

      void loadControls(folderName, ticket);
    } catch (error) {
      if (ticket !== request || get().modFolder !== folderName) return;
      // A rebuild keeps the last good mesh so its controls stay usable; the
      // error is surfaced next to them instead of replacing the viewer.
      set({
        isLoading: false,
        error: toUserMessage(error),
        toggleValues: previousToggles,
      });
    }
  };

  return {
    modFolder: null,
    preview: null,
    isLoading: false,
    error: null,

    hiddenParts: [],
    wireframe: false,
    outline: true,
    pbrMaps: readPbrMaps(),
    shadingMode: readShadingMode(),
    backdrop: readBackdrop(),
    turntable: false,
    showFloor: true,
    yawOffset: 0,
    cameraPreset: null,
    toggleValues: {},
    savedValues: {},
    initialValues: {},
    toggleSave: null,
    toggleSync: null,

    clear: () => {
      // A build already decoding must not land on the cleared store.
      request++;
      loadRequest++;

      set({
        modFolder: null,
        preview: null,
        isLoading: false,
        error: null,
        hiddenParts: [],
        toggleValues: {},
        savedValues: {},
        initialValues: {},
        toggleSave: null,
        toggleSync: null,
      });
    },

    load: async (folderName) => {
      // A different mod starts from its own stored toggle values and the whole
      // model: a part selection belongs to the look the panel was giving, not to
      // the mod.
      const ticket = ++loadRequest;
      set({
        hiddenParts: [],
        initialValues: {},
        toggleSave: null,
        toggleSync: null,
        yawOffset: 0,
        turntable: false,
      });

      let stored: Record<string, string> = {};
      let failure: string | null = null;
      try {
        stored = await api.preview.toggles(folderName);
      } catch (error) {
        // A store that cannot be read must not block the preview: the game's
        // own `d3dx_user.ini` still drives it, and the panel says why nothing
        // was restored.
        failure = toUserMessage(error);
      }

      // A newer load already took over while the store was read.
      if (ticket !== loadRequest) return;

      // The saved values are what the game already loads; nothing is staged
      // until the user changes a control, so the preview opens on the outfit
      // the game is actually wearing.
      set({ savedValues: stored });
      await build(folderName, {}, false);
      if (failure) set({ error: failure });
    },

    reload: async () => {
      const folder = get().modFolder;
      if (folder) await build(folder, get().toggleValues, true);
    },

    setToggle: async (name, value) => {
      const folder = get().modFolder;
      if (!folder) return;

      // The active value is not a change. Compare against the effective value
      // (an override, else the preview's in-game value) so a stale control
      // cannot dirty the store or trigger a rebuild for a non-change.
      const toggle = get().preview?.toggles.find((entry) => entry.name === name);
      const current = get().toggleValues[name] ?? toggle?.value;
      if (current === value) return;

      // Preview only. The game's `d3dx_user.ini` is written when the user
      // saves, so trying a variant out never changes what the game loads.
      const staged = { ...get().toggleValues, [name]: value };
      const companion = legPairCompanion(name, value, get().preview?.toggles ?? [], staged);
      await build(folder, companion ? { ...staged, ...companion } : staged, true);
    },

    saveToggles: async () => {
      const folder = get().modFolder;
      if (!folder) return;

      const staged = get().toggleValues;
      try {
        const saved = await api.preview.save(folder, staged);
        if (get().modFolder === folder) {
          // What the game now loads is what was staged: merge into the saved
          // set so a partial save keeps earlier values, and leave out toggles
          // the backend refused (`missing` / `ambiguous`) so they still read
          // as unsaved. A fresh save replaces the previous watcher status; the
          // backend emits the next one when the game rewrites the file.
          const refused = new Set([...saved.missing, ...saved.ambiguous]);
          const accepted = Object.fromEntries(
            Object.entries(staged).filter(([name]) => !refused.has(name)),
          );
          set({
            toggleSave: saved,
            toggleSync: null,
            savedValues: { ...get().savedValues, ...accepted },
          });
        }
      } catch (error) {
        if (get().modFolder === folder) {
          set({
            toggleSave: null,
            toggleSync: null,
            error: toUserMessage(error),
          });
        }
      }
    },

    setToggleSync: (status) => {
      // Another mod's watcher reports the same shared file; only update the
      // panel when the file is the one this panel last saved to.
      if (get().toggleSave?.file === status.file) set({ toggleSync: status });
    },

    resetStaged: async () => {
      const folder = get().modFolder;
      if (!folder) return;
      if (Object.keys(get().toggleValues).length === 0) return;

      await build(folder, {}, true);
    },

    discardToggles: async () => {
      const folder = get().modFolder;
      if (!folder) return;

      // Back to the values the game already loads: the staged ones are dropped
      // and nothing is written, so a preview the user was only trying out
      // leaves no trace. `savedValues` is the app's record of what was saved
      // for this mod, so this restores the last state rather than clearing it.
      await build(folder, get().savedValues, true);
    },

    togglePart: (name) =>
      set((state) => ({
        hiddenParts: state.hiddenParts.includes(name)
          ? state.hiddenParts.filter((entry) => entry !== name)
          : [...state.hiddenParts, name],
      })),

    setAllPartsVisible: (visible) =>
      set((state) => ({
        hiddenParts: visible
          ? []
          : (state.preview?.parts.map((part) => part.name) ?? []),
      })),

    // The panel clears the selection as it closes: reopening a mod shows the
    // whole model again instead of the state the last visit left behind. (The
    // preview's mesh is still cached, so reopening stays instant.)
    resetParts: () => set({ hiddenParts: [] }),

    setWireframe: (wireframe) => set({ wireframe }),

    setOutline: (outline) => set({ outline }),

    setPbrMaps: (pbrMaps) => {
      try {
        localStorage.setItem(PBR_MAPS_KEY, pbrMaps ? "1" : "0");
      } catch {
        // ignore storage errors
      }
      set({ pbrMaps });
    },

    setShadingMode: (shadingMode) => {
      try {
        localStorage.setItem(SHADING_KEY, shadingMode);
      } catch {
        // ignore storage errors
      }
      set({ shadingMode });
    },

    setBackdrop: (backdrop) => {
      try {
        localStorage.setItem(BACKDROP_KEY, backdrop);
      } catch {
        // ignore storage errors
      }
      set({ backdrop });
    },

    setTurntable: (turntable) => set({ turntable }),

    setShowFloor: (showFloor) => set({ showFloor }),

    rotateYaw90: () =>
      set((state) => ({ yawOffset: (state.yawOffset + Math.PI / 2) % (Math.PI * 2) })),

    triggerCameraPreset: (preset) =>
      set((state) => ({
        cameraPreset: { preset, seq: (state.cameraPreset?.seq ?? 0) + 1 },
      })),
  };
});