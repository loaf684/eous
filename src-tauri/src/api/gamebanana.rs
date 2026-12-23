use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::api::cache;
use crate::api::client::{encode, get_json};
use crate::api::model::{
    to_detail, BrowsePage, BrowseParams, CategoryChip, GameIcon, ModDetail, ModSummary, NsfwLevel,
    RawDetail, RawGamePage, RawGameProfile, RawPage, RawRecord, UpdateCheckResult, UpdateInfo,
};
use crate::api::game_id;
use crate::error::{AppError, AppResult};
use crate::games;
use crate::mods::{metadata, scanner};

const BASE: &str = "https://gamebanana.com/apiv11";

/// Mods per request. `Mod/Index` accepts `_nPerpage`, the other endpoints use a
/// fixed 15, so this is only a request hint.
const PAGE_SIZE: u32 = 30;

/// How many server pages a single request may walk when a filter can only be
/// applied client-side (character / category name). Keeps a filtered page from
/// turning into an API crawl.
const LOOKAHEAD_PAGES: u32 = 8;

const BROWSE_TTL: Duration = Duration::from_secs(30 * 60);
const DETAIL_TTL: Duration = Duration::from_secs(2 * 60 * 60);
const CATEGORY_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const GAME_ICON_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const UPDATE_TTL: Duration = Duration::from_secs(30 * 60);

/// Cap on update checks per run so a large library cannot hammer the API.
const MAX_UPDATE_CHECKS: usize = 25;

/// Sorting options GameBanana exposes.
///
/// `Mod/Index` accepts the `Generic_*` aliases advertised by
/// `/Mod/ListFilterConfig` (most liked / viewed / downloaded, oldest, A-Z), so
/// those sort server-side across the whole catalogue. `trending` and `updated`
/// come from the game subfeed, whose `_sSort` only knows `default`/`updated`;
/// `default` is GameBanana's engagement-ordered feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Newest,
    Trending,
    Updated,
    Oldest,
    MostLiked,
    MostViewed,
    MostDownloaded,
    NameAsc,
    NameDesc,
}

impl Sort {
    fn parse(value: Option<&str>) -> Self {
        match value.unwrap_or("newest").to_ascii_lowercase().as_str() {
            "trending" | "popular" => Sort::Trending,
            "updated" => Sort::Updated,
            "oldest" => Sort::Oldest,
            "likes" | "most-liked" => Sort::MostLiked,
            "views" | "most-viewed" => Sort::MostViewed,
            "downloads" | "most-downloaded" => Sort::MostDownloaded,
            "name" | "a-z" => Sort::NameAsc,
            "name-desc" | "z-a" => Sort::NameDesc,
            _ => Sort::Newest,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Sort::Newest => "newest",
            Sort::Trending => "trending",
            Sort::Updated => "updated",
            Sort::Oldest => "oldest",
            Sort::MostLiked => "likes",
            Sort::MostViewed => "views",
            Sort::MostDownloaded => "downloads",
            Sort::NameAsc => "name",
            Sort::NameDesc => "name-desc",
        }
    }

    fn uses_subfeed(self) -> bool {
        matches!(self, Sort::Trending | Sort::Updated)
    }

    /// `_sSort` alias for `Mod/Index`; `None` keeps the endpoint's own order.
    fn index_alias(self) -> Option<&'static str> {
        match self {
            Sort::Oldest => Some("Generic_Oldest"),
            Sort::MostLiked => Some("Generic_MostLiked"),
            Sort::MostViewed => Some("Generic_MostViewed"),
            Sort::MostDownloaded => Some("Generic_MostDownloaded"),
            Sort::NameAsc => Some("Generic_Alphabetically"),
            Sort::NameDesc => Some("Generic_ReverseAlphabetically"),
            _ => None,
        }
    }
}

fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Mature-content filter. No apiv11 endpoint can filter by visibility, so this
/// is applied client-side while walking pages, exactly like the character and
/// category-name filters.
///
/// The three modes partition the catalogue: `Sfw` keeps only safe mods, `Nsfw`
/// only adult ones, and `All` everything. A mod whose payload carried neither
/// visibility nor ratings ([`NsfwLevel::Unknown`]) appears only under `All`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NsfwMode {
    All,
    Sfw,
    Nsfw,
}

impl NsfwMode {
    fn parse(value: Option<&str>) -> Self {
        match value.unwrap_or("all").trim().to_ascii_lowercase().as_str() {
            "sfw" | "safe" => NsfwMode::Sfw,
            "nsfw" | "explicit" => NsfwMode::Nsfw,
            _ => NsfwMode::All,
        }
    }

