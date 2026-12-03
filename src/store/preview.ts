import { create } from "zustand";

import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { readHiddenParts, writeHiddenParts } from "@/lib/partVisibility";
import type {
  MeshPreview,
  PreviewToggleSave,
  PreviewToggleSync,
} from "@/types/preview";

interface PreviewStore {
  modFolder: string | null;
  preview: MeshPreview | null;
  isLoading: boolean;
  error: string | null;

  hiddenParts: string[];
  wireframe: boolean;
  /**
   * Inverted-hull outline. On by default so the preview reads like the game's
   * inked characters; the preview header carries the switch.
   */
  outline: boolean;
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
  reload: () => Promise<void>;
  setToggle: (name: string, value: string) => Promise<void>;
  saveToggles: () => Promise<void>;
  /** Drop the staged values and go back to the ones the game already loads. */
  discardToggles: () => Promise<void>;
  setToggleSync: (status: PreviewToggleSync) => void;
  /** Forget the saved values, so the mod's own defaults apply again. */
  resetToggles: () => Promise<void>;
  togglePart: (name: string) => void;
  setAllPartsVisible: (visible: boolean) => void;
  setWireframe: (wireframe: boolean) => void;
  setOutline: (outline: boolean) => void;
}

export const usePreviewStore = create<PreviewStore>((set, get) => {
  // A newer build supersedes any older one still decoding; only the latest
  // response may land, so quick toggle clicks never show a stale variant.
  let request = 0;
  // A newer load supersedes an older one still reading the stored values, so
  // switching mods quickly cannot start a build for the mod that was left.
  let loadRequest = 0;

  const build = async (
    folderName: string,
    toggleValues: Record<string, string>,
    keepPreview: boolean,
  ) => {
    const ticket = ++request;
    // Restore the last accepted choice if a rebuild fails, so the controls and
    // the kept mesh stay in agreement.
    const previousToggles = keepPreview ? get().toggleValues : {};
    set({
      modFolder: folderName,
      isLoading: true,
      error: null,
      toggleValues,
      ...(keepPreview ? {} : { preview: null }),
    });

    try {
      const preview = await api.preview.load(folderName, toggleValues);
      if (ticket !== request || get().modFolder !== folderName) return;
      // A toggle change can add or drop parts: prune hidden names that the new
      // mesh no longer contains so a stale entry never hides a future part.
      const visible = new Set(preview.parts.map((part) => part.name));
      // Only toggles the mesh actually offers are tracked: a stored value for a
      // variable the mod no longer exposes must not mark the strip dirty.
      const offered = new Set(preview.toggles.map((toggle) => toggle.name));
      const keptToggles = Object.fromEntries(
        Object.entries(toggleValues).filter(([name]) => offered.has(name)),
      );
      // A toggle change can add or drop parts: prune hidden names that the new
      // mesh no longer contains so a stale entry never hides a future part, and
      // keep what is remembered equal to what is shown.
      const hiddenParts = get().hiddenParts.filter((name) => visible.has(name));
      writeHiddenParts(folderName, hiddenParts);
      set({
        preview,
        isLoading: false,
        hiddenParts,
        toggleValues: keptToggles,
      });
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
    toggleValues: {},
    savedValues: {},
    toggleSave: null,
    toggleSync: null,

    load: async (folderName) => {
      // A different mod starts from its own stored toggle values and its own
      // remembered per-part visibility: hiding a part is a viewing choice, so
      // closing the panel and opening it again must show the same model.
      const ticket = ++loadRequest;
      set({
        hiddenParts: readHiddenParts(folderName),
        toggleSave: null,
        toggleSync: null,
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
      await build(folder, { ...get().toggleValues, [name]: value }, true);
    },

    saveToggles: async () => {
      const folder = get().modFolder;
      if (!folder) return;

      const staged = get().toggleValues;
      try {
        const saved = await api.preview.save(folder, staged);
        if (get().modFolder === folder) {
          // What the game now loads is what was staged; a fresh save replaces
          // the previous watcher status, and the backend emits the next one when
          // the game rewrites the file.
          set({ toggleSave: saved, toggleSync: null, savedValues: staged });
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

    discardToggles: async () => {
      const folder = get().modFolder;
      if (!folder) return;

      // Back to the values the game already loads: the staged ones are dropped
      // and nothing is written, so a preview the user was only trying out
      // leaves no trace. `savedValues` is the app's record of what was saved
      // for this mod, so this restores the last state rather than clearing it.
      await build(folder, get().savedValues, true);
    },

    resetToggles: async () => {
      const folder = get().modFolder;
      if (!folder) return;

      let failure: string | null = null;
      try {
        await api.preview.reset(folder);
      } catch (error) {
        failure = toUserMessage(error);
      }

      // Forget the mod's saved values everywhere, so its own `[Constants]`
      // default is what both the preview and the game apply again.
      await build(folder, {}, true);
      set({ toggleSave: null, toggleSync: null, savedValues: {} });
      if (failure) set({ error: failure });
    },

    togglePart: (name) =>
      set((state) => {
        const hiddenParts = state.hiddenParts.includes(name)
          ? state.hiddenParts.filter((entry) => entry !== name)
          : [...state.hiddenParts, name];
        // Remembered so closing the panel (or restarting the app) does not
        // undo it.
        if (state.modFolder) writeHiddenParts(state.modFolder, hiddenParts);
        return { hiddenParts };
      }),

    setAllPartsVisible: (visible) =>
      set((state) => {
        const hiddenParts = visible
          ? []
          : (state.preview?.parts.map((part) => part.name) ?? []);
        if (state.modFolder) writeHiddenParts(state.modFolder, hiddenParts);
        return { hiddenParts };
      }),

    setWireframe: (wireframe) => set({ wireframe }),

    setOutline: (outline) => set({ outline }),
  };
});