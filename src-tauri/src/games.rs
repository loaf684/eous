//! Game profiles: one per XXMI model importer.
//!
//! Every game-specific constant lives here instead of being spread over the
//! settings, browse and installer code, so adding a game is a table entry. The
//! values are the ones the XXMI Launcher itself uses (`core/packages/
//! model_importers/*_package.py`): the importer id is both the loader package
//! name and the folder the launcher deploys it to, and the GameBanana id is the
//! game row the browse/search API is keyed to.

use std::path::PathBuf;

use serde::Serialize;

/// One XXMI model importer and the game it manages.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GameProfile {
    /// Importer name: the XXMI Launcher package folder, e.g. `GIMI`.
    pub id: &'static str,
    /// Player-facing game name.
    pub game: &'static str,
    /// Short tag used in place of the full name where space is tight.
    pub short: &'static str,
    /// What the importer is called, e.g. `Genshin Impact Model Importer`.
    pub importer: &'static str,
    /// Game executables. Used to find an install and to detect a running game.
    pub exe_names: &'static [&'static str],
    /// Per-game folder that holds the game data next to the executable.
    pub folder_names: &'static [&'static str],
    /// GameBanana game row: browse, search and category sync are keyed to it.
    pub game_banana_id: u64,
    /// The category chain from this game's mod roots down to the row that holds
    /// its characters, as GameBanana names it (`Skins` → `Characters`).
    /// [`crate::mods::character_map`] walks it against the live tree instead of
    /// guessing, because every game files characters somewhere else: Genshin,
    /// Star Rail and HI3 nest them under `Skins/Characters`, Wuthering Waves
    /// keeps them flat under `Skins`, and Endfield calls them `Operators`.
    /// Zenless is pinned by id ([`crate::mods::character_map::SKINS_CATEGORY_ID`]),
    /// so its entry is the one the manual test resolves rather than a lookup
    /// every refresh pays for.
    pub character_path: &'static [&'static str],
    /// True when the Mod Fixer has data for this game.
    ///
    /// The fixer's database is a game's own patch data: the hashes mods match on
    /// and the sections a patch changed. A community project publishes that for
    /// Zenless Zone Zero only, so every other profile answers "no fixer" instead
    /// of offering a scan that could only ever come back empty. Adding a game is
    /// a database feed away, not a code change.
    pub fixer: bool,
}

/// Every importer the XXMI Launcher can deploy. `ZZMI` is first because it is
/// the one this manager grew out of; the order is also the UI order.
pub const PROFILES: &[GameProfile] = &[
    GameProfile {
        id: "ZZMI",
        game: "Zenless Zone Zero",
        short: "ZZZ",
        importer: "Zenless Zone Zero Model Importer",
        exe_names: &["ZenlessZoneZero.exe", "ZenlessZoneZeroBeta.exe"],
        folder_names: &["ZenlessZoneZero Game"],
        game_banana_id: 19567,
        character_path: &["Character Skins"],
        fixer: true,
    },
    GameProfile {
        id: "GIMI",
        game: "Genshin Impact",
        short: "Genshin",
        importer: "Genshin Impact Model Importer",
        exe_names: &["GenshinImpact.exe", "YuanShen.exe"],
        folder_names: &["Genshin Impact Game"],
        game_banana_id: 8552,
        character_path: &["Skins", "Characters"],
        fixer: false,
    },
    GameProfile {
        id: "SRMI",
        game: "Honkai: Star Rail",
        short: "Star Rail",
        importer: "Star Rail Model Importer",
        exe_names: &["StarRail.exe"],
        folder_names: &["Star Rail Games"],
        game_banana_id: 18366,
        character_path: &["Skins", "Characters"],
        fixer: false,
    },
    GameProfile {
        id: "WWMI",
        game: "Wuthering Waves",
        short: "WuWa",
        importer: "Wuthering Waves Model Importer",
        exe_names: &["Wuthering Waves.exe"],
        folder_names: &["Wuthering Waves Game"],
        game_banana_id: 20357,
        character_path: &["Skins"],
        fixer: false,
    },
    GameProfile {
        id: "EFMI",
        game: "Arknights: Endfield",
        short: "Endfield",
        importer: "Endfield Model Importer",
        exe_names: &["Endfield.exe"],
        folder_names: &["EndField Game"],
        game_banana_id: 21842,
        character_path: &["Skins", "Operators"],
        fixer: false,
    },
    GameProfile {
        id: "HIMI",
        game: "Honkai Impact 3rd",
        short: "HI3",
        importer: "Honkai Impact Model Importer",
        exe_names: &["BH3.exe"],
        folder_names: &["Games"],
        game_banana_id: 10349,
        character_path: &["Skins", "Characters"],
        fixer: false,
    },
];

