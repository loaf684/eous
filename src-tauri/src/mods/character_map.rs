//! GameBanana subcategory <-> ZZZ roster mapping.
//!
//! The roster in [`super::characters`] is the app's vocabulary; GameBanana's
//! category tree is where the character names actually live. This module fetches
//! the children of the Character Skins category from the public apiv11 API,
//! resolves each one onto the roster, and persists the result next to the
//! settings so browsing and grouping keep working offline.
//!
//! The bundled baseline (generated from a live fetch, see
//! `assets/character-map.baseline.json`) is the offline fallback. A sync never
//! destroys a good mapping: fetch errors, unknown payload shapes and empty
//! responses leave the current entries in place and only record a diagnostic.

use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::api::client::get_json;
use crate::error::{AppError, AppResult};
use crate::mods::characters;

/// `https://gamebanana.com/mods/cats/30305` — the Zenless Zone Zero
/// "Character Skins" category. Its `SubCategories` children are the per
/// character categories this map tracks.
pub const SKINS_CATEGORY_ID: u64 = 30305;

/// File name inside the app config folder.
pub const MAP_FILE: &str = "character-map.json";

/// Bumped whenever the persisted shape changes; an older file is replaced by the
/// bundled baseline instead of being misread.
pub const MAP_VERSION: u32 = 1;

/// How long a mapping is trusted before a background refresh is attempted.
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

const BASELINE_JSON: &str = include_str!("../../assets/character-map.baseline.json");

fn endpoint(category_id: u64) -> String {
    format!("https://gamebanana.com/apiv11/ModCategory/{category_id}/SubCategories")
}

// ---------------------------------------------------------------------------
// Wire model
// ---------------------------------------------------------------------------

/// One child of the Character Skins category. The endpoint returns a bare JSON
/// array; `_sUrl` carries the category id (`.../mods/cats/30309`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawSubCategory {
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_sUrl", default)]
    pub url: Option<String>,
}

fn category_id_from_url(url: Option<&str>) -> Option<u64> {
    let value = url?.trim().trim_end_matches('/');
    value.rsplit('/').next()?.parse().ok()
}

// ---------------------------------------------------------------------------
// Persisted model
// ---------------------------------------------------------------------------

/// One GameBanana subcategory and the roster name it resolves to. `character`
/// is `None` while the roster has no match, so the category keeps its
/// GameBanana name and is reported as unmapped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryMapping {
    #[serde(default)]
    pub id: u64,
    pub game_banana_name: String,
    #[serde(default)]
    pub character: Option<String>,
}

/// Versioned on-disk mapping. `error` is in-memory only (a failed refresh is not
/// persisted), so the last good file always stays loadable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterMap {
    pub version: u32,
    pub category_id: u64,
    #[serde(default)]
    pub fetched_at: Option<i64>,
    #[serde(default)]
    pub source: String,
    /// Last refresh failure, kept for the diagnostic surface.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub entries: Vec<CategoryMapping>,
}

impl Default for CharacterMap {
    fn default() -> Self {
        Self {
            version: MAP_VERSION,
            category_id: SKINS_CATEGORY_ID,
            fetched_at: None,
            source: "baseline".to_string(),
            error: None,
            entries: Vec::new(),
        }
    }
}

/// What one GameBanana subcategory resolves to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCharacter {
    /// Canonical roster name, or the GameBanana name kept visible while the
    /// category is unmapped. `None` when there is no subcategory at all.
    pub character: Option<String>,
    /// True when the category is known but no roster name matches it (yet).
    pub unmapped: bool,
}

impl ResolvedCharacter {
    fn none() -> Self {
        Self {
            character: None,
            unmapped: false,
        }
    }
}

/// Serialized snapshot for the Settings diagnostic surface.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterMapStatus {
    pub version: u32,
    pub category_id: u64,
    pub source: String,
    pub fetched_at: Option<i64>,
    pub stale: bool,
    pub endpoint: String,
    pub subcategories: u32,
    pub mapped: u32,
    pub unmapped: u32,
    pub error: Option<String>,
    /// GameBanana names that still have no roster match, so they are visible
    /// (and can be reported) instead of silently disappearing.
    pub unmapped_names: Vec<String>,
    /// True when the last refresh replaced the mapping.
    pub updated: bool,
}

// ---------------------------------------------------------------------------
// Building and resolving
// ---------------------------------------------------------------------------