    fn key(self) -> &'static str {
        match self {
            NsfwMode::All => "all",
            NsfwMode::Sfw => "sfw",
            NsfwMode::Nsfw => "nsfw",
        }
    }

    fn allows(self, level: NsfwLevel) -> bool {
        match self {
            NsfwMode::All => true,
            NsfwMode::Sfw => level == NsfwLevel::Safe,
            NsfwMode::Nsfw => level == NsfwLevel::Nsfw,
        }
    }
}

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

fn index_url(category_id: Option<u64>, page: u32, sort: Sort) -> String {
    // Bracket filters are percent-encoded because reqwest does not pre-encode
    // the query string for us.
    let filter = match category_id {
        Some(id) => format!("_aFilters%5BGeneric_Category%5D={id}"),
        None => format!("_aFilters%5BGeneric_Game%5D={}", game_id()),
    };
    let order = match sort.index_alias() {
        Some(alias) => format!("&_sSort={alias}"),
        None => String::new(),
    };

    format!("{BASE}/Mod/Index?_nPerpage={PAGE_SIZE}&_nPage={page}{order}&{filter}")
}

fn subfeed_url(sort: Sort, page: u32) -> String {
    let order = match sort {
        Sort::Updated => "updated",
        _ => "default",
    };

    format!(
        "{BASE}/Game/{}/Subfeed?_nPage={page}&_sSort={order}&_csvModelInclusions=Mod",
        game_id()
    )
}

fn search_url(query: &str, page: u32) -> String {
    format!(
        "{BASE}/Util/Search/Results?_sSearchString={}&_idGameRow={}&_sModelName=Mod&_nPage={page}",
        encode(query),
        game_id()
    )
}

// ---------------------------------------------------------------------------
// Browsing
// ---------------------------------------------------------------------------

pub async fn browse(cache_dir: &Path, params: &BrowseParams) -> AppResult<BrowsePage> {
    let cursor = params.cursor.unwrap_or(1).max(1);
    let search = trimmed(params.search.as_deref());
    let character = trimmed(params.character.as_deref());
    let category_name = trimmed(params.category_name.as_deref());
    let sort = Sort::parse(params.sort.as_deref());
    let nsfw = NsfwMode::parse(params.nsfw.as_deref());

    // The game is part of the key: the same filters against another game's feed
    // are a different page, and the cache dir is shared by every profile.
    let key = format!(
        "browse|game-{}|{cursor}|{}|{}|{}|{}|{}|{}",
        game_id(),
        sort.key(),
        search.unwrap_or_default().to_lowercase(),
        params
            .category_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        category_name.unwrap_or_default().to_lowercase(),
        character.unwrap_or_default().to_lowercase(),
        nsfw.key()
    );

    if let Some(mut page) = cache::read::<BrowsePage>(cache_dir, &key, BROWSE_TTL) {
        page.cached = true;
        return Ok(page);
    }

    // Category can only be filtered server-side on `Mod/Index`. Search results
    // and the sorted subfeed need a client-side category match, which means
    // walking a few extra pages to fill one screen.
    let check_category = sort.uses_subfeed() || search.is_some();
    let filtering = character.is_some()
        || (check_category && category_name.is_some())
        || nsfw != NsfwMode::All;
    let max_pages = if filtering { LOOKAHEAD_PAGES } else { 1 };

    let mut server_page = cursor;
    let mut items = Vec::new();
    let mut total = 0u32;
    let mut has_more = true;
    let mut source = "index";

    for _ in 0..max_pages {
        let raw = if let Some(query) = search {
            source = "search";
            get_json::<RawPage>(&search_url(query, server_page)).await?
        } else if sort.uses_subfeed() {
            source = "subfeed";
            get_json::<RawPage>(&subfeed_url(sort, server_page)).await?
        } else {
            source = "index";
            get_json::<RawPage>(&index_url(params.category_id, server_page, sort)).await?
        };

        total = raw.metadata.record_count.unwrap_or(total);

        if raw.records.is_empty() {
            has_more = false;
            break;
        }

        for record in &raw.records {
            if matches_filters(record, category_name, character, check_category, nsfw) {
                items.push(crate::api::model::summarize(record));
            }
        }

        if raw.metadata.is_complete.unwrap_or(false) {
            has_more = false;
        }

        server_page += 1;

        if !has_more || items.len() >= PAGE_SIZE as usize {
            break;
        }
    }

    let page = BrowsePage {
        items,
        next_cursor: if has_more { Some(server_page) } else { None },
        total,
        has_more,
        cached: false,
        source: source.to_string(),
    };

    cache::write(cache_dir, &key, &page);
    Ok(page)
}

