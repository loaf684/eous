import { call } from "@/lib/api/client";
import type {
  DetectedModsDir,
  GameIcon,
  ModsDirState,
  Settings,
  SettingsView,
} from "@/types/settings";

export const settingsApi = {
  get(): Promise<SettingsView> {
    return call<SettingsView>("get_settings");
  },

  save(settings: Settings): Promise<SettingsView> {
    return call<SettingsView>("save_settings", { settings });
  },

  /** Cheap existence/shape check used while the user edits the path. */
  validateModsDir(path: string): Promise<ModsDirState> {
    return call<ModsDirState>("validate_mods_dir", { path });
  },

  /** Native folder picker. Returns `null` when the user cancels. */
  chooseModsFolder(): Promise<string | null> {
    return call<string | null>("choose_mods_folder");
  },

  detectModsDirs(): Promise<DetectedModsDir[]> {
    return call<DetectedModsDir[]>("detect_mods_dirs");
  },

  /** Switch the managed game; the active Mods folder follows that game's link. */
  setActiveGame(game: string): Promise<SettingsView> {
    return call<SettingsView>("set_active_game", { game });
  },

  /**
   * Icons for the game switcher, one entry per game. The command only ever
   * resolves: a game whose icon GameBanana does not have comes back with
   * `iconUrl: null`.
   */
  gameIcons(): Promise<GameIcon[]> {
    return call<GameIcon[]>("get_game_icons");
  },
};