impl CharacterMap {
    /// The copy compiled into the app: the offline fallback.
    pub fn baseline() -> Self {
        match serde_json::from_str::<Self>(BASELINE_JSON) {
            Ok(mut map) => {
                map.version = MAP_VERSION;
                map.source = "baseline".to_string();
                map.error = None;
                map
            }
            Err(error) => {
                log::error!("Bundled character map is invalid: {error}");
                Self::default()
            }
        }
    }

    /// Build a map from one API response. Returns `Err` when the payload has no
    /// usable categories (an API shape change or a temporary outage serialized
    /// as `[]`), so callers keep the previous mapping.
    pub fn build(
        category_id: u64,
        raw: &[RawSubCategory],
        fetched_at: i64,
    ) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        let mut seen = HashSet::new();

        for item in raw {
            let name = item.name.trim();
            if name.is_empty() {
                continue;
            }

            let key = name.to_lowercase();
            if !seen.insert(key) {
                continue;
            }

            entries.push(CategoryMapping {
                id: category_id_from_url(item.url.as_deref()).unwrap_or(0),
                game_banana_name: name.to_string(),
                character: characters::category_character(name).map(str::to_string),
            });
        }

        if entries.is_empty() {
            return Err("GameBanana returned no character subcategories.".to_string());
        }

        entries.sort_by(|a, b| {
            a.game_banana_name
                .to_lowercase()
                .cmp(&b.game_banana_name.to_lowercase())
        });

        Ok(Self {
            version: MAP_VERSION,
            category_id,
            fetched_at: Some(fetched_at),
            source: "network".to_string(),
            error: None,
            entries,
        })
    }

    /// Keep categories that vanished upstream so mods already grouped under
    /// them still resolve; a category shared with the fresh response is not
    /// duplicated.
    pub fn merge_previous(&mut self, previous: &Self) {
        for old in &previous.entries {
            let present = self.entries.iter().any(|entry| {
                (entry.id != 0 && entry.id == old.id)
                    || entry
                        .game_banana_name
                        .eq_ignore_ascii_case(&old.game_banana_name)
            });

            if !present {
                self.entries.push(old.clone());
            }
        }
    }

    /// Resolve one GameBanana subcategory name.
    ///
    /// The live roster is consulted first, so a later roster update maps a
    /// previously unmapped category without a fresh sync. Then the persisted
    /// mapping supplies a stored match. Anything else keeps its GameBanana name
    /// and is flagged unmapped — never `Uncategorized`.
    pub fn resolve(&self, name: &str) -> ResolvedCharacter {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return ResolvedCharacter::none();
        }

        if let Some(character) = characters::category_character(trimmed) {
            return ResolvedCharacter {
                character: Some(character.to_string()),
                unmapped: false,
            };
        }

        if let Some(entry) = self.entry(trimmed) {
            if let Some(character) = &entry.character {
                return ResolvedCharacter {
                    character: Some(character.clone()),
                    unmapped: false,
                };
            }
        }

        ResolvedCharacter {
            character: Some(trimmed.to_string()),
            unmapped: true,
        }
    }

    /// The stored entry for one GameBanana name, case-insensitive.
    pub fn entry(&self, name: &str) -> Option<&CategoryMapping> {
        let name = name.trim();
        self.entries
            .iter()
            .find(|entry| entry.game_banana_name.eq_ignore_ascii_case(name))
    }

    pub fn unmapped_names(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| entry.character.is_none())
            .map(|entry| entry.game_banana_name.clone())
            .collect()
    }

    /// Record a failed refresh without touching the entries.
    pub fn apply_failure(&mut self, message: String) {
        self.error = Some(message);
    }

    pub fn status(&self, updated: bool) -> CharacterMapStatus {
        let unmapped_names = self.unmapped_names();
        let unmapped = unmapped_names.len() as u32;

        CharacterMapStatus {
            version: self.version,
            category_id: self.category_id,
            source: self.source.clone(),
            fetched_at: self.fetched_at,
            stale: is_stale(self),
            endpoint: endpoint(self.category_id),
            subcategories: self.entries.len() as u32,
            mapped: (self.entries.len() as u32).saturating_sub(unmapped),
            unmapped,
            error: self.error.clone(),
            unmapped_names,
            updated,
        }
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// A mapping older than [`REFRESH_INTERVAL`], never synced, or carrying the
/// bundled baseline only, is due for a refresh.
pub fn is_stale(map: &CharacterMap) -> bool {
    match map.fetched_at {
        Some(fetched) => now_secs().saturating_sub(fetched) >= REFRESH_INTERVAL.as_secs() as i64,
        None => true,
    }
}

// ---------------------------------------------------------------------------
// Process-wide mapping
// ---------------------------------------------------------------------------

static MAP: LazyLock<RwLock<CharacterMap>> = LazyLock::new(|| RwLock::new(CharacterMap::baseline()));

/// Serializes refreshes so two triggers cannot race the file or the mapping.
static SYNC_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

fn read_map() -> std::sync::RwLockReadGuard<'static, CharacterMap> {
    MAP.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn publish(map: &CharacterMap) {
    {
        let mut current = MAP.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        *current = map.clone();
    }

    // The scanner uses this set to keep an unmapped GameBanana name out of
    // `Uncategorized`.
    characters::set_unmapped_categories(
        map.entries
            .iter()
            .filter(|entry| entry.character.is_none())
            .map(|entry| entry.game_banana_name.clone()),
    );
}

/// The current mapping, cloned for callers that need more than one lookup.
pub fn snapshot() -> CharacterMap {
    read_map().clone()
}

/// Resolve one GameBanana subcategory name against the current mapping. Cheap
/// enough to call per browse result: a read lock, no allocation of the map.
pub fn resolve_subcategory(name: &str) -> ResolvedCharacter {
    read_map().resolve(name)
}

pub fn status() -> CharacterMapStatus {
    read_map().status(false)
}

/// Load the persisted mapping, falling back to the bundled baseline. Called once
/// during app setup, before any command runs.
pub fn load(config_dir: &Path) -> CharacterMap {
    let path = path_in(config_dir);
    let map = match std::fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<CharacterMap>(&raw) {
            Ok(map) if map.version == MAP_VERSION && !map.entries.is_empty() => CharacterMap {
                source: "disk".to_string(),
                error: None,
                ..map
            },
            Ok(map) => {
                log::warn!(
                    "Ignoring character map {} (version {}): shape is empty or outdated",
                    path.display(),
                    map.version
                );
                CharacterMap::baseline()
            }
            Err(error) => {
                log::warn!("Ignoring invalid character map {}: {error}", path.display());
                CharacterMap::baseline()
            }
        },
        Err(_) => CharacterMap::baseline(),
    };

    publish(&map);
    map
}

