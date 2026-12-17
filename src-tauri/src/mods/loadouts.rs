//! Saved mod loadouts and safety snapshots.
//!
//! A loadout records the enabled state of every mod that existed when it was
//! saved. Applying one only touches mods that are still present, so installing
//! a new mod after saving never silently disables it. Batch operations write a
//! timestamped snapshot of the current state before renaming any folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::mods::model::{ModScanResult, ModStateFailure};
use crate::mods::scanner::split_disabled;
use crate::util::iso_utc_now;

/// Game-agnostic loadout file written before 1.0.7. Only read to hand its
/// loadouts to the default game the first time that game is opened; every game
/// otherwise keeps its own `<config dir>/loadouts-<ID>.json`.
const LEGACY_FILE: &str = "loadouts.json";
const SCHEMA_VERSION: u32 = 1;
const MAX_NAME_LENGTH: usize = 80;
/// Prefix of the timestamped pre-batch state files under `config/backups`.
const STATE_BACKUP_PREFIX: &str = "mod-state-";
/// How many of those files to keep; every batch operation writes one.
const MAX_STATE_BACKUPS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutEntry {
    pub base_name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loadout {
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    pub entries: Vec<LoadoutEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutSummary {
    pub name: String,
    pub entry_count: u32,
    pub enabled_count: u32,
    pub created_at: String,
    pub updated_at: String,
}

/// Current on-disk state of one mod folder. The folder name carries the
/// `DISABLED_` prefix, which is what batch operations rename.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModStateSnapshot {
    pub folder_name: String,
    pub base_name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutApplyResult {
    pub scan: ModScanResult,
    pub changed: Vec<String>,
    /// Loadout entries whose mod folder no longer exists.
    pub missing: Vec<String>,
    pub failed: Vec<ModStateFailure>,
    pub backup_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoadoutFile {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    #[serde(default)]
    loadouts: Vec<Loadout>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StateBackup {
    created_at: String,
    mods_dir: String,
    states: Vec<ModStateSnapshot>,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for LoadoutFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            loadouts: Vec::new(),
        }
    }
}

/// `<config dir>/loadouts-<ID>.json`: one file per importer, so switching games
/// never shows one game's loadouts under another.
pub fn path_in(config_dir: &Path, game_id: &str) -> PathBuf {
    config_dir.join(format!("loadouts-{game_id}.json"))
}

/// Hand the pre-1.0.7 shared `loadouts.json` to the default game, once. Another
/// game never adopts it: with no file of its own it simply starts empty. The
/// legacy file is *moved*, so it cannot be adopted a second time.
fn adopt_legacy(config_dir: &Path, game_id: &str) {
    if !game_id.eq_ignore_ascii_case(crate::games::DEFAULT_GAME) {
        return;
    }

    let path = path_in(config_dir, game_id);
    if path.exists() {
        return;
    }

    let legacy = config_dir.join(LEGACY_FILE);
    if !legacy.exists() {
        return;
    }

    match fs::rename(&legacy, &path) {
        Ok(()) => log::info!(
            "Adopted the shared loadouts file {} for {game_id}",
            legacy.display()
        ),
        Err(error) => log::warn!(
            "Could not adopt the shared loadouts file {} for {game_id}: {error}",
            legacy.display()
        ),
    }
}

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

/// Validate a user-facing loadout name. Names are the unique key, so trimming
/// and a length cap keep the UI and file predictable.
pub fn validate_name(name: &str) -> AppResult<String> {
    let trimmed = name.trim();

    if trimmed.is_empty()
        || trimmed.len() > MAX_NAME_LENGTH
        || trimmed.chars().any(char::is_control)
    {
        return Err(AppError::InvalidLoadout(name.to_string()));
    }

    Ok(trimmed.to_string())
}

fn read(config_dir: &Path, game_id: &str) -> LoadoutFile {
    adopt_legacy(config_dir, game_id);

    let path = path_in(config_dir, game_id);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return LoadoutFile::default();
        }
        Err(error) => {
            log::warn!("Could not read {}: {error}", path.display());
            return LoadoutFile::default();
        }
    };

    match serde_json::from_str::<LoadoutFile>(&raw) {
        Ok(file) => file,
        Err(error) => {
            // Keep the broken file instead of overwriting it, exactly like the
            // settings store does.
            let backup = path.with_extension(format!("json.corrupt-{}", unix_millis()));
            log::error!(
                "Loadouts file is invalid JSON ({error}); backing up to {}",
                backup.display()
            );
            if let Err(rename_error) = fs::rename(&path, &backup) {
                log::error!("Could not back up corrupt loadouts: {rename_error}");
            }
            LoadoutFile::default()
        }
    }
}

