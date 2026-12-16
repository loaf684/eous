import { create } from "zustand";

import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { resetGameScopedState } from "@/lib/gameScope";
import { useBrowseStore } from "@/store/browse";
import { useModsStore } from "@/store/mods";
import { toast } from "@/store/toasts";
import type { Settings, SettingsView } from "@/types/settings";

interface SettingsStore {
  view: SettingsView | null;
  isLoading: boolean;
  isSaving: boolean;
  switchingGame: boolean;
  loadError: string | null;
  load: () => Promise<void>;
  save: (next: Settings) => Promise<boolean>;
  setActiveGame: (game: string) => Promise<boolean>;
}

export const useSettingsStore = create<SettingsStore>((set, get) => ({
  view: null,
  isLoading: false,
  isSaving: false,
  switchingGame: false,
  loadError: null,

  load: async () => {
    set({ isLoading: true, loadError: null });
    try {
      const view = await api.settings.get();
      set({ view, isLoading: false });
    } catch (error) {
      set({ isLoading: false, loadError: toUserMessage(error) });
    }
  },

  save: async (next) => {
    set({ isSaving: true });
    try {
      const view = await api.settings.save(next);
      set({ view, isSaving: false });
      return true;
    } catch (error) {
      set({ isSaving: false });
      toast.error("Could not save settings", toUserMessage(error));
      return false;
    }
  },

  /**
   * Switch the managed game. The backend points every game-scoped feature at
   * the new profile, so the freshly scanned Mods list is the new game's.
   */
  setActiveGame: async (game) => {
    if (game === get().view?.settings.game || get().switchingGame) return false;
    set({ switchingGame: true });
    try {
      const view = await api.settings.setActiveGame(game);
      set({ view, switchingGame: false });
      const switched = view.games.find((entry) => entry.active);
      toast.success(
        `Now managing ${switched?.game ?? game}`,
        switched?.modsDir
          ? switched.modsDir
          : "Link that game's Mods folder to start listing mods.",
      );
      // The previous game's library must not linger anywhere: its mods, browse
      // rows, loadouts, fixer state, hotkey conflicts and open preview all
      // belong to the game that was just left.
      resetGameScopedState();
      void useBrowseStore.getState().loadCharacterMap();
      await useModsStore.getState().scan();
      return true;
    } catch (error) {
      set({ switchingGame: false });
      toast.error("Could not switch game", toUserMessage(error));
      return false;
    }
  },
}));