fn matches_filters(
    record: &RawRecord,
    category_name: Option<&str>,
    character: Option<&str>,
    check_category: bool,
    nsfw: NsfwMode,
) -> bool {
    // Cheapest test first, and it is the one the privacy filter cares about.
    if !nsfw.allows(record.nsfw_level()) {
        return false;
    }

    if let Some(character) = character {
        let wanted = character.trim().to_lowercase();
        let sub_category = record
            .sub_category
            .as_ref()
            .and_then(|category| category.name.as_deref())
            .unwrap_or_default();
        let resolved = crate::mods::character_map::resolve_subcategory(sub_category);
        let mapped = resolved.character.as_deref().unwrap_or_default().to_lowercase();

        // Match the resolved category name and the raw GameBanana label: the
        // suggestion list uses category names, and an auto-registered category
        // keeps GameBanana's own spelling anyway.
        if !mapped.contains(&wanted) && !sub_category.to_lowercase().contains(&wanted) {
            return false;
        }
    }

    if check_category {
        if let Some(category) = category_name {
            let root = record
                .root_category
                .as_ref()
                .and_then(|value| value.name.as_deref())
                .unwrap_or_default();

            if !root.eq_ignore_ascii_case(category) {
                return false;
            }
        }
    }

    true
}

// ---------------------------------------------------------------------------
// Detail
// ---------------------------------------------------------------------------

pub async fn detail(cache_dir: &Path, mod_id: u64, ttl: Duration) -> AppResult<ModDetail> {
    let key = format!("detail|{mod_id}");

    if let Some(mut detail) = cache::read::<ModDetail>(cache_dir, &key, ttl) {
        detail.cached = true;
        return Ok(detail);
    }

    let raw: RawDetail = get_json(&format!("{BASE}/Mod/{mod_id}/ProfilePage")).await?;
    if raw.id == 0 {
        return Err(AppError::GameBanana(format!(
            "GameBanana did not return a mod for ID {mod_id}."
        )));
    }

    let detail = to_detail(raw);
    cache::write(cache_dir, &key, &detail);
    Ok(detail)
}

pub async fn detail_for_browse(cache_dir: &Path, mod_id: u64) -> AppResult<ModDetail> {
    detail(cache_dir, mod_id, DETAIL_TTL).await
}

// ---------------------------------------------------------------------------
// Storefront shelves
// ---------------------------------------------------------------------------

/// The dashboard's single category shelf: the trending feed's character mods.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseShelf {
    /// Root category this shelf holds, and the filter "See all" widens to.
    pub category_id: u64,
    /// Category name, used as the shelf heading.
    pub label: String,
    pub items: Vec<ModSummary>,
}

/// The only category shelved on the dashboard (GameBanana: "Character Skins").
const CHARACTER_CATEGORY: &str = "character";
const SHELF_LIMIT: usize = 12;
const SHELF_PAGES: u32 = 2;
/// A row this thin is not worth its heading.
const SHELF_MIN_ITEMS: usize = 3;

/// The storefront's category shelf. It is its own trending feed — never the
/// result page — so sorting and "load more" cannot reshuffle the shelf under
/// the pointer. The grouping rule lives here so the UI only renders the result.
pub async fn rails(cache_dir: &Path, nsfw: Option<String>) -> AppResult<Vec<BrowseShelf>> {
    let mut pages = Vec::with_capacity(SHELF_PAGES as usize);
    let mut failure: Option<AppError> = None;

    for cursor in 1..=SHELF_PAGES {
        let params = BrowseParams {
            cursor: Some(cursor),
            sort: Some("trending".to_string()),
            nsfw: nsfw.clone(),
            ..BrowseParams::default()
        };

        match browse(cache_dir, &params).await {
            Ok(page) => pages.push(page),
            Err(error) => failure = Some(error),
        }
    }

    let mut feed: Vec<ModSummary> = Vec::new();
    let mut seen: HashSet<u64> = HashSet::new();
    for page in pages {
        for item in page.items {
            if seen.insert(item.id) {
                feed.push(item);
            }
        }
    }

    if feed.is_empty() {
        return match failure {
            Some(error) => Err(error),
            None => Ok(Vec::new()),
        };
    }

    // One group per root-category name; only the character category is shelved.
    let mut groups: HashMap<String, (String, Vec<ModSummary>)> = HashMap::new();
    for item in feed {
        let Some(name) = item
            .category
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };

        let key = name.to_lowercase();
        groups
            .entry(key)
            .or_insert_with(|| (name.to_string(), Vec::new()))
            .1
            .push(item);
    }

    let character_root = crate::api::active_game()
        .character_path
        .first()
        .map(|segment| segment.to_lowercase());
    let character = groups
        .into_iter()
        .filter(|(key, (_, items))| {
            let matches_root = key.contains(CHARACTER_CATEGORY)
                || character_root
                    .as_deref()
                    .map_or(false, |root| key == root);
            matches_root && items.len() >= SHELF_MIN_ITEMS
        })
        .max_by_key(|(_, (_, items))| items.len());

    let Some((key, (_, items))) = character else {
        return Ok(Vec::new());
    };

    // "See all" must widen to a real category chip; without one the shelf would
    // advertise a filter that does not exist.
    let categories = categories(cache_dir).await?;
    let Some(chip) = categories
        .iter()
        .find(|chip| chip.name.to_lowercase() == key)
    else {
        return Ok(Vec::new());
    };

    let label = items
        .first()
        .and_then(|item| item.category.clone())
        .unwrap_or_else(|| key.clone());

    Ok(vec![BrowseShelf {
        category_id: chip.id,
        label: label.trim().to_string(),
        items: items.into_iter().take(SHELF_LIMIT).collect(),
    }])
}

