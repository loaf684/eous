//! What the preview remembers between runs: the per-mod toggle values.
//!
//! One small JSON file in the app config folder, next to `settings.json` and
//! `fixer.json`, written with the project's atomic temp-file + rename. Values
//! are keyed by the mod's folder and by the INI that declares the `$variable`,
//! so switching to another mod, disabling the folder and re-enabling it, or
//! restarting the app cannot lose them. 3DMigoto's own `d3dx_user.ini` is still
//! written on every change so the game starts on the same variant; that file is
//! rewritten while the game runs, so it is not trusted as the only copy.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::ini_parser::text;
use crate::mods::scanner::split_disabled;

pub const STATE_FILE: &str = "preview-toggles.json";

/// Bumped when the file's shape changes. Version 1 is the first shape: before
/// it, the app only ever wrote `d3dx_user.ini`, and those values are adopted
/// into this store the first time a mod is read (see `read_preview_toggles`).
const SCHEMA_VERSION: u32 = 1;

/// Mod folder → INI (relative to the mod root) → variable → value, all
/// lower-cased with `/` separators so Windows casing and path style never
/// produce a second key for the same toggle.
type Mods = BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>;

/// A value as it is keyed in the store: the INI that declares it (relative to
/// the mod root, lower-cased) and the `$variable` name without the `$`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredToggle {
    pub ini: String,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleStore {
    #[serde(default = "schema_version")]
    pub version: u32,
    #[serde(default)]
    mods: Mods,
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for ToggleStore {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            mods: BTreeMap::new(),
        }
    }
}

impl ToggleStore {
    /// Every stored value for one mod, sorted by INI then name.
    pub fn entries(&self, folder: &str) -> Vec<StoredToggle> {
        let Some(inis) = self.mods.get(&folder_key(folder)) else {
            return Vec::new();
        };

        let mut entries: Vec<StoredToggle> = inis
            .iter()
            .flat_map(|(ini, variables)| {
                variables.iter().map(|(name, value)| StoredToggle {
                    ini: ini.clone(),
                    name: name.clone(),
                    value: value.clone(),
                })
            })
            .collect();
        entries.sort();
        entries
    }

    /// The stored value for one variable, regardless of which INI holds it.
    pub fn value(&self, folder: &str, name: &str) -> Option<String> {
        let name = variable_key(name);
        self.mods
            .get(&folder_key(folder))?
            .values()
            .find_map(|variables| variables.get(&name).cloned())
    }

    /// Store one value under the INI that declares it.
    pub fn set(&mut self, folder: &str, ini: &str, name: &str, value: &str) {
        self.mods
            .entry(folder_key(folder))
            .or_default()
            .entry(ini_key(ini))
            .or_default()
            .insert(variable_key(name), value.trim().to_string());
    }

    /// Drop every stored value whose variable the mod no longer declares.
    ///
    /// `declared` holds the `(ini, variable)` pairs the mod declares today, so
    /// a removed toggle cannot resurface and one moved to another INI starts
    /// from the mod's own default instead of the old file's value. Returns the
    /// variable names that were dropped, in order.
    pub fn retain_declared(
        &mut self,
        folder: &str,
        declared: &[(String, String)],
    ) -> Vec<String> {
        let key = folder_key(folder);
        let Some(inis) = self.mods.get_mut(&key) else {
            return Vec::new();
        };

        let wanted: std::collections::BTreeSet<(String, String)> = declared
            .iter()
            .map(|(ini, name)| (ini_key(ini), variable_key(name)))
            .collect();

        let mut dropped = Vec::new();
        for (ini, variables) in inis.iter_mut() {
            variables.retain(|name, _| {
                if wanted.contains(&(ini.clone(), name.clone())) {
                    true
                } else {
                    dropped.push(name.clone());
                    false
                }
            });
        }
        inis.retain(|_, variables| !variables.is_empty());
        if inis.is_empty() {
            self.mods.remove(&key);
        }
        dropped.sort();
        dropped
    }

    /// Forget every value for one mod, returning what was removed so its
    /// `d3dx_user.ini` keys can be cleared too.
    pub fn remove_mod(&mut self, folder: &str) -> Vec<StoredToggle> {
        let entries = self.entries(folder);
        self.mods.remove(&folder_key(folder));
        entries
    }
}

/// Fold one folder name into its store key. The `DISABLED_` prefix is dropped
/// so disabling and re-enabling a folder keeps the same key, and case plus
/// separators are folded the way the rest of the app compares paths.
pub fn folder_key(folder_name: &str) -> String {
    let (_, base) = split_disabled(folder_name);
    base.trim().replace('/', "\\").to_ascii_lowercase()
}

