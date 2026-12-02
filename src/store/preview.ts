import { create } from "zustand";

import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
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
   * Explicit `$variable` choices for the loaded mod, keyed by lower-cased
   * variable name. Restored from the app's per-mod store on load, so switching
   * to another mod, disabling the folder or restarting never drops back to the
   * INI default. Sent with every build so a rebuild keeps the variant.
   */
  toggleValues: Record<string, string>;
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
  setToggleSync: (status: PreviewToggleSync) => void;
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
      set((state) => ({
        preview,
        isLoading: false,
        hiddenParts: state.hiddenParts.filter((name) => visible.has(name)),
        toggleValues: keptToggles,
      }));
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
    toggleSave: null,
    toggleSync: null,

    load: async (folderName) => {
      // A different mod starts from its own stored toggle values and a clean
      // per-part visibility selection.
      const ticket = ++loadRequest;
      set({ hiddenParts: [], toggleSave: null, toggleSync: null });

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

      await build(folderName, stored, false);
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
      // cannot dirty the store or trigger a rebuild/save for a non-change.
      const toggle = get().preview?.toggles.find((entry) => entry.name === name);
      const current = get().toggleValues[name] ?? toggle?.value;
      if (current === value) return;

      const next = { ...get().toggleValues, [name]: value };
      await build(folder, next, true);

      // Persist to the game's `d3dx_user.ini` and to the app's own record in one
      // step, so the preview and the game load the same value after a switch, a
      // disable, a restart, or the game rewriting its file. The preview keeps
      // the choice even when the write fails; the panel then says why.
      try {
        const saved = await api.preview.save(folder, next);
        // A fresh save replaces the previous watcher status; the backend emits
        // the next one when the game rewrites the file.
        if (get().modFolder === folder) {
          set({ toggleSave: saved, toggleSync: null });
        }
      } catch (error) {
        if (get().modFolder === folder) {
          set({ toggleSave: null, toggleSync: null, error: toUserMessage(error) });
        }
      }
    },

    setToggleSync: (status) => {
      // Another mod's watcher reports the same shared file; only update the
      // panel when the file is the one this panel last saved to.
      if (get().toggleSave?.file === status.file) set({ toggleSync: status });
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

      // Rebuild with nothing stored so the mod's own `[Constants]` default is
      // what both the preview and the game apply.
      await build(folder, {}, true);
      set({ toggleSave: null, toggleSync: null });
      if (failure) set({ error: failure });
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

    setWireframe: (wireframe) => set({ wireframe }),

    setOutline: (outline) => set({ outline }),
  };
});