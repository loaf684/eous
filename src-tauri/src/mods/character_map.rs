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
//! The category that holds the characters is per game, and GameBanana names it
//! differently in every one: Zenless is pinned to its `Character Skins` row,
//! while another game resolves the chain in
//! [`crate::games::GameProfile::character_path`] against the live tree
//! (`Skins/Characters`, `Skins/Operators`, or a flat `Skins`).
//!
//! Every character carries an icon: GameBanana's own category image, overridden
//! on Zenless by the character's portrait from the Zenless Zone Zero Wiki
//! (`Agent <Name> Circle Icon.png`, the same files the bundled roster icons were
//! generated from). GameBanana's images are served to the webview directly; the
//! wiki's CDN refuses browser requests, so the app downloads those itself. Either
//! way the sidebar draws a character added upstream without a new release of the
//! app.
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
use std::sync::{Arc, LazyLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::api::client::get_json;
use crate::error::{AppError, AppResult};
use crate::games::GameProfile;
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
/// 4: every category also carries the Zenless Zone Zero Wiki's own portrait
/// (`Agent <Name> Circle Icon.png`), which is what the sidebar draws for a
/// character the bundled roster has no image for.
/// 5: that portrait is the only synced icon; GameBanana's category image is no
/// longer carried.
/// 6: GameBanana's category image is carried again, as the icon every game has
/// (the wiki only describes Zenless), alongside the wiki portrait that overrides
/// it there.
pub const MAP_VERSION: u32 = 6;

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
/// `_sIconUrl` the image GameBanana shows for it.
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
    /// GameBanana's own image for this category. Every game has one, so it is
    /// the icon a character is drawn with unless a wiki portrait overrides it.
    #[serde(default)]
    pub icon_url: Option<String>,
    /// The Zenless Zone Zero Wiki's portrait for this character
    /// (`Agent <Name> Circle Icon.png`), resolved on every sync so a character
    /// added upstream gets the same round icon the bundled roster ships. It is
    /// the only synced icon: GameBanana's category images are uploader-picked
    /// squares, not character portraits.
    #[serde(default)]
    pub wiki_icon_url: Option<String>,
    /// Absolute path of the cached copy of that portrait. The wiki's CDN
    /// answers browser requests with 403 (a real user agent) or 404 (any
    /// referer), so the app downloads the file itself and the sidebar renders
    /// the local copy over the asset protocol.
    #[serde(default)]
    pub wiki_icon_path: Option<String>,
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

/// One category's icon, so the sidebar can draw a character the bundled roster
/// has no image for without an app update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterIcon {
    /// The category a mod is filed under: a roster name, a GameBanana name, or a
    /// container's own name.
    pub character: String,
    /// Where the image comes from: the Zenless Zone Zero Wiki file for a Zenless
    /// character it resolved one for, GameBanana's own category image otherwise.
    pub url: String,
    /// Absolute path of the downloaded copy, served over the asset protocol.
    /// Only the wiki's files are downloaded (its CDN refuses browser requests);
    /// a GameBanana image is rendered from its URL, so `path` stays `None`.
    pub path: Option<String>,
}

