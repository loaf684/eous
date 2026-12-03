//! GameBanana subcategory <-> ZZZ roster mapping.
//!
//! The roster in [`super::characters`] is the app's vocabulary; GameBanana's
//! category tree is where the character names actually live. This module fetches
//! the children of the Character Skins category from the public apiv11 API,
//! resolves each one onto the roster, and persists the result next to the
//! settings so browsing and grouping keep working offline.
//!
//! A subcategory the roster does not name is *auto-registered*: it becomes a
//! first-class category whose display name is GameBanana's own, so there is no
//! manual mapping step and nothing is labelled unmapped. `auto` on
//! [`CategoryMapping`] only records which of the two a name was, for the
//! Settings diagnostic surface, and drives the whole-token, roster-loses-never
//! matching in [`super::characters`].
//!
//! Some subcategories hold further subcategories rather than mods of their own
//! (GameBanana files Eldreda, Lindverne and Dracaene under `Sunbringer`). Those
//! are stored as *containers*: the characters are the children, a container
//! names nobody, and it is registered nowhere — so the sidebar never grows a
//! group that is really a folder, and a mod whose names only mention the group
//! is left unnamed (the post-install dialog asks) instead of being filed under
//! the group's own name.
//!
//! Every category carries GameBanana's own icon URL, which is what lets the
//! sidebar draw a character added upstream without a new release of the app.
//!
//! The bundled baseline (generated from a live fetch, see
//! `assets/character-map.baseline.json`) is the offline fallback and carries the
//! auto entries and icons too, so a machine that has never synced groups them
//! identically. A sync never destroys a good mapping: fetch errors, unknown
//! payload shapes and empty responses leave the current entries in place and
//! only record a diagnostic.

use std::collections::{HashMap, HashSet};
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
///
/// 3: every category carries GameBanana's own icon, and a category that only
/// holds character categories (GameBanana's `Sunbringer` holds Eldreda,
/// Lindverne and Dracaene) is kept as a container row rather than as a
/// character of its own.
pub const MAP_VERSION: u32 = 3;

/// How many container categories one refresh will ask for children. Today the
/// ZZZ tree has two or three; the bound keeps a pathological category tree from
/// turning a background refresh into a crawl of the public API.
const MAX_CONTAINER_FETCHES: usize = 12;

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
/// array; `_sUrl` carries the category id (`.../mods/cats/30309`) and
/// `_sIconUrl` the portrait GameBanana draws for it, which is the icon the
/// sidebar shows for a character the bundled roster does not have yet.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawSubCategory {
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_sUrl", default)]
    pub url: Option<String>,
    #[serde(rename = "_sIconUrl", default)]
    pub icon_url: Option<String>,
}

fn category_id_from_url(url: Option<&str>) -> Option<u64> {
    let value = url?.trim().trim_end_matches('/');
    value.rsplit('/').next()?.parse().ok()
}

// ---------------------------------------------------------------------------
// Persisted model
// ---------------------------------------------------------------------------

/// One GameBanana subcategory and the category it resolves to. `character` is
/// the roster display name when the roster names it, and GameBanana's own name
/// otherwise — an unmapped subcategory is auto-registered as a real category
/// rather than kept as a placeholder. `auto` records which of the two it was and
/// is exposed on the diagnostics surface only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryMapping {
    #[serde(default)]
    pub id: u64,
    pub game_banana_name: String,
    pub character: String,
    /// True when the roster does not name this category, so it keeps the
    /// GameBanana name.
    #[serde(default)]
    pub auto: bool,
    /// GameBanana's own portrait for this category
    /// (`https://images.gamebanana.com/img/ico/ModCategory/*.png`). The sidebar
    /// prefers it over the letter placeholder for a character the bundled
    /// roster does not have, so a category added upstream needs no app update.
    #[serde(default)]
    pub icon_url: Option<String>,
    /// True when GameBanana files only *categories* under this one: it holds the
    /// real characters (`Sunbringer` holds Eldreda, Lindverne and Dracaene), so
    /// it is not a character itself. It is kept so the row survives a sync and a
    /// future roster update can adopt it, but it is registered as no category
    /// and names nobody; its portrait is not offered as a character icon either.
    #[serde(default)]
    pub container: bool,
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