/// INI paths are relative to the mod root; keep them lower-cased with forward
/// slashes so `Sub\File.ini` and `sub/file.ini` are one key.
fn ini_key(ini_relative: &str) -> String {
    ini_relative
        .trim()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

/// `$Jacket` and `jacket` are the same 3DMigoto variable.
fn variable_key(name: &str) -> String {
    name.trim().trim_start_matches('$').to_ascii_lowercase()
}

/// `<config dir>/preview-toggles.json`.
pub fn path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(STATE_FILE)
}

/// Read the store, falling back to empty. An unparsable file is moved aside
/// instead of overwritten, so stored toggle values are never silently lost.
pub fn load(path: &Path) -> ToggleStore {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ToggleStore::default();
        }
        Err(error) => {
            log::warn!("Could not read {}: {error}", path.display());
            return ToggleStore::default();
        }
    };

    match serde_json::from_str::<ToggleStore>(&raw) {
        Ok(store) => store,
        Err(error) => {
            let aside = path.with_extension(format!("json.corrupt-{}", crate::util::unix_now()));
            log::error!(
                "{} is not valid JSON ({error}); moving it aside to {}",
                path.display(),
                aside.display()
            );
            if let Err(rename_error) = fs::rename(path, &aside) {
                log::error!("Could not move the unreadable toggle store aside: {rename_error}");
            }
            ToggleStore::default()
        }
    }
}

pub fn save(path: &Path, store: &ToggleStore) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let json = serde_json::to_string_pretty(store)?;
    text::write_atomic(path, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_fold_case_separators_and_the_disabled_prefix() {
        assert_eq!(folder_key("DISABLED_HatMod"), "hatmod");
        assert_eq!(folder_key("hatmod"), "hatmod");
        assert_eq!(ini_key("Sub\\Hat.INI"), "sub/hat.ini");
        assert_eq!(variable_key("$Jacket"), "jacket");
    }

    #[test]
    fn a_disabled_folder_reads_the_same_values() {
        let mut store = ToggleStore::default();
        store.set("HatMod", "HatMod.ini", "Show_Hat", "1");

        let disabled = store.entries("DISABLED_HatMod");
        assert_eq!(disabled.len(), 1, "{disabled:?}");
        assert_eq!(disabled[0].value, "1");
        // The same key, so a re-enable does not see a second, empty entry.
        assert_eq!(store.remove_mod("DISABLED_HatMod").len(), 1);
        assert!(store.entries("HatMod").is_empty());
    }

    #[test]
    fn a_value_the_mod_no_longer_declares_is_dropped() {
        let mut store = ToggleStore::default();
        store.set("HatMod", "HatMod.ini", "jacket", "1");
        store.set("HatMod", "HatMod.ini", "hat", "1");

        let dropped = store.retain_declared(
            "HatMod",
            &[("HatMod.ini".to_string(), "hat".to_string())],
        );

        assert_eq!(dropped, vec!["jacket".to_string()]);
        let left = store.entries("HatMod");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "hat");
    }

    #[test]
    fn a_value_moved_to_another_ini_is_dropped() {
        let mut store = ToggleStore::default();
        store.set("HatMod", "old.ini", "hat", "1");

        let dropped = store.retain_declared(
            "HatMod",
            &[("new.ini".to_string(), "hat".to_string())],
        );

        assert_eq!(dropped, vec!["hat".to_string()]);
        assert!(store.entries("HatMod").is_empty());
    }

    #[test]
    fn an_unparsable_file_is_moved_aside_and_reads_empty() {
        let dir = std::env::temp_dir().join(format!("zzmm-toggles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(STATE_FILE);
        fs::write(&path, "{ not json").expect("write");

        let store = load(&path);
        assert!(store.entries("anything").is_empty());
        assert!(!path.exists(), "the corrupt file is moved, not overwritten");

        let aside = fs::read_dir(&dir)
            .expect("dir")
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains("corrupt"));
        assert!(aside, "a corrupt-file copy is kept");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_trips_through_the_atomic_writer() {
        let dir = std::env::temp_dir().join(format!("zzmm-toggles-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(STATE_FILE);

        let mut store = ToggleStore::default();
        store.set("HatMod", "HatMod.ini", "show_hat", "1");
        save(&path, &store).expect("save");

        let reloaded = load(&path);
        assert_eq!(reloaded.version, SCHEMA_VERSION);
        assert_eq!(
            reloaded.entries("HatMod"),
            vec![StoredToggle {
                ini: "hatmod.ini".to_string(),
                name: "show_hat".to_string(),
                value: "1".to_string(),
            }]
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