fn write(config_dir: &Path, game_id: &str, file: &LoadoutFile) -> AppResult<()> {
    fs::create_dir_all(config_dir)?;

    let path = path_in(config_dir, game_id);
    let json = serde_json::to_string_pretty(file)?;
    crate::util::write_atomic(&path, json.as_bytes())?;
    Ok(())
}

/// Snapshot every direct mod folder in `mods_dir`.
pub fn snapshot(mods_dir: &Path) -> AppResult<Vec<ModStateSnapshot>> {
    let entries = fs::read_dir(mods_dir)?;
    let mut states = Vec::new();

    for entry in entries.flatten() {
        let folder_name = entry.file_name().to_string_lossy().to_string();
        if folder_name.starts_with('.') {
            continue;
        }

        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }

        let (is_disabled, base_name) = split_disabled(&folder_name);
        if base_name.trim().is_empty() {
            continue;
        }

        states.push(ModStateSnapshot {
            folder_name,
            base_name,
            enabled: !is_disabled,
        });
    }

    states.sort_by(|a, b| a.base_name.to_lowercase().cmp(&b.base_name.to_lowercase()));
    Ok(states)
}

pub fn list(config_dir: &Path, game_id: &str) -> Vec<LoadoutSummary> {
    let mut summaries: Vec<LoadoutSummary> = read(config_dir, game_id)
        .loadouts
        .into_iter()
        .map(|loadout| LoadoutSummary {
            name: loadout.name,
            entry_count: loadout.entries.len() as u32,
            enabled_count: loadout.entries.iter().filter(|entry| entry.enabled).count() as u32,
            created_at: loadout.created_at,
            updated_at: loadout.updated_at,
        })
        .collect();

    summaries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    summaries
}

pub fn get(config_dir: &Path, game_id: &str, name: &str) -> AppResult<Loadout> {
    let name = validate_name(name)?;

    read(config_dir, game_id)
        .loadouts
        .into_iter()
        .find(|loadout| loadout.name.eq_ignore_ascii_case(&name))
        .ok_or(AppError::LoadoutNotFound(name))
}

/// Snapshot the current mod states under `name`, replacing an existing loadout
/// with the same name. The original creation time is preserved.
pub fn save(
    config_dir: &Path,
    game_id: &str,
    mods_dir: &Path,
    name: &str,
) -> AppResult<LoadoutSummary> {
    let name = validate_name(name)?;
    let states = snapshot(mods_dir)?;
    let entries: Vec<LoadoutEntry> = states
        .into_iter()
        .map(|state| LoadoutEntry {
            base_name: state.base_name,
            enabled: state.enabled,
        })
        .collect();

    let mut file = read(config_dir, game_id);
    let now = iso_utc_now();

    if let Some(existing) = file
        .loadouts
        .iter_mut()
        .find(|loadout| loadout.name.eq_ignore_ascii_case(&name))
    {
        existing.name = name.clone();
        existing.updated_at = now;
        existing.entries = entries;
    } else {
        file.loadouts.push(Loadout {
            name: name.clone(),
            created_at: now.clone(),
            updated_at: now,
            entries,
        });
    }

    write(config_dir, game_id, &file)?;

    let loadout = file
        .loadouts
        .into_iter()
        .find(|loadout| loadout.name == name)
        .ok_or_else(|| AppError::LoadoutNotFound(name))?;

    Ok(LoadoutSummary {
        name: loadout.name,
        entry_count: loadout.entries.len() as u32,
        enabled_count: loadout.entries.iter().filter(|entry| entry.enabled).count() as u32,
        created_at: loadout.created_at,
        updated_at: loadout.updated_at,
    })
}

/// Save a loadout where only the listed folders (matched by base name,
/// case-insensitively) are enabled and every other current mod is disabled.
pub fn save_from_selection(
    config_dir: &Path,
    game_id: &str,
    mods_dir: &Path,
    name: &str,
    selected_folders: &[String],
) -> AppResult<LoadoutSummary> {
    let name = validate_name(name)?;
    let selected_bases: std::collections::HashSet<String> = selected_folders
        .iter()
        .map(|folder| split_disabled(folder).1.to_ascii_lowercase())
        .collect();

    let states = snapshot(mods_dir)?;
    let entries: Vec<LoadoutEntry> = states
        .into_iter()
        .map(|state| {
            let enabled = selected_bases.contains(&state.base_name.to_ascii_lowercase());
            LoadoutEntry {
                base_name: state.base_name,
                enabled,
            }
        })
        .collect();

    let mut file = read(config_dir, game_id);
    let now = iso_utc_now();

    if let Some(existing) = file
        .loadouts
        .iter_mut()
        .find(|loadout| loadout.name.eq_ignore_ascii_case(&name))
    {
        existing.name = name.clone();
        existing.updated_at = now;
        existing.entries = entries;
    } else {
        file.loadouts.push(Loadout {
            name: name.clone(),
            created_at: now.clone(),
            updated_at: now,
            entries,
        });
    }

    write(config_dir, game_id, &file)?;

    let loadout = file
        .loadouts
        .into_iter()
        .find(|loadout| loadout.name == name)
        .ok_or_else(|| AppError::LoadoutNotFound(name))?;

    Ok(LoadoutSummary {
        name: loadout.name,
        entry_count: loadout.entries.len() as u32,
        enabled_count: loadout.entries.iter().filter(|entry| entry.enabled).count() as u32,
        created_at: loadout.created_at,
        updated_at: loadout.updated_at,
    })
}