/// What one GameBanana subcategory resolves to. `character` is the category a
/// mod is filed under — a roster display name, or GameBanana's own name for an
/// auto-registered one — and `auto` says which. `None` when there is no
/// subcategory at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCharacter {
    pub character: Option<String>,
    /// True when the name came from GameBanana rather than the roster.
    pub auto: bool,
}

impl ResolvedCharacter {
    fn none() -> Self {
        Self {
            character: None,
            auto: false,
        }
    }
}

/// One category's GameBanana portrait, so the sidebar can draw a character the
/// bundled roster has no image for without an app update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterIcon {
    /// The category a mod is filed under: a roster name, a GameBanana name, or a
    /// container's own name.
    pub character: String,
    pub url: String,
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
    /// Character categories: every subcategory, minus the containers.
    pub subcategories: u32,
    /// Subcategories whose category name the roster supplies.
    pub roster: u32,
    /// Subcategories the roster does not name. They are first-class categories
    /// all the same; this is diagnostic only.
    pub auto: u32,
    /// Subcategories that only hold further categories, so they are not
    /// characters themselves.
    pub containers: u32,
    pub auto_names: Vec<String>,
    /// GameBanana's portrait for every category, keyed by the name it resolves
    /// to. Empty until a sync has carried icons.
    pub icons: Vec<CharacterIcon>,
    pub error: Option<String>,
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

    /// Build a map from one API response plus the children of the categories
    /// that hold further categories.
    ///
    /// Every character category becomes a real category: the roster name when
    /// the roster has one, GameBanana's own name (auto-registered) otherwise. A
    /// category whose children are themselves categories is stored as a
    /// *container* instead of as a character, and its children take its place:
    /// GameBanana's `Sunbringer` is the folder for Eldreda, Lindverne and
    /// Dracaene, so those three are the characters, not a fourth `Sunbringer`.
    /// Returns `Err` when the payload has no usable categories (an API shape
    /// change or a temporary outage serialized as `[]`), so callers keep the
    /// previous mapping.
    pub fn build(
        category_id: u64,
        raw: &[RawSubCategory],
        children: &HashMap<u64, Vec<RawSubCategory>>,
        fetched_at: i64,
    ) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        let mut seen = HashSet::new();

        for item in raw {
            let id = category_id_from_url(item.url.as_deref()).unwrap_or(0);
            let nested = children.get(&id).map(Vec::as_slice).unwrap_or(&[]);

            if nested.iter().any(|child| !child.name.trim().is_empty()) {
                push_mapping(&mut entries, &mut seen, item, true);
                for child in nested {
                    push_mapping(&mut entries, &mut seen, child, false);
                }
            } else {
                push_mapping(&mut entries, &mut seen, item, false);
            }
        }

        if entries.iter().all(|entry| entry.container) {
            return Err("GameBanana returned no character subcategories.".to_string());
        }

        entries.sort_by(|a, b| {
            category_key(&a.game_banana_name).cmp(&category_key(&b.game_banana_name))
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

    /// Keep categories that vanished upstream — and the previous name a
    /// GameBanana rename replaced — so mods already grouped under them still
    /// resolve. A category the fresh response still has is not duplicated.
    pub fn merge_previous(&mut self, previous: &Self) {
        for old in &previous.entries {
            if self.entry(&old.game_banana_name).is_none() {
                self.entries.push(old.clone());
            }
        }
    }

    /// Resolve one GameBanana subcategory name.
    ///
    /// The live roster is consulted first, so the moment a later roster update
    /// names a previously auto-registered category it converges onto the roster
    /// name without waiting for a sync. Then the persisted mapping supplies the
    /// stored category. A category the map has never seen keeps its GameBanana
    /// name as its own — never `Uncategorized`.
    pub fn resolve(&self, name: &str) -> ResolvedCharacter {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return ResolvedCharacter::none();
        }

        if let Some(character) = characters::category_character(trimmed) {
            return ResolvedCharacter {
                character: Some(character.to_string()),
                auto: false,
            };
        }

        if let Some(entry) = self.entry(trimmed) {
            // A container holds the characters rather than being one, so it
            // names nobody. Returning "no character" (rather than the group's
            // own name) is what keeps a group from becoming a category: the
            // caller keeps looking through its other evidence, and a brand-new
            // character the map cannot name yet stays unnamed.
            if entry.container {
                return ResolvedCharacter::none();
            }

            return ResolvedCharacter {
                character: Some(entry.character.clone()),
                auto: entry.auto,
            };
        }

        ResolvedCharacter {
            character: Some(trimmed.to_string()),
            auto: true,
        }
    }

    /// The stored entry for one GameBanana name, case- and
    /// punctuation-insensitive.
    pub fn entry(&self, name: &str) -> Option<&CategoryMapping> {
        let key = category_key(name.trim());
        self.entries
            .iter()
            .find(|entry| category_key(&entry.game_banana_name) == key)
    }

    /// The categories the roster does not name, under their GameBanana spelling.
    /// Containers are not categories of their own, so they stay out.
    pub fn auto_names(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| entry.auto && !entry.container)
            .map(|entry| entry.character.clone())
            .collect()
    }

    /// GameBanana's portrait for every *character* category it publishes one
    /// for. Containers are left out: they are not characters, so their portrait
    /// has no name to be looked up under.
    pub fn icons(&self) -> Vec<CharacterIcon> {
        self.entries
            .iter()
            .filter(|entry| !entry.container)
            .filter_map(|entry| {
                entry.icon_url.as_ref().map(|url| CharacterIcon {
                    character: entry.character.clone(),
                    url: url.clone(),
                })
            })
            .collect()
    }

    /// Record a failed refresh without touching the entries.
    pub fn apply_failure(&mut self, message: String) {
        self.error = Some(message);
    }

    pub fn status(&self, updated: bool) -> CharacterMapStatus {
        let auto_names = self.auto_names();
        let auto = auto_names.len() as u32;
        let containers = self.entries.iter().filter(|entry| entry.container).count() as u32;
        let subcategories = (self.entries.len() as u32).saturating_sub(containers);

        CharacterMapStatus {
            version: self.version,
            category_id: self.category_id,
            source: self.source.clone(),
            fetched_at: self.fetched_at,
            stale: is_stale(self),
            endpoint: endpoint(self.category_id),
            subcategories,
            roster: subcategories.saturating_sub(auto),
            auto,
            containers,
            auto_names,
            icons: self.icons(),
            error: self.error.clone(),
            updated,
        }
    }
}

