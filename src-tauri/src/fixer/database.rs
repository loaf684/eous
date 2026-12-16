//! The hash database: Vonksdesu/petrascyll's ZZZ-Mod-Fixer character data,
//! translated from 100 per-character Python modules into one versioned JSON
//! asset by `assets/zzz-mod-fixer/translate_database.py`.
//!
//! Two databases exist at run time:
//!
//! - the bundled asset, compiled in with `include_str!`, so fixing works offline
//!   even before the first successful update;
//! - the installed database in the app config folder, written only after a
//!   minisign-verified, schema-validated download was staged and activated.
//!
//! [`Database::load_active`] prefers the installed file and falls back to the
//! bundled asset when it is absent or fails validation, so a corrupt or
//! tampered file can never take the fixer down.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use serde::Serialize;

use crate::fixer::schema::{self, DatabaseFile, SourceInfo};

/// Bundled database. ~3.5 MiB of JSON, compiled into the binary so fixing works
/// offline - the reason this feature exists at all.
const ASSET: &str = include_str!("../../assets/zzz-mod-fixer/database.json");

/// Installed database inside the app config folder.
pub const ACTIVE_FILE: &str = "fixer-db.json";
/// Previous installed database, kept after a successful activation.
pub const BACKUP_FILE: &str = "fixer-db.backup.json";
/// Staging file; never read as the active database.
pub const STAGED_FILE: &str = "fixer-db.json.new";

pub use crate::fixer::schema::{is_buffer_command, Entry, RawCommand};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Bundled,
    Installed,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Bundled => "bundled",
            Origin::Installed => "installed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Database {
    file: Arc<DatabaseFile>,
    origin: Origin,
}

/// An installed feed is preferred only when it is at least as new as the
/// bundled asset, so a newer app build's data is never masked by an old feed.
fn version_at_least_bundled(version: u64) -> bool {
    version >= Database::bundled().version()
}

impl Database {
    /// Parse and fully validate a database document. Exposed so tests and the
    /// updater share exactly the same rules as the asset.
    pub fn from_json(text: &str) -> Result<Database, String> {
        Self::from_bytes(text.as_bytes())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Database, String> {
        Ok(Database {
            file: Arc::new(schema::validate_document(bytes)?),
            origin: Origin::Bundled,
        })
    }

    /// The bundled database, parsed once on first use.
    pub fn bundled() -> &'static Database {
        static BUNDLED: LazyLock<Database> = LazyLock::new(|| {
            let database = Database::from_json(ASSET).unwrap_or_else(|error| {
                // A malformed bundled asset is a build-time mistake; the test
                // suite catches it before it can ship.
                panic!("bundled hash database is not valid: {error}")
            });

            let source = database.source();
            log::info!(
                "Fixer hash database: {} hashes, {} characters, v{} ({}@{} {}), game {}, {}",
                database.hash_count(),
                database.character_count(),
                database.version(),
                source.repo,
                &source.git_ref[..8.min(source.git_ref.len())],
                source.ref_date,
                source.game_version,
                source.license
            );

            database
        });

        &BUNDLED
    }

    /// Load the installed database, falling back to the bundled asset.
    ///
    /// Caches the validated installed database in memory keyed by `(path, len,
    /// modified)` so scanning/toggling/renaming doesn't re-parse the ~3.8 MiB
    /// JSON on every call, while any edit or replacement on disk re-validates
    /// immediately.
    pub fn load_active(config_dir: &Path) -> Database {
        static INSTALLED_CACHE: LazyLock<
            Mutex<Option<(PathBuf, u64, Option<SystemTime>, Database)>>,
        > = LazyLock::new(|| Mutex::new(None));

        let path = path_in(config_dir);
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::bundled_only();
            }
            Err(error) => {
                log::warn!(
                    "Could not read the installed fixer database {}: {error}; using the bundled one",
                    path.display()
                );
                return Self::bundled_only();
            }
        };
        let len = meta.len();
        let modified = meta.modified().ok();

        if let Some((cached_path, cached_len, cached_mod, db)) = INSTALLED_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
        {
            if *cached_path == path && *cached_len == len && *cached_mod == modified {
                return db.clone();
            }
        }

        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::bundled_only();
            }
            Err(error) => {
                log::warn!(
                    "Could not read the installed fixer database {}: {error}; using the bundled one",
                    path.display()
                );
                return Self::bundled_only();
            }
        };

        let resolved = match schema::validate_document(&bytes) {
            Ok(file) if !version_at_least_bundled(file.database_version) => {
                let bundled = Database::bundled().version();
                log::info!(
                    "Installed fixer database v{} is older than the bundled v{bundled}; using the bundled one",
                    file.database_version
                );
                Self::bundled_only()
            }
            Ok(file) => Database {
                file: Arc::new(file),
                origin: Origin::Installed,
            },
            Err(error) => {
                log::warn!(
                    "Installed fixer database {} was rejected ({error}); using the bundled one",
                    path.display()
                );
                Self::bundled_only()
            }
        };

        *INSTALLED_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((path, len, modified, resolved.clone()));

        resolved
    }

    fn bundled_only() -> Database {
        Database {
            file: Database::bundled().file.clone(),
            origin: Origin::Bundled,
        }
    }

    pub fn get(&self, hash: &str) -> Option<&Entry> {
        self.file.hash_commands.get(&hash.to_ascii_lowercase())
    }

    pub fn source(&self) -> &SourceInfo {
        &self.file.source
    }

    pub fn hash_count(&self) -> u32 {
        self.file.hash_count
    }

    pub fn character_count(&self) -> u32 {
        self.file.characters
    }

    pub fn version(&self) -> u64 {
        self.file.database_version
    }

    pub fn schema_version(&self) -> u32 {
        self.file.schema_version
    }

    pub fn origin(&self) -> Origin {
        self.origin
    }

    pub fn is_installed(&self) -> bool {
        self.origin == Origin::Installed
    }
}