pub fn delete(config_dir: &Path, game_id: &str, name: &str) -> AppResult<()> {
    let name = validate_name(name)?;
    let mut file = read(config_dir, game_id);
    let before = file.loadouts.len();

    file.loadouts
        .retain(|loadout| !loadout.name.eq_ignore_ascii_case(&name));

    if file.loadouts.len() == before {
        return Err(AppError::LoadoutNotFound(name));
    }

    write(config_dir, game_id, &file)
}

/// Write a timestamped copy of the current enabled/disabled state before a
/// destructive batch operation. Returns `None` when there is nothing to back up.
pub fn write_state_backup(config_dir: &Path, mods_dir: &Path) -> AppResult<Option<PathBuf>> {
    let states = snapshot(mods_dir)?;
    if states.is_empty() {
        return Ok(None);
    }

    let backups = config_dir.join("backups");
    fs::create_dir_all(&backups)?;

    let stamp = iso_utc_now().replace(':', "-");
    let path = backups.join(format!("mod-state-{stamp}-{}.json", unix_millis()));

    let payload = StateBackup {
        created_at: iso_utc_now(),
        mods_dir: mods_dir.display().to_string(),
        states,
    };
    let json = serde_json::to_string_pretty(&payload)?;

    crate::util::write_atomic(&path, json.as_bytes())?;
    prune_state_backups(&backups);

    log::info!("Wrote mod state backup to {}", path.display());
    Ok(Some(path))
}