pub fn path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(MAP_FILE)
}

fn save(config_dir: &Path, map: &CharacterMap) {
    let path = path_in(config_dir);
    let temp = path.with_extension("json.tmp");

    let json = match serde_json::to_string_pretty(map) {
        Ok(json) => json,
        Err(error) => {
            log::warn!("Could not serialize character map: {error}");
            return;
        }
    };

    let result = std::fs::create_dir_all(config_dir)
        .and_then(|_| std::fs::write(&temp, json))
        .and_then(|_| std::fs::rename(&temp, &path));

    if let Err(error) = result {
        log::warn!("Could not save character map {}: {error}", path.display());
        let _ = std::fs::remove_file(&temp);
    }
}

async fn fetch_subcategories() -> AppResult<Vec<RawSubCategory>> {
    get_json::<Vec<RawSubCategory>>(&endpoint(SKINS_CATEGORY_ID)).await
}

/// The live API response for the configured category.
pub async fn fetch_live() -> AppResult<Vec<RawSubCategory>> {
    fetch_subcategories().await
}

/// Refresh the mapping from GameBanana, at most once per [`REFRESH_INTERVAL`]
/// unless `force` is set.
///
/// Never returns an error for a network failure: the last good mapping stays
/// published and the failure is reported through [`CharacterMapStatus::error`].
/// The UI trigger is asynchronous, so no caller waits on the network before it
/// can render.
pub async fn refresh(config_dir: &Path, force: bool) -> CharacterMapStatus {
    let _guard = SYNC_LOCK.lock().await;

    let current = snapshot();
    if !force && !is_stale(&current) {
        return current.status(false);
    }

    refresh_with(config_dir, fetch_live).await
}