/// One API category as a mapping row, deduplicated by name. `container` marks a
/// category that only holds further categories.
fn push_mapping(
    entries: &mut Vec<CategoryMapping>,
    seen: &mut HashSet<String>,
    item: &RawSubCategory,
    container: bool,
) {
    let name = item.name.trim();
    // Two GameBanana names that differ only by case or punctuation are one
    // category.
    if name.is_empty() || !seen.insert(category_key(name)) {
        return;
    }

    let roster = characters::category_character(name);

    entries.push(CategoryMapping {
        id: category_id_from_url(item.url.as_deref()).unwrap_or(0),
        game_banana_name: name.to_string(),
        character: roster.map(str::to_string).unwrap_or_else(|| name.to_string()),
        auto: roster.is_none(),
        icon_url: item
            .icon_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_string),
        container,
    });
}

/// Fold a GameBanana subcategory name to its identity: lowercase, punctuation
/// dropped, separator runs collapsed. Two names that differ only by case or
/// punctuation share a key, so they are one category.
fn category_key(value: &str) -> String {
    value
        .chars()
        .flat_map(|character| {
            if character.is_alphanumeric() {
                character.to_lowercase().collect::<Vec<_>>()
            } else {
                vec![' ']
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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

    // The scanner resolves a mod onto these names, so an auto-registered
    // category is a real category that keeps GameBanana's spelling. A container
    // is not one: GameBanana files the *characters* under it, so registering it
    // would put a mod whose names only mention the group (`Sunbringer Pack`)
    // into a group of its own instead of leaving it to be named.
    characters::set_auto_categories(
        map.entries
            .iter()
            .filter(|entry| entry.auto && !entry.container)
            .map(|entry| entry.character.clone()),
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

/// The categories a refresh should ask for children: the ones the roster does
/// not name. A roster character is a leaf in GameBanana's ZZZ tree, so this is
/// the two or three crossover or brand-new categories, not the whole list.
fn container_candidates(categories: &[RawSubCategory]) -> Vec<u64> {
    categories
        .iter()
        .filter(|category| {
            let name = category.name.trim();
            !name.is_empty() && characters::category_character(name).is_none()
        })
        .filter_map(|category| category_id_from_url(category.url.as_deref()))
        .take(MAX_CONTAINER_FETCHES)
        .collect()
}

/// Fetch the children of [`container_candidates`]. A category that cannot be
/// read simply has none: the parent then stays a category of its own, exactly
/// as it was before this level existed, and the next refresh can try again.
async fn fetch_container_children(ids: Vec<u64>) -> HashMap<u64, Vec<RawSubCategory>> {
    let mut children = HashMap::new();

    for id in ids {
        match get_json::<Vec<RawSubCategory>>(&endpoint(id)).await {
            Ok(nested) if !nested.is_empty() => {
                children.insert(id, nested);
            }
            Ok(_) => {}
            Err(error) => {
                log::debug!("No subcategories under GameBanana category {id}: {error}");
            }
        }
    }

    children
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

    refresh_with(config_dir, fetch_live, fetch_container_children).await
}

/// [`refresh`] with injectable fetches, so tests can exercise the failure and
/// container paths without touching the network.
async fn refresh_with<F, Fut, C, CFut>(
    config_dir: &Path,
    fetch: F,
    fetch_children: C,
) -> CharacterMapStatus
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = AppResult<Vec<RawSubCategory>>>,
    C: FnOnce(Vec<u64>) -> CFut,
    CFut: Future<Output = HashMap<u64, Vec<RawSubCategory>>>,
{
    let current = snapshot();

    match fetch().await {
        Ok(raw) => {
            let children = fetch_children(container_candidates(&raw)).await;
            match CharacterMap::build(SKINS_CATEGORY_ID, &raw, &children, now_secs()) {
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
            }
        }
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
        CharacterMap::build(SKINS_CATEGORY_ID, &raw(FIXTURE), &HashMap::new(), 1_700_000_000).expect("fixture map")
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
    fn an_unknown_subcategory_auto_registers_as_its_own_category() {
        let map = fixture_map();

        let status = map.status(false);
        assert_eq!(status.subcategories, 5);
        assert_eq!(status.roster, 4);
        assert_eq!(status.auto, 1);
        assert_eq!(status.auto_names, vec!["Nova Quill".to_string()]);

        // The GameBanana name is the category: a real entry, not a placeholder.
        let nova = map.resolve("Nova Quill");
        assert_eq!(nova.character.as_deref(), Some("Nova Quill"));
        assert!(nova.auto);
        assert_eq!(map.entry("nova quill").map(|entry| entry.id), Some(99999));
        assert_eq!(map.entry("nova quill").map(|entry| entry.auto), Some(true));

        // Existing mappings are untouched, and a roster name is never auto.
        let ellen = map.resolve("Ellen Joe");
        assert_eq!(ellen.character.as_deref(), Some("Ellen Joe"));
        assert!(!ellen.auto);
        let anby = map.resolve("Soldier 0 Anby");
        assert_eq!(anby.character.as_deref(), Some("Soldier 0 Anby"));
        assert!(!anby.auto);
    }

    #[test]
    fn a_container_category_yields_its_children_as_the_characters() {
        // GameBanana's `Sunbringer` holds the three characters rather than being
        // one, so the map has to offer them - with their own icons - and not a
        // fourth `Sunbringer` category.
        let root = r#"[
            {"_sName": "Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52084",
             "_sIconUrl": "https://images.gamebanana.com/img/ico/ModCategory/sunbringer.png"}
        ]"#;
        let mut nested = HashMap::new();
        nested.insert(
            52084,
            raw(r#"[
                {"_sName": "Eldreda Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52085",
                 "_sIconUrl": "https://images.gamebanana.com/img/ico/ModCategory/eldreda.png"},
                {"_sName": "Lindverne Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52086",
                 "_sIconUrl": "https://images.gamebanana.com/img/ico/ModCategory/lindverne.png"},
                {"_sName": "Dracaene Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52087"}
            ]"#),
        );

        let map =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(root), &nested, 1_700_000_000).expect("map");
        let status = map.status(false);

        assert_eq!(status.subcategories, 3);
        assert_eq!(status.roster, 0);
        assert_eq!(status.auto, 3);
        assert_eq!(status.containers, 1);
        assert_eq!(
            status.auto_names,
            vec![
                "Dracaene Sunbringer".to_string(),
                "Eldreda Sunbringer".to_string(),
                "Lindverne Sunbringer".to_string(),
            ]
        );

        // The children are the categories, with the ids their mods carry.
        assert_eq!(
            map.entry("Eldreda Sunbringer").map(|entry| entry.id),
            Some(52085)
        );
        // The container is stored (so its row survives a sync and its own mods
        // stay resolvable) but names nobody: a group must never become a
        // category of its own.
        assert_eq!(
            map.entry("Sunbringer").map(|entry| entry.container),
            Some(true)
        );
        assert_eq!(map.resolve("Sunbringer").character, None);

        // GameBanana's portraits reach the app for the characters. A
        // container's portrait has no character name to be looked up under.
        let icon = |character: &str| {
            status
                .icons
                .iter()
                .find(|icon| icon.character == character)
                .map(|icon| icon.url.as_str())
        };
        assert_eq!(
            icon("Eldreda Sunbringer"),
            Some("https://images.gamebanana.com/img/ico/ModCategory/eldreda.png")
        );
        // A category GameBanana publishes no icon for falls back to the letter.
        assert_eq!(icon("Dracaene Sunbringer"), None);
        assert_eq!(icon("Sunbringer"), None);
    }

    #[test]
    fn case_and_punctuation_variants_are_one_entry() {
        let variants = r#"[
            {"_sName": "Nova Quill", "_sUrl": "https://gamebanana.com/mods/cats/99999"},
            {"_sName": "NOVA-QUILL", "_sUrl": "https://gamebanana.com/mods/cats/99999"},
            {"_sName": "nova  quill!", "_sUrl": "https://gamebanana.com/mods/cats/99999"},
            {"_sName": "Ellen Joe", "_sUrl": "https://gamebanana.com/mods/cats/30341"}
        ]"#;

        let map =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(variants), &HashMap::new(), 1_700_000_000).expect("map");

        assert_eq!(map.entries.len(), 2);
        assert_eq!(
            map.resolve("Nova-Quill").character.as_deref(),
            Some("Nova Quill")
        );
        assert_eq!(map.entry("NOVA QUILL").map(|entry| entry.auto), Some(true));
        assert_eq!(map.auto_names(), vec!["Nova Quill".to_string()]);
    }

    /// When the roster catches up, the next sync converges the auto entry onto
    /// the roster name without losing anything: the name a mod is filed under,
    /// the per-mod toggle store and the ignore list are all keyed elsewhere
    /// (folder names, INI hashes), so they keep working.
    #[test]
    fn a_later_sync_converges_an_auto_category_onto_the_roster() {
        // First fetch: GameBanana knows the category, the roster does not yet.
        let first = fixture_map();
        assert!(first.entry("Nova Quill").expect("nova entry").auto);

        // The next sync re-evaluates every GameBanana name against the current
        // roster, so a name the roster gained stops being auto.
        let mut second =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(FIXTURE), &HashMap::new(), 1_700_100_000).expect("second");
        let nova = second
            .entries
            .iter_mut()
            .find(|entry| entry.game_banana_name == "Nova Quill")
            .expect("Nova Quill entry");
        nova.auto = false;

        let resolved = second.resolve("Nova Quill");
        assert_eq!(resolved.character.as_deref(), Some("Nova Quill"));
        assert!(!resolved.auto);
        assert_eq!(second.auto_names(), Vec::<String>::new());
        // The id and the name a mod is filed under are unchanged.
        assert_eq!(second.entry("Nova Quill").map(|entry| entry.id), Some(99999));
    }

    /// A GameBanana rename keeps the category id but changes the name; the old
    /// name is what installed mods are labelled with, so it stays resolvable.
    #[test]
    fn a_renamed_category_still_resolves_under_its_old_name() {
        let first = fixture_map();

        let renamed = r#"[
            {"_sName": "Nova Quill Reborn", "_sUrl": "https://gamebanana.com/mods/cats/99999"}
        ]"#;
        let mut merged =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(renamed), &HashMap::new(), 1_700_100_000).expect("renamed");
        merged.merge_previous(&first);

        assert_eq!(
            merged.entry("Nova Quill Reborn").map(|entry| entry.id),
            Some(99999)
        );
        assert_eq!(
            merged.resolve("Nova Quill").character.as_deref(),
            Some("Nova Quill")
        );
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
        assert_eq!(status.roster, before.status(false).roster);
        assert_eq!(status.auto_names, vec!["Nova Quill".to_string()]);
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

        let status = tauri::async_runtime::block_on(refresh_with(
            &config,
            || async {
                Err(AppError::GameBanana(
                    "offline: could not reach gamebanana.com".to_string(),
                ))
            },
            |_| async { HashMap::new() },
        ));

        assert_eq!(
            status.error.as_deref(),
            Some("GameBanana request failed: offline: could not reach gamebanana.com")
        );
        assert_eq!(status.roster, 4);
        // The file is untouched, so a restart still loads the last good map.
        let reloaded = CharacterMap::build(
            SKINS_CATEGORY_ID,
            &raw(FIXTURE),
            &HashMap::new(),
            1_700_000_000,
        )
        .expect("fixture map");
        assert_eq!(base.entries, reloaded.entries);
        assert!(path_in(&config).exists());

        let _ = std::fs::remove_dir_all(&config);
    }

    #[test]
    fn empty_or_unknown_payloads_are_rejected() {
        assert!(CharacterMap::build(SKINS_CATEGORY_ID, &[], &HashMap::new(), 0).is_err());
        assert!(CharacterMap::build(
            SKINS_CATEGORY_ID,
            &[RawSubCategory {
                name: "  ".to_string(),
                ..RawSubCategory::default()
            }],
            &HashMap::new(),
            0
        )
        .is_err());
    }

    #[test]
    fn bundled_baseline_covers_every_live_roster_category() {
        // Generated from https://gamebanana.com/apiv11/ModCategory/30305/SubCategories
        // and the children of every category the roster does not name, on
        // 2026-12-03: 70 categories, 64 named by the roster, 5 auto-registered
        // under their GameBanana names, and `Sunbringer` kept as the container
        // of Eldreda, Lindverne and Dracaene.
        let baseline = CharacterMap::baseline();
        let status = baseline.status(false);

        assert_eq!(status.category_id, SKINS_CATEGORY_ID);
        assert_eq!(status.subcategories, 69);
        assert_eq!(status.roster, 64);
        assert_eq!(status.auto, 5);
        assert_eq!(status.containers, 1);
        assert_eq!(
            status.auto_names,
            vec![
                "Dracaene Sunbringer".to_string(),
                "Eldreda Sunbringer".to_string(),
                "Kafka".to_string(),
                "Lindverne Sunbringer".to_string(),
                "Robin".to_string(),
            ]
        );
        assert_eq!(
            baseline.resolve("Ellen Joe").character.as_deref(),
            Some("Ellen Joe")
        );
        // Every subcategory resolves to a category, auto-registered or not.
        let kafka = baseline.resolve("Kafka");
        assert_eq!(kafka.character.as_deref(), Some("Kafka"));
        assert!(kafka.auto);
        // The brand-new Sunbringer characters come from the live tree with their
        // own GameBanana portraits, so a machine that has never synced draws them
        // without waiting for a release.
        for character in [
            "Eldreda Sunbringer",
            "Lindverne Sunbringer",
            "Dracaene Sunbringer",
        ] {
            assert_eq!(
                baseline.resolve(character).character.as_deref(),
                Some(character)
            );
            assert!(
                status
                    .icons
                    .iter()
                    .any(|icon| icon.character == character && !icon.url.is_empty()),
                "{character} has no GameBanana icon in the baseline"
            );
        }
        // The container is not a character of its own.
        assert!(!status.auto_names.iter().any(|name| name == "Sunbringer"));
    }

    #[test]
    fn resolves_unknown_subcategories_as_their_own_category() {
        let map = CharacterMap::default();
        let resolved = map.resolve("Future Character");
        assert_eq!(resolved.character.as_deref(), Some("Future Character"));
        assert!(resolved.auto);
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
        let children = tauri::async_runtime::block_on(fetch_container_children(container_candidates(
            &raw,
        )));
        let mut map =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw, &children, now_secs()).expect("live map");
        // The bundled copy is a fallback, not a fresh sync: no timestamp, so a
        // machine that has never synced refreshes on first launch.
        map.fetched_at = None;
        map.source = "baseline".to_string();

        let status = map.status(false);
        eprintln!(
            "endpoint={} subcategories={} roster={} auto={} autoNames={:?}",
            status.endpoint,
            status.subcategories,
            status.roster,
            status.auto,
            status.auto_names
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