/// Keep only the newest [`MAX_STATE_BACKUPS`] state files. Pruning is best
/// effort: the backup that was just written stays valid even when an old one
/// cannot be removed.
fn prune_state_backups(backups: &Path) {
    let Ok(entries) = fs::read_dir(backups) else {
        return;
    };

    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(STATE_BACKUP_PREFIX) && name.ends_with(".json"))
        })
        .collect();

    if files.len() <= MAX_STATE_BACKUPS {
        return;
    }

    // The name starts with the ISO timestamp it was written at, so the oldest
    // sort first; the millisecond suffix orders files written in one second.
    files.sort();
    for stale in &files[..files.len() - MAX_STATE_BACKUPS] {
        match fs::remove_file(stale) {
            Ok(()) => log::info!("Pruned old mod state backup {}", stale.display()),
            Err(error) => log::warn!("Could not prune {}: {error}", stale.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default importer, which is the one a legacy file is adopted for.
    const GAME: &str = crate::games::DEFAULT_GAME;

    fn temp_dir(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "zzmm-loadouts-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn make_mod(root: &Path, folder: &str) {
        fs::create_dir_all(root.join(folder)).expect("mod folder");
    }

    #[test]
    fn saves_updates_lists_and_deletes_loadouts() {
        let config = temp_dir("config");
        let mods = temp_dir("mods");
        make_mod(&mods, "Alpha");
        make_mod(&mods, "DISABLED_Beta");

        let saved = save(&config, GAME, &mods, "  Daily  ").expect("save");
        assert_eq!(saved.name, "Daily");
        assert_eq!(saved.entry_count, 2);
        assert_eq!(saved.enabled_count, 1);

        // Saving again with the same name updates in place.
        make_mod(&mods, "Gamma");
        let updated = save(&config, GAME, &mods, "daily").expect("update");
        assert_eq!(updated.entry_count, 3);
        assert_eq!(list(&config, GAME).len(), 1);
        assert_eq!(list(&config, GAME)[0].name, "daily");

        let loadout = get(&config, GAME, "DAILY").expect("get");
        assert_eq!(loadout.entries.len(), 3);
        assert!(loadout
            .entries
            .iter()
            .any(|entry| entry.base_name == "Beta" && !entry.enabled));

        delete(&config, GAME, "Daily").expect("delete");
        assert!(list(&config, GAME).is_empty());
        assert!(matches!(
            delete(&config, GAME, "Daily"),
            Err(AppError::LoadoutNotFound(_))
        ));

        fs::remove_dir_all(&config).ok();
        fs::remove_dir_all(&mods).ok();
    }

    #[test]
    fn rejects_empty_names_and_backs_up_corrupt_files() {
        let config = temp_dir("corrupt");
        assert!(matches!(
            save(&config, GAME, &config, "   "),
            Err(AppError::InvalidLoadout(_))
        ));

        fs::write(path_in(&config, GAME), "{not json").expect("write corrupt file");
        assert!(list(&config, GAME).is_empty());

        let backups = fs::read_dir(&config)
            .expect("read config")
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("loadouts-{GAME}.json.corrupt-"))
            })
            .count();
        assert_eq!(backups, 1);

        fs::remove_dir_all(&config).ok();
    }

    #[test]
    fn games_keep_separate_loadouts() {
        let config = temp_dir("per-game-config");
        let mods = temp_dir("per-game-mods");
        make_mod(&mods, "Alpha");

        save(&config, "ZZMI", &mods, "Daily").expect("zzmi save");
        make_mod(&mods, "Beta");
        save(&config, "GIMI", &mods, "Genshin run").expect("gimi save");

        assert_ne!(path_in(&config, "ZZMI"), path_in(&config, "GIMI"));
        assert_eq!(list(&config, "ZZMI").len(), 1);
        assert_eq!(list(&config, "ZZMI")[0].name, "Daily");
        assert_eq!(list(&config, "GIMI").len(), 1);
        assert_eq!(list(&config, "GIMI")[0].name, "Genshin run");
        assert!(matches!(
            get(&config, "GIMI", "Daily"),
            Err(AppError::LoadoutNotFound(_))
        ));

        // Deleting one game's loadout leaves the other game's alone.
        delete(&config, "ZZMI", "Daily").expect("delete");
        assert!(list(&config, "ZZMI").is_empty());
        assert_eq!(list(&config, "GIMI")[0].name, "Genshin run");

        fs::remove_dir_all(&config).ok();
        fs::remove_dir_all(&mods).ok();
    }

    #[test]
    fn the_legacy_shared_file_is_adopted_once_by_the_default_game() {
        let config = temp_dir("legacy-config");
        fs::write(
            config.join(LEGACY_FILE),
            r#"{"schemaVersion":1,"loadouts":[{"name":"Old","createdAt":"x","updatedAt":"x","entries":[]}]}"#,
        )
        .expect("write legacy file");

        // A non-default game never adopts it and starts empty.
        assert!(list(&config, "GIMI").is_empty());
        assert!(
            config.join(LEGACY_FILE).exists(),
            "the legacy file is left for the default game"
        );

        // The default game adopts it exactly once.
        assert_eq!(list(&config, GAME)[0].name, "Old");
        assert!(!config.join(LEGACY_FILE).exists(), "the legacy file is moved");
        assert!(path_in(&config, GAME).exists());
        assert_eq!(list(&config, GAME).len(), 1, "adopted once, never twice");

        fs::remove_dir_all(&config).ok();
    }

    #[test]
    fn writes_state_backups_with_the_current_prefixes() {
        let config = temp_dir("backup-config");
        let mods = temp_dir("backup-mods");
        make_mod(&mods, "Enabled Mod");
        make_mod(&mods, "DISABLED_Disabled Mod");

        let path = write_state_backup(&config, &mods)
            .expect("backup")
            .expect("some backup");
        let raw = fs::read_to_string(&path).expect("read backup");
        assert!(raw.contains("\"Enabled Mod\""));
        assert!(raw.contains("\"DISABLED_Disabled Mod\""));

        fs::remove_dir_all(&config).ok();
        fs::remove_dir_all(&mods).ok();
    }

    #[test]
    fn keeps_only_the_newest_twenty_state_backups() {
        let config = temp_dir("prune-config");
        let mods = temp_dir("prune-mods");
        make_mod(&mods, "Mod");

        let backups = config.join("backups");
        fs::create_dir_all(&backups).expect("backups dir");
        for index in 1000..1023 {
            fs::write(
                backups.join(format!("mod-state-2026-01-01T00-00-00Z-{index}.json")),
                "{}",
            )
            .expect("seed backup");
        }

        let newest = write_state_backup(&config, &mods)
            .expect("backup")
            .expect("some backup");

        let left: Vec<String> = fs::read_dir(&backups)
            .expect("read backups")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();

        assert_eq!(left.len(), MAX_STATE_BACKUPS, "old backups are pruned: {left:?}");
        for index in 1000..1004 {
            assert!(
                !left.contains(&format!("mod-state-2026-01-01T00-00-00Z-{index}.json")),
                "the oldest backups are the ones dropped: {left:?}"
            );
        }
        for index in 1004..1023 {
            assert!(left.contains(&format!("mod-state-2026-01-01T00-00-00Z-{index}.json")));
        }
        assert!(left.contains(&newest.file_name().unwrap().to_string_lossy().to_string()));

        fs::remove_dir_all(&config).ok();
        fs::remove_dir_all(&mods).ok();
    }
}
