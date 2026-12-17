/**
 * Types mirroring the Rust models in `src-tauri/src/settings/model.rs`.
 * Keep both sides in sync when fields change.
 */

export interface Settings {
  schemaVersion: number;
  /** Importer the app manages right now: GIMI, SRMI, WWMI, ZZMI, EFMI or HIMI. */
  game: string;
  /** Mods folder of the active game. */
  modsDir: string | null;
  /** Mods folder per importer, so switching games never loses a link. */
  modsDirs: Record<string, string>;
  /** Check/install signed fixer-database updates on launch. Menu actions still work when off. */
  fixerAutoUpdate: boolean;
  /** Automatically disable conflicting enabled mods sharing active hashes when enabling a mod. */
  autoDisableConflicts: boolean;
}

/** One game in the profile switcher. */
export interface GameSummary {
  id: string;
  game: string;
  short: string;
  importer: string;
  gameBananaId: number;
  active: boolean;
  /** True when the Mod Fixer has data for this game (Zenless Zone Zero only). */
  fixer: boolean;
  modsDir: string | null;
  modsDirState: ModsDirState;
}

/** One game's icon for the switcher at the top of the sidebar. */
export interface GameIcon {
  id: string;
  game: string;
  /** Absolute URL, or `null` when GameBanana has no icon for that game. */
  iconUrl: string | null;
}

export interface ModsDirState {
  exists: boolean;
  isDir: boolean;
  valid: boolean;
  modCount: number;
  disabledCount: number;
  message: string | null;
}

export interface AppPaths {
  configDir: string;
  settingsFile: string;
  logDir: string;
  appVersion: string;
}

export interface SettingsView {
  settings: Settings;
  paths: AppPaths;
  modsDirState: ModsDirState;
  /** Every game the app can manage, with its linked folder. */
  games: GameSummary[];
}

export interface DetectedModsDir {
  path: string;
  label: string;
  source: string;
  /** Importer the folder belongs to, or empty when unrecognised. */
  game: string;
  modCount: number;
  disabledCount: number;
}