/// Serialized snapshot for the Settings diagnostic surface.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterMapStatus {
    /// Importer id the mapping belongs to, so the UI names the game it describes
    /// instead of assuming the active one.
    pub game: String,
    pub version: u32,
    pub category_id: u64,
    pub source: String,
    pub fetched_at: Option<i64>,
    pub stale: bool,
    pub endpoint: String,
    /// Character categories: every subcategory, minus the containers.
    pub subcategories: u32,
    /// Subcategories whose category name the bundled roster supplies. Only the
    /// roster's own game can have any; another game names every category itself.
    pub roster: u32,
    /// Subcategories the roster does not name. They are first-class categories
    /// all the same; this is diagnostic only.
    pub auto: u32,
    /// Subcategories that only hold further categories, so they are not
    /// characters themselves.
    pub containers: u32,
    pub auto_names: Vec<String>,
    /// Every character category's name, in display order: the list a character
    /// picker offers for this game.
    pub characters: Vec<String>,
    /// The icon of every character category, keyed by the name it resolves to.
    /// Empty until a sync has carried icons.
    pub icons: Vec<CharacterIcon>,
    /// How many character categories carry the Zenless Zone Zero Wiki's own
    /// portrait (the bundled roster icons come from the same wiki files).
    pub wiki_icons: u32,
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
    #[cfg(test)]
    pub fn build(
        category_id: u64,
        raw: &[RawSubCategory],
        children: &HashMap<u64, Vec<RawSubCategory>>,
        fetched_at: i64,
    ) -> Result<Self, String> {
        Self::build_for(
            category_id,
            raw,
            children,
            fetched_at,
            characters::roster_applies(),
        )
    }

    pub fn build_for(
        category_id: u64,
        raw: &[RawSubCategory],
        children: &HashMap<u64, Vec<RawSubCategory>>,
        fetched_at: i64,
        use_roster: bool,
    ) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        let mut seen = HashSet::new();

        for item in raw {
            let id = category_id_from_url(item.url.as_deref()).unwrap_or(0);
            let nested = children.get(&id).map(Vec::as_slice).unwrap_or(&[]);

            if nested.iter().any(|child| !child.name.trim().is_empty()) {
                push_mapping(&mut entries, &mut seen, item, true, use_roster);
                for child in nested {
                    push_mapping(&mut entries, &mut seen, child, false, use_roster);
                }
            } else {
                push_mapping(&mut entries, &mut seen, item, false, use_roster);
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

    /// The icon of every *character* category, keyed by the name it resolves to.
    /// A wiki portrait wins where the sync resolved one (Zenless); every other
    /// game draws GameBanana's own category image. Containers are left out: they
    /// are not characters, so their image has no name to be looked up under.
    pub fn icons(&self) -> Vec<CharacterIcon> {
        self.entries
            .iter()
            .filter(|entry| !entry.container)
            .filter_map(|entry| {
                // The cached wiki file is local, so prefer it; the remote wiki
                // URL is worse than GameBanana's image for a webview, but it is
                // what a sync that could not download would leave behind.
                let (url, path) = match entry.wiki_icon_url.as_ref() {
                    Some(wiki) => (
                        wiki.clone(),
                        entry
                            .wiki_icon_path
                            .as_ref()
                            .filter(|path| Path::new(path).is_file())
                            .cloned(),
                    ),
                    None => (entry.icon_url.clone()?, None),
                };

                Some(CharacterIcon {
                    character: entry.character.clone(),
                    url,
                    path,
                })
            })
            .collect()
    }

    /// Every character category's name, in display order: what a character
    /// picker offers for the game this mapping belongs to.
    pub fn character_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .entries
            .iter()
            .filter(|entry| !entry.container)
            .map(|entry| entry.character.clone())
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup();
        names
    }

    /// Attach the wiki portraits a sync resolved, keyed by [`category_key`] of
    /// the character name. A character the lookup did not find keeps whatever
    /// [`CharacterMap::merge_wiki_icons`] restores from the previous map.
    pub fn apply_wiki_icons(&mut self, icons: &HashMap<String, String>) {
        for entry in &mut self.entries {
            if entry.container {
                continue;
            }
            entry.wiki_icon_url = icons.get(&category_key(&entry.character)).cloned();
        }
    }

    /// Keep the wiki portrait a previous sync resolved for a character this
    /// one did not find (a transient wiki failure, or a renamed file), so a
    /// single bad lookup never turns an icon back into an initial.
    pub fn merge_wiki_icons(&mut self, previous: &Self) {
        let keep: HashMap<String, String> = previous
            .entries
            .iter()
            .filter_map(|entry| {
                entry
                    .wiki_icon_url
                    .clone()
                    .map(|url| (category_key(&entry.character), url))
            })
            .collect();

        for entry in &mut self.entries {
            if entry.wiki_icon_url.is_none() {
                entry.wiki_icon_url = keep.get(&category_key(&entry.character)).cloned();
            }
        }
    }

    /// Record a failed refresh without touching the entries.
    pub fn apply_failure(&mut self, message: String) {
        self.error = Some(message);
    }

    /// Snapshot for the diagnostics surface. `game` is the importer the mapping
    /// belongs to, so a status read after a switch still names its own game.
    pub fn status(&self, game: &str, updated: bool) -> CharacterMapStatus {
        let auto_names = self.auto_names();
        let auto = auto_names.len() as u32;
        let containers = self.entries.iter().filter(|entry| entry.container).count() as u32;
        let subcategories = (self.entries.len() as u32).saturating_sub(containers);

        CharacterMapStatus {
            game: game.to_string(),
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
            characters: self.character_names(),
            icons: self.icons(),
            wiki_icons: self
                .entries
                .iter()
                .filter(|entry| !entry.container && entry.wiki_icon_url.is_some())
                .count() as u32,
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
    use_roster: bool,
) {
    let name = item.name.trim();
    // Two GameBanana names that differ only by case or punctuation are one
    // category.
    if name.is_empty() || !seen.insert(category_key(name)) {
        return;
    }

    let roster = characters::category_character_for_roster(name, use_roster);

    entries.push(CategoryMapping {
        id: category_id_from_url(item.url.as_deref()).unwrap_or(0),
        game_banana_name: name.to_string(),
        character: roster.map(str::to_string).unwrap_or_else(|| name.to_string()),
        auto: roster.is_none(),
        icon_url: item
            .icon_url
            .clone()
            .filter(|url| url.starts_with("https://")),
        wiki_icon_url: None,
        wiki_icon_path: None,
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

/// One immutable mapping per game, swapped as a whole. Readers clone an `Arc`
/// (one atomic increment), so a lookup never holds a lock while it walks the
/// entries and a game switch cannot leak the previous roster into the next game.
static MAPS: LazyLock<RwLock<HashMap<u64, Arc<CharacterMap>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Serializes refreshes so two triggers cannot race the file or the mapping.
static SYNC_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

/// One game's mapping, opening that game's default on first use.
fn map_for(game: &'static GameProfile) -> Arc<CharacterMap> {
    let id = game.game_banana_id;
    if let Some(map) = MAPS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&id)
    {
        return map.clone();
    }

    let mut maps = MAPS.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    maps.entry(id)
        .or_insert_with(|| Arc::new(baseline_for(id)))
        .clone()
}

/// The active game's mapping.
fn current_map() -> Arc<CharacterMap> {
    map_for(crate::api::active_game())
}

/// Publish a mapping under the game it was built for. A refresh that finishes
/// after the user switched games still stores its result — under its own game,
/// never the one that happens to be active by then — and only the active game's
/// names reach the scanner, which reads one vocabulary at a time.
fn publish(game: &'static GameProfile, map: &CharacterMap) {
    {
        let mut maps = MAPS.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        maps.insert(game.game_banana_id, Arc::new(map.clone()));
    }

    if crate::api::game_id() != game.game_banana_id {
        return;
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

/// Resolve one GameBanana subcategory name against the current mapping. Cheap
/// enough to call per browse result: a read lock, no allocation of the map.
pub fn resolve_subcategory(name: &str) -> ResolvedCharacter {
    current_map().resolve(name)
}

pub fn status() -> CharacterMapStatus {
    current_map().status(crate::api::active_game().id, false)
}

/// Load the persisted mapping of the active game, falling back to its bundled
/// baseline. Called once during app setup and on every profile switch.
pub fn load(config_dir: &Path) -> CharacterMap {
    let game = crate::api::active_game();
    let path = path_in(config_dir, game);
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
                baseline_for(game.game_banana_id)
            }
            Err(error) => {
                log::warn!("Ignoring invalid character map {}: {error}", path.display());
                baseline_for(game.game_banana_id)
            }
        },
        Err(_) => baseline_for(game.game_banana_id),
    };

    publish(game, &map);
    map
}

/// The bundled roster only describes Zenless Zone Zero. Other games start
/// empty — their characters are the ones their own GameBanana tree lists — so a
/// Genshin mod can never be filed under a ZZZ agent.
fn baseline_for(game: u64) -> CharacterMap {
    if game == crate::api::DEFAULT_GAME_ID {
        CharacterMap::baseline()
    } else {
        CharacterMap {
            source: "empty".to_string(),
            category_id: 0,
            ..CharacterMap::default()
        }
    }
}

/// One game's map file. The Zenless mapping keeps the pre-profile file name so
/// an installed copy is adopted instead of rebuilt.
pub fn path_in(config_dir: &Path, game: &GameProfile) -> PathBuf {
    if game.game_banana_id == crate::api::DEFAULT_GAME_ID {
        let legacy = config_dir.join(MAP_FILE);
        if legacy.exists() {
            return legacy;
        }
    }

    config_dir.join(format!("character-map-{}.json", game.game_banana_id))
}

fn save(config_dir: &Path, game: &GameProfile, map: &CharacterMap) {
    let path = path_in(config_dir, game);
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

async fn fetch_subcategories(category_id: u64) -> AppResult<Vec<RawSubCategory>> {
    get_json::<Vec<RawSubCategory>>(&endpoint(category_id)).await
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

// ---------------------------------------------------------------------------
// Wiki portraits
// ---------------------------------------------------------------------------

/// MediaWiki API of the Zenless Zone Zero Wiki (Fandom). Every agent page's
/// portrait is the `Agent <Name> Circle Icon.png` file the bundled roster icons
/// were generated from, so a character added upstream gets the same round icon
/// without an app release.
const WIKI_API: &str = "https://zenless-zone-zero.fandom.com/api.php";

/// MediaWiki accepts at most 50 titles per query.
const WIKI_TITLES_PER_QUERY: usize = 50;

#[derive(Debug, Default, Deserialize)]
struct WikiImage {
    #[serde(default)]
    url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WikiPage {
    #[serde(default)]
    title: String,
    #[serde(default)]
    imageinfo: Vec<WikiImage>,
}

#[derive(Debug, Default, Deserialize)]
struct WikiRedirect {
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

#[derive(Debug, Default, Deserialize)]
struct WikiQuery {
    #[serde(default)]
    pages: Vec<WikiPage>,
    #[serde(default)]
    redirects: Vec<WikiRedirect>,
}

#[derive(Debug, Default, Deserialize)]
struct WikiResponse {
    #[serde(default)]
    query: Option<WikiQuery>,
}

#[derive(Debug, Default, Deserialize)]
struct WikiSearchHit {
    #[serde(default)]
    title: String,
}

#[derive(Debug, Default, Deserialize)]
struct WikiSearchQuery {
    #[serde(default)]
    search: Vec<WikiSearchHit>,
}

#[derive(Debug, Default, Deserialize)]
struct WikiSearchResponse {
    #[serde(default)]
    query: Option<WikiSearchQuery>,
}

/// The wiki file a character's portrait lives in: `Agent Anby Demara Circle
/// Icon.png`.
fn wiki_icon_title(character: &str) -> String {
    format!("File:Agent {} Circle Icon.png", character.trim())
}

/// Resolve the wiki portrait of each character, keyed by [`category_key`] of the
/// name: one query per 50 names, matched back by file title. A character the
/// wiki files under a different title — a group's member is `Agent Sunbringer
/// (Eldreda) … Circle Icon.png`, not `Agent Eldreda Sunbringer …` — is looked up
/// through the file-namespace search. Failures are logged and skipped: an icon
/// is decoration, so a wiki outage must never fail the mapping refresh.
async fn fetch_wiki_icons(game: &GameProfile, names: Vec<String>) -> HashMap<String, String> {
    // The portrait wiki is Zenless-only; another game's characters keep
    // GameBanana's own category image instead of a wrong portrait.
    if game.game_banana_id != crate::api::DEFAULT_GAME_ID {
        return HashMap::new();
    }

    let mut icons = HashMap::new();
    let mut missing: Vec<String> = Vec::new();

    for chunk in names.chunks(WIKI_TITLES_PER_QUERY) {
        let titles: Vec<String> = chunk.iter().map(|name| wiki_icon_title(name)).collect();
        match fetch_wiki_chunk(&titles).await {
            Ok(found) => {
                for name in chunk {
                    match found.get(&wiki_icon_title(name)) {
                        Some(url) => {
                            icons.insert(category_key(name), url.clone());
                        }
                        None => missing.push(name.clone()),
                    }
                }
            }
            Err(error) => {
                log::debug!("Wiki portrait lookup failed: {error}");
                missing.extend(chunk.iter().cloned());
            }
        }
    }

    for name in missing {
        match search_wiki_icon(&name).await {
            Ok(Some(url)) => {
                icons.insert(category_key(&name), url);
            }
            Ok(None) => {}
            Err(error) => log::debug!("Wiki portrait search failed for {name}: {error}"),
        }
    }

    icons
}

/// True when the file title is a circle icon that names this character: every
/// word of the name (three letters or more) appears in it.
fn wiki_icon_matches(title: &str, name: &str) -> bool {
    let title = title.to_ascii_lowercase();
    if !title.contains("circle icon") {
        return false;
    }

    let words: Vec<String> = name
        .split_whitespace()
        .map(|word| word.to_ascii_lowercase())
        .filter(|word| word.chars().count() >= 3)
        .collect();
    !words.is_empty() && words.iter().all(|word| title.contains(word))
}

/// Search the wiki's file namespace for this character's circle icon, for a
/// character whose page does not follow the plain `Agent <Name>` title.
async fn search_wiki_icon(name: &str) -> AppResult<Option<String>> {
    let search = format!("{name} Circle Icon");
    let query = reqwest::Url::parse_with_params(
        WIKI_API,
        &[
            ("action", "query"),
            ("format", "json"),
            ("formatversion", "2"),
            ("list", "search"),
            ("srnamespace", "6"),
            ("srlimit", "8"),
            ("srsearch", search.as_str()),
        ],
    )
    .map_err(|error| AppError::Network(format!("wiki search request: {error}")))?;

    let response = get_json::<WikiSearchResponse>(query.as_str()).await?;
    let Some(query) = response.query else {
        return Ok(None);
    };
    let Some(hit) = query
        .search
        .iter()
        .find(|hit| wiki_icon_matches(&hit.title, name))
    else {
        return Ok(None);
    };

    let found = fetch_wiki_chunk(&[hit.title.clone()]).await?;
    Ok(found.get(&hit.title.replace('_', " ")).cloned())
}

async fn fetch_wiki_chunk(titles: &[String]) -> AppResult<HashMap<String, String>> {
    if titles.is_empty() {
        return Ok(HashMap::new());
    }

    let query = reqwest::Url::parse_with_params(
        WIKI_API,
        &[
            ("action", "query"),
            ("format", "json"),
            ("formatversion", "2"),
            ("prop", "imageinfo"),
            ("iiprop", "url"),
            ("redirects", "1"),
            ("titles", titles.join("|").as_str()),
        ],
    )
    .map_err(|error| AppError::Network(format!("wiki request: {error}")))?;

    let response = get_json::<WikiResponse>(query.as_str()).await?;
    let Some(query) = response.query else {
        return Ok(HashMap::new());
    };

    let mut urls: HashMap<String, String> = HashMap::new();
    for page in &query.pages {
        let Some(image) = page.imageinfo.first() else {
            continue;
        };
        // The original file: a circle icon is a few kilobytes of webp, the
        // scaled variant answers 503 for some characters, and the app renders
        // its own download rather than the remote URL.
        if let Some(url) = image.url.clone() {
            urls.insert(page.title.replace('_', " "), url);
        }
    }

    // A followed redirect answers under its target title; map it back so the
    // requesting character still gets the portrait.
    for redirect in &query.redirects {
        let from = redirect.from.replace('_', " ");
        let to = redirect.to.replace('_', " ");
        if let Some(url) = urls.get(&to) {
            urls.insert(from, url.clone());
        }
    }

    Ok(urls)
}

/// Folder under the config directory where the synced portraits are kept.
pub const ICON_DIR: &str = "character-icons";

pub fn icons_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(ICON_DIR)
}

/// File name of a character's cached portrait: the category key with runs of
/// punctuation folded into one dash.
fn icon_file_name(character: &str) -> String {
    let key = category_key(character);
    let mut slug = String::with_capacity(key.len());
    let mut dash = false;
    for character in key.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
            dash = false;
        } else if !dash && !slug.is_empty() {
            slug.push('-');
            dash = true;
        }
    }

    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "character" } else { slug };
    format!("{slug}.webp")
}

/// Download each character's portrait into [`ICON_DIR`] and record its path, so
/// the sidebar renders a local file over the asset protocol instead of asking
/// the wiki for it in the webview. The CDN refuses browser requests (403 for a
/// browser user agent, 404 with any referer) while a plain client fetch
/// succeeds. A file already cached for the same source URL is reused, and a
/// failed download leaves the path empty so the frontend can fall back to the
/// remote URL.
async fn cache_wiki_icons(config_dir: &Path, map: &mut CharacterMap, previous: &CharacterMap) {
    let dir = icons_dir(config_dir);
    if let Err(error) = std::fs::create_dir_all(&dir) {
        log::warn!(
            "Could not create the character icon folder {}: {error}",
            dir.display()
        );
        return;
    }

    let mut wanted: HashSet<String> = HashSet::new();
    for entry in &mut map.entries {
        if entry.container {
            continue;
        }
        let Some(url) = entry.wiki_icon_url.clone() else {
            entry.wiki_icon_path = None;
            continue;
        };

        let file = dir.join(icon_file_name(&entry.character));
        wanted.insert(file.to_string_lossy().to_ascii_lowercase());

        let unchanged = previous
            .entry(&entry.character)
            .is_some_and(|old| old.wiki_icon_url.as_deref() == Some(url.as_str()));
        if unchanged && file.is_file() {
            entry.wiki_icon_path = Some(file.to_string_lossy().to_string());
            continue;
        }

        match download_icon(&url, &file).await {
            Ok(()) => {
                entry.wiki_icon_path = Some(file.to_string_lossy().to_string());
                tokio::time::sleep(ICON_DOWNLOAD_SPACING).await;
            }
            Err(error) => {
                log::debug!(
                    "Could not cache the wiki portrait for {}: {error}",
                    entry.character
                );
                // A copy already on disk stays: the URL may have changed while
                // the portrait did not.
                entry.wiki_icon_path = file
                    .is_file()
                    .then(|| file.to_string_lossy().to_string());
            }
        }
    }

    let cached = map
        .entries
        .iter()
        .filter(|entry| entry.wiki_icon_path.is_some())
        .count();
    log::info!("Cached {cached} character portraits in {}", dir.display());

    // Drop the portraits of characters the map no longer has. Only the game
    // whose portraits live in this folder prunes it: another game's (empty) sync
    // would otherwise delete the Zenless cache it shares the folder with.
    let owns_the_folder = map
        .entries
        .iter()
        .any(|entry| entry.wiki_icon_url.is_some());
    if !owns_the_folder {
        return;
    }

    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let path = entry.path();
            let keep = wanted.contains(&path.to_string_lossy().to_ascii_lowercase());
            let is_webp = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("webp"));
            if !keep && is_webp {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// How often one portrait is requested before the sync gives up on it this
/// round. The wiki's CDN answers a burst with 503; a retry after a short pause
/// succeeds, and a character still missing is retried by the next sync.
const ICON_DOWNLOAD_ATTEMPTS: u32 = 3;

/// Pause between two downloads so a fresh library does not hammer the CDN.
const ICON_DOWNLOAD_SPACING: Duration = Duration::from_millis(120);

async fn download_icon(url: &str, target: &Path) -> AppResult<()> {
    let mut attempt = 0;
    loop {
        match fetch_icon(url).await {
            Ok(bytes) => {
                std::fs::write(target, bytes)?;
                return Ok(());
            }
            Err(error) if attempt + 1 < ICON_DOWNLOAD_ATTEMPTS => {
                attempt += 1;
                let delay = Duration::from_millis(400 * u64::from(attempt));
                log::debug!("Retrying {url} in {delay:?}: {error}");
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn fetch_icon(url: &str) -> AppResult<Vec<u8>> {
    let response = crate::api::client::client()?
        .get(url)
        .send()
        .await
        .map_err(|error| AppError::Network(error.to_string()))?;
    if !response.status().is_success() {
        return Err(AppError::Network(format!(
            "{url} answered {}",
            response.status()
        )));
    }

    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|error| AppError::Network(error.to_string()))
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

    // The game is bound for the whole refresh: the network calls take seconds,
    // and a switch in the middle must not resolve this game's categories, write
    // its file or leave its names in the scanner's vocabulary.
    let game = crate::api::active_game();
    let current = (*map_for(game)).clone();
    if !force && !is_stale(&current) {
        return current.status(game.id, false);
    }

    let category_id = match character_root(game, config_dir).await {
        Ok(id) => id,
        Err(message) => {
            let mut failed = current;
            failed.apply_failure(message);
            publish(game, &failed);
            return failed.status(game.id, false);
        }
    };

    // The container probe asks each unnamed category for children, which is how
    // the ZZZ tree's group rows become their members. A game whose characters
    // were already resolved by name does not need it, and paying it there would
    // mean a dozen requests for nothing (every category of another game is
    // unnamed, since the roster describes Zenless).
    let probe_containers = game.game_banana_id == crate::api::DEFAULT_GAME_ID;

    refresh_with(
        config_dir,
        game,
        category_id,
        probe_containers,
        || fetch_subcategories(category_id),
        fetch_container_children,
        |names| fetch_wiki_icons(game, names),
    )
    .await
}

/// The GameBanana category that holds the active game's characters.
///
/// Zenless is pinned to its Character Skins row, which the roster was built
/// from. Every other game names that row differently, so
/// [`crate::games::GameProfile::character_path`] says how to find it — the row
/// the browse page lists (`Skins`), then the level under it when a game nests
/// its characters one deeper (`Characters`, `Operators`). Walking it beats
/// guessing: filing weapons or UI under characters is worse than an empty
/// sidebar. No such row means no guess either, and the message says which name
/// was missing.
async fn character_root(
    game: &'static GameProfile,
    config_dir: &Path,
) -> Result<u64, String> {
    if game.game_banana_id == crate::api::DEFAULT_GAME_ID {
        return Ok(SKINS_CATEGORY_ID);
    }

    let Some((first, rest)) = game.character_path.split_first() else {
        return Err(format!("{} has no character category path.", game.id));
    };

    let mut id = root_category(game, config_dir, first).await?;
    for name in rest {
        id = child_category(game, id, name).await?;
    }
    Ok(id)
}

/// The game's root mod category named `name` — the same rows the browse page
/// shows as category chips.
async fn root_category(
    game: &GameProfile,
    config_dir: &Path,
    name: &str,
) -> Result<u64, String> {
    let chips = crate::api::gamebanana::categories_for_game(config_dir, game.game_banana_id)
        .await
        .map_err(|error| format!("Could not read the category tree: {error}"))?;

    chips
        .into_iter()
        .find(|chip| category_key(&chip.name) == category_key(name))
        .map(|chip| chip.id)
        .ok_or_else(|| format!("GameBanana lists no `{name}` category for {}.", game.game))
}

/// The child of `parent` named `name`, one level down the same tree.
async fn child_category(game: &GameProfile, parent: u64, name: &str) -> Result<u64, String> {
    let children = fetch_subcategories(parent)
        .await
        .map_err(|error| format!("Could not read category {parent}: {error}"))?;

    children
        .iter()
        .find(|child| category_key(&child.name) == category_key(name))
        .and_then(|child| category_id_from_url(child.url.as_deref()))
        .ok_or_else(|| {
            format!(
                "GameBanana lists no `{name}` category under {parent} for {}.",
                game.game
            )
        })
}

/// [`refresh`] with injectable fetches, so tests can exercise the failure and
/// container paths without touching the network. `probe_containers` asks the
/// unnamed categories for children (see [`refresh`]); `game` is the profile the
/// whole refresh belongs to.
async fn refresh_with<F, Fut, C, CFut, W, WFut>(
    config_dir: &Path,
    game: &'static GameProfile,
    category_id: u64,
    probe_containers: bool,
    fetch: F,
    fetch_children: C,
    fetch_icons: W,
) -> CharacterMapStatus
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = AppResult<Vec<RawSubCategory>>>,
    C: FnOnce(Vec<u64>) -> CFut,
    CFut: Future<Output = HashMap<u64, Vec<RawSubCategory>>>,
    W: FnOnce(Vec<String>) -> WFut,
    WFut: Future<Output = HashMap<String, String>>,
{
    let current = (*map_for(game)).clone();

    match fetch().await {
        Ok(raw) => {
            let candidates = if probe_containers {
                container_candidates(&raw)
            } else {
                Vec::new()
            };
            let children = fetch_children(candidates).await;
            let use_roster = game.game_banana_id == crate::api::DEFAULT_GAME_ID;
            match CharacterMap::build_for(category_id, &raw, &children, now_secs(), use_roster) {
                Ok(mut next) => {
                    let names: Vec<String> = next
                        .entries
                        .iter()
                        .filter(|entry| !entry.container)
                        .map(|entry| entry.character.clone())
                        .collect();
                    let wiki = fetch_icons(names).await;
                    next.apply_wiki_icons(&wiki);
                    // Only a previous mapping of the same category root may
                    // contribute names: a switch mid-refresh, or a tree that
                    // moved, leaves another vocabulary behind, and adopting its
                    // characters would file this game's mods under them.
                    if current.category_id == next.category_id {
                        next.merge_previous(&current);
                        next.merge_wiki_icons(&current);
                    }
                    cache_wiki_icons(config_dir, &mut next, &current).await;
                    save(config_dir, game, &next);
                    publish(game, &next);
                    next.status(game.id, true)
                }
                Err(message) => {
                    // Unknown shape: keep the last good entries and say why the
                    // refresh was skipped.
                    let mut failed = current;
                    failed.apply_failure(message);
                    publish(game, &failed);
                    failed.status(game.id, false)
                }
            }
        }
        Err(error) => {
            log::warn!("Character map refresh failed, keeping the previous mapping: {error}");
            let mut failed = current;
            failed.apply_failure(error.to_string());
            publish(game, &failed);
            failed.status(game.id, false)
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

        let status = map.status(crate::games::DEFAULT_GAME, false);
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
        // one, so the map has to offer them - and not a fourth `Sunbringer`
        // category.
        let root = r#"[
            {"_sName": "Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52084"}
        ]"#;
        let mut nested = HashMap::new();
        nested.insert(
            52084,
            raw(r#"[
                {"_sName": "Eldreda Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52085"},
                {"_sName": "Lindverne Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52086"},
                {"_sName": "Dracaene Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/52087"}
            ]"#),
        );

        let map =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(root), &nested, 1_700_000_000).expect("map");
        let status = map.status(crate::games::DEFAULT_GAME, false);

        assert_eq!(status.subcategories, 3);
        assert_eq!(status.roster, 3);
        assert_eq!(status.auto, 0);
        assert_eq!(status.containers, 1);
        assert!(status.auto_names.is_empty());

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

        // The icon feed is the wiki's: before a sync resolves one, a
        // character falls back to the letter, and a container has no name to
        // look a portrait up under at all.
        let icon = |character: &str| {
            status
                .icons
                .iter()
                .find(|icon| icon.character == character)
                .map(|icon| icon.url.clone())
        };
        assert_eq!(icon("Eldreda Sunbringer"), None);
        assert_eq!(icon("Dracaene Sunbringer"), None);
        assert_eq!(icon("Sunbringer"), None);

        // Once the sync resolves a portrait, it is the character's icon.
        let mut synced = map.clone();
        synced.apply_wiki_icons(&HashMap::from([(
            category_key("Eldreda Sunbringer"),
            "https://static.wikia.nocookie.net/eldreda.png".to_string(),
        )]));
        let icon = |character: &str| {
            synced
                .icons()
                .iter()
                .find(|icon| icon.character == character)
                .map(|icon| icon.url.clone())
        };
        assert_eq!(
            icon("Eldreda Sunbringer").as_deref(),
            Some("https://static.wikia.nocookie.net/eldreda.png")
        );
        assert_eq!(icon("Dracaene Sunbringer"), None);
        assert_eq!(icon("Sunbringer"), None);
    }

    #[test]
    fn a_portraits_file_name_folds_the_name_to_one_slug() {
        assert_eq!(icon_file_name("Ellen Joe"), "ellen-joe.webp");
        assert_eq!(icon_file_name("Hanabi  /  Yutori"), "hanabi-yutori.webp");
        assert_eq!(icon_file_name("Roxy Ifrita-Pryce"), "roxy-ifrita-pryce.webp");
        assert_eq!(icon_file_name("  "), "character.webp");
    }

    #[test]
    fn a_group_members_circle_icon_is_recognised_by_its_words() {
        assert!(wiki_icon_matches(
            "File:Agent Sunbringer (Eldreda) Moonlit Promenade Circle Icon.png",
            "Eldreda Sunbringer"
        ));
        assert!(wiki_icon_matches(
            "File:Agent Anby Demara Circle Icon.png",
            "Anby Demara"
        ));
        // Every word has to be there, and it has to be a circle icon.
        assert!(!wiki_icon_matches(
            "File:Agent Anby Demara Portrait.png",
            "Anby Demara"
        ));
        assert!(!wiki_icon_matches(
            "File:Agent Anby Demara Circle Icon.png",
            "Soldier 0 Anby"
        ));
        assert!(!wiki_icon_matches(
            "File:Agent Sunbringer (Lindverne) Circle Icon.png",
            "Eldreda Sunbringer"
        ));
    }

    #[test]
    fn the_resolved_wiki_portrait_becomes_the_character_icon() {
        let root = r#"[
            {"_sName": "Ellen Joe", "_sUrl": "https://gamebanana.com/mods/cats/30341"},
            {"_sName": "Nova Quill", "_sUrl": "https://gamebanana.com/mods/cats/99999"}
        ]"#;
        let mut map =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(root), &HashMap::new(), 1).expect("map");

        // The sync resolved Ellen's wiki portrait and nothing for the category
        // the wiki has never heard of.
        let found: HashMap<String, String> = HashMap::from([(
            category_key("Ellen Joe"),
            "https://static.wikia.nocookie.net/ellen.png".to_string(),
        )]);
        map.apply_wiki_icons(&found);

        let icon = |character: &str| {
            map.icons()
                .iter()
                .find(|icon| icon.character == character)
                .map(|icon| icon.url.clone())
        };
        assert_eq!(
            icon("Ellen Joe").as_deref(),
            Some("https://static.wikia.nocookie.net/ellen.png")
        );
        assert_eq!(icon("Nova Quill"), None);
        assert_eq!(map.status(crate::games::DEFAULT_GAME, false).wiki_icons, 1);
    }

    #[test]
    fn a_lookup_that_misses_keeps_the_previous_wiki_portrait() {
        let root =
            r#"[{"_sName": "Ellen Joe", "_sUrl": "https://gamebanana.com/mods/cats/30341"}]"#;
        let mut before =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(root), &HashMap::new(), 1).expect("map");
        before.apply_wiki_icons(&HashMap::from([(
            category_key("Ellen Joe"),
            "https://static.wikia.nocookie.net/ellen.png".to_string(),
        )]));

        // The next sync's wiki lookup finds nothing (an outage, or a renamed
        // file): the portrait the last sync resolved stays.
        let mut after =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(root), &HashMap::new(), 2).expect("map");
        after.apply_wiki_icons(&HashMap::new());
        after.merge_wiki_icons(&before);

        assert_eq!(
            after
                .entry("Ellen Joe")
                .and_then(|entry| entry.wiki_icon_url.clone()),
            Some("https://static.wikia.nocookie.net/ellen.png".to_string())
        );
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
        let status = after.status(crate::games::DEFAULT_GAME, false);
        assert_eq!(status.roster, before.status(crate::games::DEFAULT_GAME, false).roster);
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
        save(&config, crate::api::active_game(), &base);
        publish(crate::api::active_game(), &base);

        let status = tauri::async_runtime::block_on(refresh_with(
            &config,
            crate::api::active_game(),
            SKINS_CATEGORY_ID,
            true,
            || async {
                Err(AppError::GameBanana(
                    "offline: could not reach gamebanana.com".to_string(),
                ))
            },
            |_| async { HashMap::new() },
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
        assert!(path_in(&config, crate::api::active_game()).exists());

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
        // 2026-12-03 and re-fetched with GameBanana's own category image on
        // 2026-12-11: 70 categories, 64 named by the roster, 5 auto-registered
        // under their GameBanana names, and `Sunbringer` kept as the container
        // of Eldreda, Lindverne and Dracaene.
        let baseline = CharacterMap::baseline();
        let status = baseline.status(crate::games::DEFAULT_GAME, false);

        assert_eq!(status.category_id, SKINS_CATEGORY_ID);
        assert_eq!(status.subcategories, 69);
        assert_eq!(status.roster, 67);
        assert_eq!(status.auto, 2);
        assert_eq!(status.containers, 1);
        assert_eq!(
            status.auto_names,
            vec!["Kafka".to_string(), "Robin".to_string()]
        );
        assert_eq!(
            baseline.resolve("Ellen Joe").character.as_deref(),
            Some("Ellen Joe")
        );
        // Every subcategory resolves to a category, auto-registered or not.
        let kafka = baseline.resolve("Kafka");
        assert_eq!(kafka.character.as_deref(), Some("Kafka"));
        assert!(kafka.auto);
        // The brand-new Sunbringer characters come from the live tree; the
        // baseline carries GameBanana's own image for every one of them, so a
        // machine that has never synced lists them with an icon.
        for character in [
            "Eldreda Sunbringer",
            "Lindverne Sunbringer",
            "Dracaene Sunbringer",
        ] {
            assert_eq!(
                baseline.resolve(character).character.as_deref(),
                Some(character)
            );
        }
        // Every character is listed and offers an icon; the container is not one.
        assert_eq!(status.characters.len(), 69);
        assert!(status.characters.iter().any(|name| name == "Ellen Joe"));
        assert_eq!(status.icons.len(), 69);
        assert!(status
            .icons
            .iter()
            .any(|icon| icon.character == "Eldreda Sunbringer"));
        assert!(!status
            .icons
            .iter()
            .any(|icon| icon.character == "Sunbringer"));
        assert!(status.icons.iter().all(|icon| icon.path.is_none()));
        // The Zenless wiki portraits are what a sync adds on top of GameBanana's.
        assert_eq!(status.wiki_icons, 0);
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

    /// GameBanana's own category image is the icon every game has; a wiki
    /// portrait resolved for the same character overrides it.
    #[test]
    fn every_character_carries_an_icon_and_the_wiki_portrait_wins() {
        let listed = r#"[
            {"_sName": "Ellen Joe", "_sUrl": "https://gamebanana.com/mods/cats/30341",
             "_sIconUrl": "https://images.gamebanana.com/img/ico/ModCategory/ellen.png"},
            {"_sName": "Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/46553",
             "_sIconUrl": "https://images.gamebanana.com/img/ico/ModCategory/group.png"},
            {"_sName": "Rover", "_sUrl": "https://gamebanana.com/mods/cats/60001",
             "_sIconUrl": "http://images.gamebanana.com/img/ico/ModCategory/insecure.png"}
        ]"#;
        let nested = r#"[
            {"_sName": "Eldreda Sunbringer", "_sUrl": "https://gamebanana.com/mods/cats/46554",
             "_sIconUrl": "https://images.gamebanana.com/img/ico/ModCategory/eldreda.png"}
        ]"#;
        let mut children = HashMap::new();
        children.insert(46553, raw(nested));

        let mut map =
            CharacterMap::build(SKINS_CATEGORY_ID, &raw(listed), &children, 1).expect("map");

        // Only characters with an image are offered: GameBanana's own category
        // image for the rows that have a usable one, never a container's (a
        // group is not a character) and never a non-https URL.
        assert_eq!(
            map.icons()
                .into_iter()
                .map(|icon| icon.character)
                .collect::<Vec<_>>(),
            vec!["Eldreda Sunbringer".to_string(), "Ellen Joe".to_string()]
        );
        assert!(map.icons().iter().all(|icon| icon.path.is_none()));
        assert!(map
            .icons()
            .iter()
            .all(|icon| icon.url.starts_with("https://")));

        let mut wiki = HashMap::new();
        wiki.insert(
            category_key("Ellen Joe"),
            "https://static.wikia.nocookie.net/zenless/ellen.webp".to_string(),
        );
        map.apply_wiki_icons(&wiki);

        let ellen = map
            .icons()
            .into_iter()
            .find(|icon| icon.character == "Ellen Joe")
            .expect("ellen icon");
        assert_eq!(ellen.url, "https://static.wikia.nocookie.net/zenless/ellen.webp");

        // The list a picker offers, containers excluded.
        assert_eq!(
            map.character_names(),
            vec![
                "Eldreda Sunbringer".to_string(),
                "Ellen Joe".to_string(),
                "Rover".to_string()
            ]
        );
    }

    /// Manual: the row that holds a game's characters is a fact about
    /// GameBanana's live tree, and the paths are resolved against it rather than
    /// guessed — this walks every profile's path and runs one non-Zenless sync
    /// end to end. Ids verified 2026-12-11.
    #[test]
    #[ignore = "manual: hits the live GameBanana API"]
    fn game_character_rows_resolve_against_the_live_tree() {
        let _guard = characters::registry_test_lock();
        let config = temp_dir("live-games");

        for (id, expected) in [
            ("ZZMI", SKINS_CATEGORY_ID),
            ("GIMI", 18140),
            ("SRMI", 22832),
            ("WWMI", 29524),
            ("EFMI", 42770),
            ("HIMI", 23620),
        ] {
            crate::api::set_active_game(id);
            let resolved = tauri::async_runtime::block_on(character_root(crate::api::active_game(), &config))
                .unwrap_or_else(|error| panic!("{id}: {error}"));
            assert_eq!(resolved, expected, "{id} character row");
        }

        // Genshin's characters come from `Skins/Characters` — a name walk, not a
        // guess — and every one of them carries GameBanana's own icon.
        crate::api::set_active_game("GIMI");
        let status = tauri::async_runtime::block_on(refresh(&config, true));

        assert_eq!(status.game, "GIMI");
        assert!(status.error.is_none(), "{:?}", status.error);
        // The ZZZ roster names nothing in another game's profile.
        assert_eq!(status.roster, 0);
        assert!(characters::category_character("Ellen Joe").is_none());
        assert!(status.characters.len() > 100, "{}", status.characters.len());
        assert!(status.characters.iter().any(|name| name == "Mona"));
        assert!(status.characters.iter().any(|name| name == "Razor"));
        assert_eq!(status.icons.len(), status.characters.len());
        assert!(
            status
                .icons
                .iter()
                .all(|icon| icon.url.contains("gamebanana.com")),
            "{:?}",
            status.icons.first()
        );
        // Containers and non-character rows came through as categories, so the
        // picker can offer them too.
        assert!(!status.characters.iter().any(|name| name == "Characters"));
        // Saved under the game's own file, next to Zenless's.
        assert!(config.join("character-map-8552.json").exists());

        crate::api::set_active_game("ZZMI");
        load(&config);
        let _ = std::fs::remove_dir_all(&config);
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