// ---------------------------------------------------------------------------
// Categories
// ---------------------------------------------------------------------------

/// Root mod categories (Character Skins, UI, ...). GameBanana has no working
/// apiv11 endpoint for the subcategory tree, so characters are matched by name
/// against each record's subcategory instead.
pub async fn categories(cache_dir: &Path) -> AppResult<Vec<CategoryChip>> {
    categories_for_game(cache_dir, game_id()).await
}

/// Root mod categories for a specific GameBanana game id, pinned for the caller
/// so a mid-flight game switch cannot cross-pollinate category trees.
pub async fn categories_for_game(
    cache_dir: &Path,
    target_game_id: u64,
) -> AppResult<Vec<CategoryChip>> {
    let key = format!("categories|game-{target_game_id}|game-roots");

    if let Some(chips) = cache::read::<Vec<CategoryChip>>(cache_dir, &key, CATEGORY_TTL) {
        return Ok(chips);
    }

    let raw: RawGameProfile =
        get_json(&format!("{BASE}/Game/{target_game_id}/ProfilePage")).await?;

    let chips: Vec<CategoryChip> = raw
        .root_categories
        .into_iter()
        .filter_map(|category| {
            let id = category.id?;
            let name = category.name?.trim().to_string();
            if id == 0 || name.is_empty() {
                return None;
            }
            Some(CategoryChip {
                id,
                name,
                count: category.item_count.unwrap_or(0),
            })
        })
        .collect();

    cache::write(cache_dir, &key, &chips);
    Ok(chips)
}

/// The icon GameBanana shows for each game the app can manage, for the game
/// switcher at the top of the sidebar.
///
/// apiv11 exposes a game's icon only on a submission payload (the `_aGame` row
/// that `_csvModelInclusions=Game` includes), so this is one cheap request per
/// game, cached per game. A game with no icon is cached as such; a *failed*
/// request is not cached, so it is retried next launch. Either way the caller
/// gets one entry per game: a missing icon is drawn as a letter tile rather than
/// failing the switcher.
pub async fn game_icons(cache_dir: &Path) -> Vec<GameIcon> {
    let mut icons = Vec::with_capacity(games::all().len());

    for profile in games::all() {
        let key = format!("game-icon|{}", profile.id);
        let icon_url = match cache::read::<Option<String>>(cache_dir, &key, GAME_ICON_TTL) {
            Some(cached) => cached,
            None => match fetch_game_icon(profile.game_banana_id).await {
                Ok(icon) => {
                    cache::write(cache_dir, &key, &icon);
                    icon
                }
                Err(error) => {
                    log::warn!("No GameBanana icon for {}: {error}", profile.id);
                    None
                }
            },
        };

        icons.push(GameIcon {
            id: profile.id.to_string(),
            game: profile.game.to_string(),
            icon_url,
        });
    }

    icons
}

async fn fetch_game_icon(game_banana_id: u64) -> AppResult<Option<String>> {
    let url = format!(
        "{BASE}/Mod/Index?_nPerpage=1&_csvModelInclusions=Game&_aFilters%5BGeneric_Game%5D={game_banana_id}"
    );

    let page: RawGamePage = get_json(&url).await?;

    Ok(page
        .records
        .into_iter()
        .next()
        .and_then(|record| record.game)
        .and_then(|game| game.icon_url)
        .filter(|url| url.starts_with("https://")))
}

// ---------------------------------------------------------------------------
// Update checks
// ---------------------------------------------------------------------------