/// The importer a fresh install manages.
pub const DEFAULT_GAME: &str = "ZZMI";

pub fn all() -> &'static [GameProfile] {
    PROFILES
}

pub fn by_id(id: &str) -> Option<&'static GameProfile> {
    PROFILES.iter().find(|profile| profile.id.eq_ignore_ascii_case(id))
}

/// The profile for `id`, falling back to the default game for an id written by
/// an older build or hand-edited into settings.json.
pub fn resolve(id: &str) -> &'static GameProfile {
    by_id(id).unwrap_or_else(|| {
        by_id(DEFAULT_GAME).expect("the default game is one of the profiles")
    })
}

/// Where XXMI Launcher keeps one importer's instance: the loader, its Core libs
/// and the user's Mods folder.
pub fn importer_dir(xxmi_root: &std::path::Path, id: &str) -> PathBuf {
    xxmi_root.join(id)
}

/// The Mods folder of one importer under an XXMI Launcher root.
pub fn mods_dir_under(xxmi_root: &std::path::Path, id: &str) -> PathBuf {
    importer_dir(xxmi_root, id).join("Mods")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_is_distinct_and_complete() {
        let mut ids: Vec<&str> = all().iter().map(|profile| profile.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "importer ids must be unique");

        let mut games: Vec<&str> = all().iter().map(|profile| profile.game).collect();
        games.sort_unstable();
        games.dedup();
        assert_eq!(games.len(), count, "one profile per game");

        for profile in all() {
            assert!(!profile.exe_names.is_empty(), "{} has no executable", profile.id);
            assert!(!profile.folder_names.is_empty(), "{} has no game folder", profile.id);
            assert!(profile.game_banana_id > 0, "{} has no GameBanana row", profile.id);
            assert_eq!(profile.id.to_ascii_uppercase(), profile.id, "ids are upper case");
            assert!(
                !profile.character_path.is_empty(),
                "{} has no path to its character categories",
                profile.id
            );
        }
    }

    #[test]
    fn the_default_game_is_the_zenless_manager() {
        let profile = resolve(DEFAULT_GAME);
        assert_eq!(profile.game, "Zenless Zone Zero");
        assert_eq!(profile.game_banana_id, 19567);
    }

    #[test]
    fn the_fixer_covers_exactly_the_games_that_publish_hash_data() {
        let covered: Vec<&str> = all()
            .iter()
            .filter(|profile| profile.fixer)
            .map(|profile| profile.id)
            .collect();

        assert_eq!(covered, ["ZZMI"]);
    }

    #[test]
    fn an_unknown_id_falls_back_instead_of_panicking() {
        assert_eq!(resolve("").id, DEFAULT_GAME);
        assert_eq!(resolve("Gibberish").id, DEFAULT_GAME);
        assert_eq!(by_id("gimi").map(|profile| profile.game), Some("Genshin Impact"));
    }

    #[test]
    fn mods_folders_follow_the_launcher_layout() {
        let root = std::path::Path::new("C:\\XXMI Launcher");
        assert_eq!(
            mods_dir_under(root, "SRMI"),
            std::path::PathBuf::from("C:\\XXMI Launcher\\SRMI\\Mods")
        );
    }
}