/// `<config dir>/fixer-db.json`.
pub fn path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(ACTIVE_FILE)
}

/// `<config dir>/fixer-db.backup.json`.
pub fn backup_path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(BACKUP_FILE)
}

/// `<config dir>/fixer-db.json.new`.
pub fn staged_path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(STAGED_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixer::engine;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zzmm-fixer-db-{}-{label}",
            std::process::id()
        ));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn installed_text(version: u64, hash: &str) -> String {
        let mut document: serde_json::Value =
            serde_json::from_str(ASSET).expect("bundled asset");
        document["databaseVersion"] = serde_json::json!(version);
        document["hashCommands"] = serde_json::json!({
            hash: {
                "character": "Test",
                "label": "Test entry",
                "commands": [
                    { "cmd": "update_hash", "args": { "new_hash": "deadbeef" } }
                ]
            }
        });
        document["hashCount"] = serde_json::json!(1);
        document["characters"] = serde_json::json!(1);
        document["commands"] = serde_json::json!({ "used": ["update_hash"], "bufferPass": [] });
        serde_json::to_string(&document).expect("json")
    }

    #[test]
    fn bundled_database_parses_and_matches_its_own_metadata() {
        let database = Database::bundled();

        assert_eq!(database.hash_count() as usize, {
            let file: DatabaseFile = serde_json::from_str(ASSET).expect("asset");
            file.hash_commands.len()
        });
        assert!(database.character_count() >= 85, "every character module ships");
        assert!(database.get("3c8697e8").is_some());
        assert!(database.get("zzz").is_none(), "unknown hashes are absent");
        assert!(database.source().license.contains("MIT"));
        assert_eq!(database.version(), 1);
        assert_eq!(database.origin(), Origin::Bundled);
    }

    #[test]
    fn an_installed_database_older_than_the_bundled_one_is_not_preferred() {
        let bundled = Database::bundled().version();
        assert!(version_at_least_bundled(bundled), "equal versions keep the feed");
        assert!(version_at_least_bundled(bundled + 1), "newer feeds win");
        assert!(
            !version_at_least_bundled(bundled - 1),
            "an older installed feed must not mask the bundled asset"
        );
    }

    #[test]
    fn every_declared_command_is_known() {
        // Read the shipped asset's own manifests, not the parsed structs: this
        // is a check on the data a regeneration would produce.
        let asset: serde_json::Value = serde_json::from_str(ASSET).expect("asset");
        let declared = asset["commands"]["used"]
            .as_array()
            .expect("commands.used")
            .iter()
            .chain(asset["commands"]["bufferPass"].as_array().expect("bufferPass"))
            .filter_map(serde_json::Value::as_str);

        let unportable: Vec<&str> = declared
            .filter(|command| !engine::knows(command))
            .collect();

        assert!(
            unportable.is_empty(),
            "the asset declares commands the engine neither implements nor reports: {unportable:?}"
        );
    }

    #[test]
    fn a_malformed_asset_is_rejected() {
        assert!(Database::from_json("{ not json").is_err());
    }

    #[test]
    fn an_installed_database_wins_and_an_invalid_one_falls_back() {
        let dir = temp_dir("active");
        let path = path_in(&dir);

        fs::write(&path, installed_text(7, "0123abcd")).expect("seed");
        let active = Database::load_active(&dir);
        assert_eq!(active.origin(), Origin::Installed);
        assert_eq!(active.version(), 7);
        assert!(active.get("0123abcd").is_some());

        fs::write(&path, "{ not a database").expect("corrupt");
        let fallback = Database::load_active(&dir);
        assert_eq!(fallback.origin(), Origin::Bundled);
        assert_eq!(fallback.version(), 1);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_installed_database_is_the_bundled_one() {
        let dir = temp_dir("missing");
        let active = Database::load_active(&dir);
        assert_eq!(active.origin(), Origin::Bundled);
        assert_eq!(active.version(), Database::bundled().version());
        fs::remove_dir_all(&dir).ok();
    }
}