/// [`refresh`] with an injectable fetch, so tests can exercise the failure path
/// without touching the network.
async fn refresh_with<F, Fut>(config_dir: &Path, fetch: F) -> CharacterMapStatus
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = AppResult<Vec<RawSubCategory>>>,
{
    let current = snapshot();

    match fetch().await {
        Ok(raw) => match CharacterMap::build(SKINS_CATEGORY_ID, &raw, now_secs()) {
            Ok(mut next) => {
                next.merge_previous(&current);
                save(config_dir, &next);
                publish(&next);
                next.status(true)
            }
            Err(message) => {
                // Unknown shape: keep the last good entries and say why the
                // refresh was skipped.
                let mut failed = current;
                failed.apply_failure(message);
                publish(&failed);
                failed.status(false)
            }
        },
        Err(error) => {
            log::warn!("Character map refresh failed, keeping the previous mapping: {error}");
            let mut failed = current;
            failed.apply_failure(error.to_string());
            publish(&failed);
            failed.status(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"[
        {"_sName": "Ellen Joe", "_sUrl": "https://gamebanana.com/mods/cats/30341", "_nItemCount": 151},
        {"_sName": "Soldier 0 Anby", "_sUrl": "https://gamebanana.com/mods/cats/35835", "_nItemCount": 77},
        {"_sName": "Anby Demara", "_sUrl": "https://gamebanana.com/mods/cats/30336", "_nItemCount": 117},
        {"_sName": "Nova Quill", "_sUrl": "https://gamebanana.com/mods/cats/99999", "_nItemCount": 1},
        {"_sName": "Velina Airgid", "_sUrl": "https://gamebanana.com/mods/cats/46553", "_nItemCount": 114}
    ]"#;

    fn raw(json: &str) -> Vec<RawSubCategory> {
        serde_json::from_str(json).expect("fixture JSON")
    }

    fn fixture_map() -> CharacterMap {
        CharacterMap::build(SKINS_CATEGORY_ID, &raw(FIXTURE), 1_700_000_000).expect("fixture map")
    }

    #[test]
    fn resolves_live_category_names_through_the_roster() {
        assert_eq!(characters::category_character("Ellen Joe"), Some("Ellen Joe"));
        assert_eq!(
            characters::category_character("Velina Airgid"),
            Some("Velina Airgid")
        );
        // Longest alias wins: the full Soldier 0 Anby name beats the "Anby"
        // alias of Anby Demara.
        assert_eq!(
            characters::category_character("Soldier 0 Anby"),
            Some("Soldier 0 Anby")
        );
        assert_eq!(
            characters::category_character("soldier 0 anby"),
            Some("Soldier 0 Anby")
        );
        assert_eq!(characters::category_character("Sunbringer"), None);
    }

    #[test]
    fn fictional_new_character_is_its_own_unmapped_category() {
        let map = fixture_map();

        let status = map.status(false);
        assert_eq!(status.subcategories, 5);
        assert_eq!(status.mapped, 4);
        assert_eq!(status.unmapped, 1);
        assert_eq!(status.unmapped_names, vec!["Nova Quill".to_string()]);

        let nova = map.resolve("Nova Quill");
        assert_eq!(nova.character.as_deref(), Some("Nova Quill"));
        assert!(nova.unmapped);

        // Existing mappings are untouched.
        let ellen = map.resolve("Ellen Joe");
        assert_eq!(ellen.character.as_deref(), Some("Ellen Joe"));
        assert!(!ellen.unmapped);
        assert_eq!(
            map.resolve("Soldier 0 Anby").character.as_deref(),
            Some("Soldier 0 Anby")
        );

        assert_eq!(map.entry("nova quill").map(|entry| entry.id), Some(99999));
    }

    #[test]
    fn later_sync_maps_a_previously_unmapped_name() {
        // First fetch: GameBanana knows the category, the roster does not yet.
        let first = fixture_map();
        assert!(first.resolve("Nova Quill").unmapped);

        // A later sync (after a roster/alias update) resolves the same
        // GameBanana category to a roster name and keeps the id, so the stored
        // mapping is upgraded in place.
        let later = r#"[
            {"_sName": "Nova Quill", "_sUrl": "https://gamebanana.com/mods/cats/99999", "_nItemCount": 1},
            {"_sName": "Ellen Joe", "_sUrl": "https://gamebanana.com/mods/cats/30341", "_nItemCount": 151}
        ]"#;
        let mut second = CharacterMap::build(SKINS_CATEGORY_ID, &raw(later), 1_700_100_000)
            .expect("second map");
        // Simulate a roster update: the category now resolves to a name.
        let nova = second
            .entries
            .iter_mut()
            .find(|entry| entry.game_banana_name == "Nova Quill")
            .expect("Nova Quill entry");
        nova.character = Some("Nova Quill".to_string());

        let mut merged = second.clone();
        merged.merge_previous(&first);

        let resolved = merged.resolve("Nova Quill");
        assert_eq!(resolved.character.as_deref(), Some("Nova Quill"));
        assert!(!resolved.unmapped);
        assert_eq!(merged.unmapped_names(), Vec::<String>::new());
        // The category that disappeared upstream is retained, not dropped.
        assert!(merged.entry("Velina Airgid").is_some());
    }

    #[test]
    fn offline_failure_keeps_the_last_good_mapping() {
        let before = fixture_map();
        let mut after = before.clone();
        after.apply_failure("offline: could not reach gamebanana.com".to_string());

        assert_eq!(after.entries, before.entries);
        assert_eq!(after.fetched_at, before.fetched_at);
        let status = after.status(false);
        assert_eq!(status.mapped, before.status(false).mapped);
        assert_eq!(status.unmapped_names, vec!["Nova Quill".to_string()]);
        assert!(status
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("offline"));
    }

    #[test]
    fn failed_refresh_keeps_the_published_mapping() {
        let _guard = characters::registry_test_lock();
        let config = temp_dir("offline");
        let base = fixture_map();
        save(&config, &base);
        publish(&base);

        let status = tauri::async_runtime::block_on(refresh_with(&config, || async {
            Err(AppError::GameBanana(
                "offline: could not reach gamebanana.com".to_string(),
            ))
        }));

        assert_eq!(
            status.error.as_deref(),
            Some("GameBanana request failed: offline: could not reach gamebanana.com")
        );
        assert_eq!(status.mapped, 4);
        // The file is untouched, so a restart still loads the last good map.
        let reloaded = CharacterMap::build(
            SKINS_CATEGORY_ID,
            &raw(FIXTURE),
            1_700_000_000,
        )
        .expect("fixture map");
        assert_eq!(base.entries, reloaded.entries);
        assert!(path_in(&config).exists());

        let _ = std::fs::remove_dir_all(&config);
    }

    #[test]
    fn empty_or_unknown_payloads_are_rejected() {
        assert!(CharacterMap::build(SKINS_CATEGORY_ID, &[], 0).is_err());
        assert!(CharacterMap::build(
            SKINS_CATEGORY_ID,
            &[RawSubCategory {
                name: "  ".to_string(),
                ..RawSubCategory::default()
            }],
            0
        )
        .is_err());
    }

    #[test]
    fn bundled_baseline_maps_every_live_roster_category() {
        // Generated from https://gamebanana.com/apiv11/ModCategory/30305/SubCategories
        // on 2026-12-02: 67 subcategories, 64 resolved by name, 3 unmapped.
        let baseline = CharacterMap::baseline();
        let status = baseline.status(false);

        assert_eq!(status.category_id, SKINS_CATEGORY_ID);
        assert_eq!(status.subcategories, 67);
        assert_eq!(status.mapped, 64);
        assert_eq!(status.unmapped, 3);
        assert_eq!(
            status.unmapped_names,
            vec![
                "Kafka".to_string(),
                "Robin".to_string(),
                "Sunbringer".to_string()
            ]
        );
        assert_eq!(
            baseline.resolve("Ellen Joe").character.as_deref(),
            Some("Ellen Joe")
        );
    }

    #[test]
    fn resolves_unknown_subcategories_as_visible_and_unmapped() {
        let map = CharacterMap::default();
        let resolved = map.resolve("Future Character");
        assert_eq!(resolved.character.as_deref(), Some("Future Character"));
        assert!(resolved.unmapped);
        assert_eq!(map.resolve("   ").character, None);
    }

    /// Maintenance task, not part of the offline suite: regenerates the bundled
    /// baseline from a live fetch.
    ///
    /// `cargo test --lib regenerate_baseline -- --ignored --nocapture`
    #[test]
    #[ignore = "network: regenerates assets/character-map.baseline.json"]
    fn regenerate_baseline_from_live_api() {
        let raw = tauri::async_runtime::block_on(fetch_live()).expect("live GameBanana fetch");
        let mut map = CharacterMap::build(SKINS_CATEGORY_ID, &raw, now_secs()).expect("live map");
        // The bundled copy is a fallback, not a fresh sync: no timestamp, so a
        // machine that has never synced refreshes on first launch.
        map.fetched_at = None;
        map.source = "baseline".to_string();

        let status = map.status(false);
        eprintln!(
            "endpoint={} subcategories={} mapped={} unmapped={} names={:?}",
            status.endpoint,
            status.subcategories,
            status.mapped,
            status.unmapped,
            status.unmapped_names
        );

        let json = serde_json::to_string_pretty(&map).expect("serialize baseline");
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("character-map.baseline.json");
        std::fs::write(&path, format!("{json}\n")).expect("write baseline");
        eprintln!("wrote {}", path.display());
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zzmm-character-map-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }
}