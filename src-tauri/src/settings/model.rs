use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::games;

/// Bump when the on-disk shape changes in a breaking way.
pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,

    /// Importer the app currently manages (`GIMI`, `SRMI`, `WWMI`, `ZZMI`,
    /// `EFMI`, `HIMI`). Switching it switches `mods_dir` to that game's folder.
    #[serde(default = "default_game")]
    pub game: String,

    /// Absolute path to the active game's `Mods` folder. Kept as the single
    /// field every feature reads, so a game switch is one assignment.
    #[serde(default)]
    pub mods_dir: Option<String>,

    /// Mods folder per importer, so switching games back and forth never loses
    /// a link. Keyed by importer id.
    #[serde(default)]
    pub mods_dirs: BTreeMap<String, String>,

    /// Check for and install signed fixer-database updates on launch. Off only
    /// suppresses the automatic check; the manual Check now / Update buttons
    /// still work.
    #[serde(default = "default_true")]
    pub fixer_auto_update: bool,

    /// When enabling a mod, automatically disable any other currently enabled
    /// mod that overrides one of the same active texture/mesh hashes.
    #[serde(default)]
    pub auto_disable_conflicts: bool,
}

fn default_game() -> String {
    games::DEFAULT_GAME.to_string()
}

fn default_true() -> bool {
    true
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            game: default_game(),
            mods_dir: None,
            mods_dirs: BTreeMap::new(),
            fixer_auto_update: true,
            auto_disable_conflicts: false,
        }
    }
}

impl Settings {
    /// Bring settings written by an older build up to the current shape. Runs on
    /// every load: the app must boot on a settings file that predates game
    /// profiles, and on one whose importer id an older build did not know.
    pub fn migrate(&mut self) {
        self.schema_version = SCHEMA_VERSION;

        if games::by_id(&self.game).is_none() {
            log::warn!("Settings name unknown importer {:?}; using the default", self.game);
            self.game = default_game();
        }

        // A pre-profile settings file has only the active Mods folder: it was a
        // Zenless install, so it belongs to the Zenless slot.
        if self.mods_dirs.is_empty() {
            if let Some(dir) = self.mods_dir.clone() {
                self.mods_dirs.insert(self.game.clone(), dir);
            }
        }

        // The active folder follows the active game when the slot knows one.
        if let Some(dir) = self.mods_dirs.get(&self.game) {
            self.mods_dir = Some(dir.clone());
        }

        // Never keep an entry for an importer that does not exist, and never
        // store the active folder twice under a stale key.
        self.mods_dirs.retain(|id, _| games::by_id(id).is_some());
    }

    /// Remember one importer's Mods folder, and use it now when it is the
    /// active game.
    pub fn remember_mods_dir(&mut self, id: &str, dir: &str) {
        self.mods_dirs.insert(id.to_string(), dir.to_string());
        if id.eq_ignore_ascii_case(&self.game) {
            self.mods_dir = Some(dir.to_string());
        }
    }

    /// The Mods folder linked for `id`, if any.
    pub fn mods_dir_for(&self, id: &str) -> Option<&str> {
        self.mods_dirs.get(id).map(String::as_str)
    }
}

/// One game in the profile switcher: its importer, its game, and whether a Mods
/// folder is linked for it yet.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSummary {
    pub id: String,
    pub game: String,
    pub short: String,
    pub importer: String,
    pub game_banana_id: u64,
    pub active: bool,
    /// True when the Mod Fixer has data for this game (`GameProfile::fixer`).
    pub fixer: bool,
    pub mods_dir: Option<String>,
    pub mods_dir_state: ModsDirState,
}

/// Result of a cheap structural check on a candidate Mods folder. This is not a
/// full mod scan (that arrives with the installed-mods feature); it only checks
/// existence and counts immediate entries.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModsDirState {
    pub exists: bool,
    pub is_dir: bool,
    pub valid: bool,
    pub mod_count: u32,
    pub disabled_count: u32,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathsView {
    pub config_dir: String,
    pub settings_file: String,
    pub log_dir: String,
    pub app_version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub settings: Settings,
    pub paths: PathsView,
    pub mods_dir_state: ModsDirState,
    /// Every game the app can manage, with its linked Mods folder.
    pub games: Vec<GameSummary>,
}

/// A candidate Mods folder found by the installer auto-detection scan.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedModsDir {
    pub path: String,
    pub label: String,
    /// One of `xxmi-launcher`, `xxmi`, `zzmi`, `mods-folder`.
    pub source: String,
    /// Importer this folder belongs to (`GIMI`…`HIMI`), or empty when the folder
    /// is not inside a recognisable XXMI layout.
    pub game: String,
    pub mod_count: u32,
    pub disabled_count: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_fixer_database_updates_default_on() {
        assert!(Settings::default().fixer_auto_update);
    }
}