pub async fn updates(cache_dir: &Path, mods_dir: &Path) -> AppResult<UpdateCheckResult> {
    let linked = collect_linked_mods(mods_dir);
    let mut updates = Vec::with_capacity(linked.len());

    for (folder_name, meta) in linked.into_iter() {
        // The HTTP client spaces and serializes actual requests. Cached checks
        // can therefore run immediately without adding a fixed delay each.
        let Some(mod_id) = meta.game_banana_mod_id else {
            continue;
        };

        let base = UpdateInfo {
            folder_name: folder_name.clone(),
            mod_id,
            name: meta.name.clone().unwrap_or_else(|| {
                folder_name
                    .trim_start_matches(scanner::DISABLED_PREFIX)
                    .to_string()
            }),
            installed_file_id: meta.game_banana_file_id,
            latest_file_id: None,
            latest_file_name: None,
            latest_file_size: None,
            latest_file_description: None,
            latest_changelog: None,
            installed_version: meta.version.clone(),
            latest_version: None,
            latest_file_date: None,
            thumbnail_url: meta.thumbnail_url.clone(),
            files: Vec::new(),
            has_update: false,
            error: None,
        };

        match detail(cache_dir, mod_id, UPDATE_TTL).await {
            Ok(detail) => {
                let latest = detail.files.first();
                let latest_file_id = latest.map(|file| file.id);
                let latest_version = detail
                    .version
                    .clone()
                    .or_else(|| latest.and_then(|file| file.version.clone()));
                let latest_changelog = detail.updates.first().and_then(|entry| {
                    let mut lines = Vec::new();
                    if let Some(title) = entry.title.as_deref() {
                        lines.push(title.to_string());
                    }
                    for change in &entry.changes {
                        lines.push(format!("• {change}"));
                    }
                    if lines.is_empty() {
                        entry.text.clone()
                    } else {
                        Some(lines.join("\n"))
                    }
                });

                updates.push(UpdateInfo {
                    latest_file_id,
                    latest_file_name: latest.map(|file| file.name.clone()),
                    latest_file_size: latest.map(|file| file.size),
                    latest_file_description: latest.and_then(|file| file.description.clone()),
                    latest_changelog,
                    latest_version: latest_version.clone(),
                    latest_file_date: latest.map(|file| file.date),
                    files: detail.files.clone(),
                    has_update: has_update(&meta, &detail),
                    ..base
                });
            }
            Err(error) => {
                log::warn!("Update check failed for {folder_name}: {error}");
                updates.push(UpdateInfo {
                    error: Some(error.to_string()),
                    ..base
                });
            }
        }
    }

    // Newest-available first, then by name, so the banner is stable.
    updates.sort_by(|a, b| {
        b.has_update
            .cmp(&a.has_update)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(UpdateCheckResult {
        checked: updates.len() as u32,
        updates,
    })
}

/// Decide whether a GameBanana mod has a genuine new update available.
///
/// Authors frequently ship several variant files on one mod page (e.g.
/// "Standard", "Alt Body", "No Jacket") with different file IDs and upload
/// times. Deliberately installing a non-latest variant must NOT flag an update
/// unless the author actually uploads a newer file *after* installation (or
/// removes/replaces the installed variant file).
fn has_update(installed: &metadata::ModMetadata, detail: &ModDetail) -> bool {
    let latest = detail
        .files
        .iter()
        .max_by_key(|file| (file.date, file.id))
        .or_else(|| detail.files.first());
    let latest_file_id = latest.map(|file| file.id);
    let max_file_id = detail.files.iter().map(|file| file.id).max();
    let latest_date = detail
        .files
        .iter()
        .map(|file| file.date)
        .filter(|&date| date > 0)
        .max();

    let installed_version = installed
        .version
        .as_deref()
        .map(str::trim)
        .filter(|version| !version.is_empty());
    let latest_version = detail
        .version
        .as_deref()
        .or_else(|| latest.and_then(|file| file.version.as_deref()))
        .map(str::trim)
        .filter(|version| !version.is_empty());

    if let (Some(installed_id), Some(latest_id)) = (installed.game_banana_file_id, latest_file_id) {
        if installed_id == latest_id || max_file_id == Some(installed_id) {
            return false;
        }

        // The same version published as a different file is the release the
        // user already has (an author re-upload, a second variant of one
        // release): asking them to install `3.0` over `3.0` is noise.
        if let (Some(installed), Some(latest)) = (installed_version, latest_version) {
            if installed.eq_ignore_ascii_case(latest) {
                return false;
            }
        }

        // Snapshot recorded at install time: if no file with an ID higher than
        // what was already published when the user chose their variant exists,
        // nothing new has been uploaded since install.
        if let (Some(known_latest_id), Some(page_max_id)) =
            (installed.game_banana_latest_file_id, max_file_id)
        {
            return page_max_id > known_latest_id;
        }

        // Fallback for mods installed before `game_banana_latest_file_id`
        // existed: when the chosen variant file is still listed on the page and
        // every file on the page was already uploaded at or before install time
        // (with a 5-minute clock-skew grace window), the user intentionally
        // picked an older variant rather than running an outdated release.
        let installed_still_listed = detail.files.iter().any(|file| file.id == installed_id);
        if installed_still_listed {
            if let (Some(newest_ts), Some(installed_ts)) = (
                latest_date,
                installed
                    .installed_at
                    .as_deref()
                    .and_then(crate::util::parse_iso_utc),
            ) {
                if newest_ts <= (installed_ts as i64).saturating_add(300) {
                    return false;
                }
                return true;
            }
            if let (Some(newest_ts), Some(installed_file_ts)) =
                (latest_date, installed.game_banana_file_date)
            {
                if newest_ts <= installed_file_ts {
                    return false;
                }
            }
        }

        // GameBanana file ids increase with time, so a file listed before the
        // installed one is not newer than what is on disk.
        return latest_id > installed_id;
    }

    // Older metadata may only carry a version string.
    match (installed_version, latest_version) {
        (Some(installed), Some(latest)) => !installed.eq_ignore_ascii_case(latest),
        _ => false,
    }
}

/// Read sidecar metadata for every mod folder. Purely local and bounded, so it
/// runs on the calling (blocking) thread instead of a full hash scan.
fn collect_linked_mods(mods_dir: &Path) -> Vec<(String, metadata::ModMetadata)> {
    let mut found = Vec::new();

    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return found;
    };

    for entry in entries.flatten() {
        let folder_name = entry.file_name().to_string_lossy().to_string();
        if folder_name.starts_with('.') {
            continue;
        }
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }

        if let Some(meta) = metadata::read(&entry.path()) {
            if meta.game_banana_mod_id.is_some() {
                found.push((folder_name, meta));
            }
        }

        if found.len() >= MAX_UPDATE_CHECKS {
            break;
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::model::RawCategory;

    fn record(root: &str, sub: &str) -> RawRecord {
        RawRecord {
            root_category: Some(RawCategory {
                name: Some(root.to_string()),
            }),
            sub_category: Some(RawCategory {
                name: Some(sub.to_string()),
            }),
            ..RawRecord::default()
        }
    }

    #[test]
    fn filters_by_character_and_category() {
        let ellen = record("Character Skins", "Ellen Joe");

        assert!(matches_filters(&ellen, None, Some("ellen"), false, NsfwMode::All));
        assert!(matches_filters(&ellen, Some("character skins"), None, true, NsfwMode::All));
        assert!(!matches_filters(&ellen, Some("UI"), None, true, NsfwMode::All));
        assert!(!matches_filters(&ellen, None, Some("nicole"), false, NsfwMode::All));
        assert!(matches_filters(&ellen, None, None, false, NsfwMode::All));
    }

    #[test]
    fn filters_by_resolved_character_name() {
        // A brand-new GameBanana category is searchable by the name it shows,
        // even though the roster does not name it.
        let nova = record("Character Skins", "Nova Quill");
        assert!(matches_filters(&nova, None, Some("Nova"), false, NsfwMode::All));
        assert!(matches_filters(
            &nova,
            None,
            Some("nova quill"),
            false,
            NsfwMode::All
        ));

        // A mapped category keeps working by its canonical name and by the
        // GameBanana spelling.
        let ellen = record("Character Skins", "Ellen Joe");
        assert!(matches_filters(&ellen, None, Some("ellen joe"), false, NsfwMode::All));
        assert!(!matches_filters(&nova, None, Some("ellen"), false, NsfwMode::All));
    }

    #[test]
    fn parses_nsfw_modes() {
        assert_eq!(NsfwMode::parse(Some("sfw")), NsfwMode::Sfw);
        assert_eq!(NsfwMode::parse(Some("NSFW")), NsfwMode::Nsfw);
        assert_eq!(NsfwMode::parse(None), NsfwMode::All);
        assert_eq!(NsfwMode::parse(Some("bogus")), NsfwMode::All);
    }

    #[test]
    fn nsfw_modes_partition_the_catalogue() {
        let safe = RawRecord {
            initial_visibility: Some("show".into()),
            has_content_ratings: Some(false),
            ..RawRecord::default()
        };
        let adult = RawRecord {
            initial_visibility: Some("hide".into()),
            ..RawRecord::default()
        };
        let unknown = RawRecord::default();

        // `All` is the only mode that keeps a mod it cannot classify.
        assert!(matches_filters(&unknown, None, None, false, NsfwMode::All));
        assert!(!matches_filters(&unknown, None, None, false, NsfwMode::Sfw));
        assert!(!matches_filters(&unknown, None, None, false, NsfwMode::Nsfw));

        assert!(matches_filters(&safe, None, None, false, NsfwMode::Sfw));
        assert!(!matches_filters(&safe, None, None, false, NsfwMode::Nsfw));

        assert!(matches_filters(&adult, None, None, false, NsfwMode::Nsfw));
        assert!(!matches_filters(&adult, None, None, false, NsfwMode::Sfw));

        // The content filter still composes with the character filter.
        let adult_ellen = RawRecord {
            initial_visibility: Some("warn".into()),
            sub_category: Some(RawCategory {
                name: Some("Ellen Joe".into()),
            }),
            ..RawRecord::default()
        };
        assert!(matches_filters(&adult_ellen, None, Some("ellen"), false, NsfwMode::Nsfw));
        assert!(!matches_filters(&adult_ellen, None, Some("ellen"), false, NsfwMode::Sfw));
        assert!(!matches_filters(&adult_ellen, None, Some("nicole"), false, NsfwMode::Nsfw));
    }

    fn detail_with_files(version: Option<&str>, files: Vec<(u64, i64, Option<&str>)>) -> ModDetail {
        ModDetail {
            id: 1,
            name: "Mod".into(),
            author: None,
            category: None,
            sub_category: None,
            super_category: None,
            version: version.map(str::to_string),
            description: String::new(),
            description_segments: Vec::new(),
            likes: 0,
            views: 0,
            downloads: 0,
            date_added: 0,
            date_updated: 0,
            profile_url: String::new(),
            thumbnail_url: None,
            gallery: Vec::new(),
            files: files
                .into_iter()
                .map(|(id, date, ver)| crate::api::model::ModFile {
                    id,
                    name: format!("file-{id}.zip"),
                    size: 1024,
                    date,
                    download_url: String::new(),
                    description: None,
                    version: ver.map(str::to_string),
                })
                .collect(),
            updates: Vec::new(),
            obsolete: false,
            cached: false,
            nsfw: NsfwLevel::Safe,
        }
    }

    #[test]
    fn update_detection_compares_file_ids_then_versions() {
        let mut meta = metadata::ModMetadata {
            game_banana_mod_id: Some(1),
            game_banana_file_id: Some(10),
            ..metadata::ModMetadata::default()
        };

        assert!(has_update(&meta, &detail_with_files(None, vec![(11, 2000, None)])));
        assert!(!has_update(&meta, &detail_with_files(None, vec![(10, 1000, None)])));

        meta.game_banana_file_id = None;
        meta.version = Some("1.0".into());
        assert!(has_update(
            &meta,
            &detail_with_files(Some("1.1"), vec![(11, 2000, Some("1.1"))])
        ));
        assert!(!has_update(
            &meta,
            &detail_with_files(Some("1.0"), vec![(11, 2000, Some("1.0"))])
        ));
    }

    #[test]
    fn builds_expected_urls() {
        assert!(index_url(None, 1, Sort::Newest).contains("Generic_Game%5D=19567"));
        assert!(index_url(Some(30305), 2, Sort::Newest).contains("Generic_Category%5D=30305"));
        assert!(!index_url(None, 1, Sort::Newest).contains("_sSort"));
        assert!(subfeed_url(Sort::Updated, 3).contains("_sSort=updated"));
        assert!(search_url("ellen joe", 1).contains("_sSearchString=ellen%20joe"));
        assert!(index_url(None, 1, Sort::MostLiked).contains("_sSort=Generic_MostLiked"));
        assert!(index_url(None, 1, Sort::MostDownloaded).contains("_sSort=Generic_MostDownloaded"));
        assert_eq!(Sort::parse(Some("views")), Sort::MostViewed);
        assert!(!Sort::MostViewed.uses_subfeed());
    }

    #[test]
    fn an_update_needs_a_newer_file_or_a_moved_version() {
        let meta = |file_id: Option<u64>, version: Option<&str>| metadata::ModMetadata {
            game_banana_file_id: file_id,
            version: version.map(str::to_string),
            ..metadata::ModMetadata::default()
        };

        // The exact file the user installed: nothing to do.
        assert!(!has_update(
            &meta(Some(1_920_214), Some("3.0")),
            &detail_with_files(Some("3.0"), vec![(1_920_214, 1_700_000_000, Some("3.0"))])
        ));
        // The same version as another file is the same release: a mod someone
        // just installed must not be reported as an update.
        assert!(!has_update(
            &meta(Some(1_920_214), Some("3.0")),
            &detail_with_files(Some("3.0"), vec![(1_920_999, 1_700_000_100, Some("3.0"))])
        ));
        // A moved version, or a newer file, is an update.
        assert!(has_update(
            &meta(Some(1_920_214), Some("3.0")),
            &detail_with_files(Some("3.1"), vec![(1_920_999, 1_700_000_100, Some("3.1"))])
        ));
        assert!(has_update(
            &meta(Some(1_920_214), Some("3.0")),
            &detail_with_files(None, vec![(1_920_999, 1_700_000_100, None)])
        ));
        // A file listed before the installed one is not newer.
        assert!(!has_update(
            &meta(Some(1_920_214), Some("3.0")),
            &detail_with_files(Some("3.0"), vec![(1_920_000, 1_699_000_000, Some("3.0"))])
        ));
        // Metadata without a file id falls back to the version string.
        assert!(has_update(
            &meta(None, Some("3.0")),
            &detail_with_files(Some("3.1"), Vec::new())
        ));
        assert!(!has_update(
            &meta(None, Some("3.0")),
            &detail_with_files(Some("3.0"), Vec::new())
        ));
        // Whitespace and case never turn one version into two.
        assert!(!has_update(
            &meta(Some(1), Some(" 3.0 ")),
            &detail_with_files(Some("3.0"), vec![(2, 1_700_000_100, Some("3.0"))])
        ));
    }

    #[test]
    fn choosing_a_non_latest_variant_file_does_not_flag_a_false_update() {
        // Mod page has two variants: Variant A (#100, uploaded Jan 1) and
        // Variant B (#105, uploaded Jan 2). User deliberately installs Variant A
        // on Jan 3 (2026-01-03T12:00:00Z = 1767441600).
        let jan1 = 1_767_268_800;
        let jan2 = 1_767_355_200;
        let jan5 = 1_767_614_400;

        let page_at_install = detail_with_files(
            Some("1.2"),
            vec![(105, jan2, Some("1.2")), (100, jan1, Some("1.0"))],
        );

        // 1. New metadata recording `game_banana_latest_file_id`: no false update.
        let new_meta = metadata::ModMetadata {
            game_banana_mod_id: Some(1),
            game_banana_file_id: Some(100),
            game_banana_latest_file_id: Some(105),
            game_banana_file_date: Some(jan1),
            version: Some("1.0".into()),
            installed_at: Some("2026-01-03T12:00:00Z".into()),
            ..metadata::ModMetadata::default()
        };
        assert!(!has_update(&new_meta, &page_at_install));

        // 2. Existing pre-fix metadata without `game_banana_latest_file_id`:
        //    Variant A is still listed and Variant B predates `installed_at`,
        //    so no false update either!
        let legacy_meta = metadata::ModMetadata {
            game_banana_mod_id: Some(1),
            game_banana_file_id: Some(100),
            version: Some("1.0".into()),
            installed_at: Some("2026-01-03T12:00:00Z".into()),
            ..metadata::ModMetadata::default()
        };
        assert!(!has_update(&legacy_meta, &page_at_install));

        // 3. Author later publishes a genuine update (#110 on Jan 5): BOTH
        //    new and legacy metadata now detect the update!
        let page_after_update = detail_with_files(
            Some("2.0"),
            vec![
                (110, jan5, Some("2.0")),
                (105, jan2, Some("1.2")),
                (100, jan1, Some("1.0")),
            ],
        );
        assert!(has_update(&new_meta, &page_after_update));
        assert!(has_update(&legacy_meta, &page_after_update));

        // 4. Author removes/replaces the installed variant file with a newer
        //    replacement: legacy metadata detects the replacement as an update.
        let page_replaced = detail_with_files(Some("1.2"), vec![(105, jan2, Some("1.2"))]);
        assert!(has_update(&legacy_meta, &page_replaced));
    }
}

/// Per-game browse caching. Manual: the assertions are about what GameBanana
/// returns for two different games, so this needs the live API.
#[cfg(test)]
mod browse_cache_tests {
    use super::*;

    fn ids(page: &BrowsePage) -> Vec<u64> {
        page.items.iter().map(|item| item.id).collect()
    }

    /// Switching profiles must not serve the previous game's cached page.
    #[test]
    #[ignore = "manual: hits the live GameBanana API"]
    fn browse_cache_is_per_game() {
        let dir = std::env::temp_dir().join(format!("eous-browse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let params = BrowseParams::default();

        crate::api::set_active_game("ZZMI");
        let zzz = tauri::async_runtime::block_on(browse(&dir, &params)).expect("zzz browse");

        crate::api::set_active_game("GIMI");
        let gi = tauri::async_runtime::block_on(browse(&dir, &params)).expect("gimi browse");
        let again = tauri::async_runtime::block_on(browse(&dir, &params)).expect("gimi again");

        // A repeat request for the same game is still served from the cache.
        assert!(again.cached, "a repeat request should still hit the cache");

        crate::api::set_active_game("ZZMI");
        let _ = std::fs::remove_dir_all(&dir);

        let (zzz_ids, gi_ids) = (ids(&zzz), ids(&gi));
        assert!(
            !zzz_ids.is_empty() && !gi_ids.is_empty(),
            "the live API returned nothing"
        );
        assert_ne!(
            zzz_ids, gi_ids,
            "the second game was served the first game's cached page"
        );
    }
}
