use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};
use crate::fixer::database::Database;
use crate::ini_parser::parser;
use crate::mods::characters;
use crate::mods::metadata;
use crate::mods::preview;
use crate::mods::model::{
    HashConflict, HashConflictPart, InstalledMod, ModScanResult, ScanProgress,
};

pub const DISABLED_PREFIX: &str = "DISABLED_";

/// ZZMI ignores `DISABLED*.ini` files, and `desktop.ini` is shell metadata.
/// Only INIs that pass this check contribute active bindings or conflicts.
pub fn is_active_hotkey_ini(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    !lower.starts_with("disabled") && lower != "desktop.ini"
}

/// Folders that live beside mods but are not mods themselves: shell/system
/// directories, tool shader caches, and package-manager leftovers. They are
/// skipped even when a stray INI sits inside them.
const NON_MOD_FOLDERS: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "__macosx",
    "shaderfixes",
    "shaderfix",
    "reshade-shaders",
    "node_modules",
    "lost+found",
];

/// INI names that are tool or shell configuration rather than a mod entry
/// point, so they are never used as a character hint.
const IGNORED_INI_STEMS: &[&str] = &[
    "desktop",
    "d3dx",
    "d3dxuser",
    "d3dx_user",
    "zzmi",
    "xxmi",
    "thumbs",
    "unins000",
];

/// True for names no mod content ever carries: hidden files, editor and shell
/// leftovers, temporary and archived copies. A folder named this way is not a
/// mod, and a file named this way is not evidence of one.
fn is_noise_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();

    lower.is_empty()
        || lower.starts_with('.')
        || lower.starts_with('~')
        || lower.ends_with('~')
        || lower.ends_with(".tmp")
        || lower.ends_with(".bak")
        || lower.ends_with(".old")
        || lower.ends_with(".orig")
        || lower.ends_with(".log")
        || lower == "desktop.ini"
        || lower.starts_with("thumbs.db")
}

fn is_non_mod_folder(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    NON_MOD_FOLDERS.contains(&lower.as_str())
}

/// An INI whose stem never names a character (tool config, shell metadata).
fn is_ignored_ini_stem(stem: &str) -> bool {
    let lower = stem.trim().to_ascii_lowercase();
    IGNORED_INI_STEMS.contains(&lower.as_str())
}

const MAX_INI_BYTES: u64 = 8 * 1024 * 1024;
const MAX_INI_DEPTH: usize = 6;

/// Resource files whose *names* can carry a character (`GracebodyA.ib`).
const RESOURCE_EXTENSIONS: &[&str] = &["ib", "buf", "dds", "png"];
/// Readme-like files that can carry a character; only the mod root and one
/// level down, so a texture dump cannot distract the scan.
const README_EXTENSIONS: &[&str] = &["txt", "md", "json"];
/// Bounds on content-based detection so one huge mod cannot stall the scan. The
/// owner's largest mod carries ~150 KB of INI text, far inside these caps.
const MAX_RESOURCE_NAMES: usize = 512;
const MAX_TEXT_FILES: usize = 32;
const MAX_TEXT_FILE_BYTES: u64 = 128 * 1024;
const MAX_TEXT_LINES: usize = 2000;
const MAX_TEXT_LINE_CHARS: usize = 256;

struct ScannedHash {
    hash: String,
    file: String,
    section: String,
    line: u32,
    /// False for `DISABLED*.ini` / `desktop.ini` files that ZZMI skips; those
    /// still inform character guesses but never cause runtime hash conflicts.
    active: bool,
    /// False for no-op fixer boilerplate sections that only invoke
    /// `run = CommandListSkinTexture` without overriding any buffer or texture.
    overrides_resource: bool,
}

/// Engine-shared blank/flat placeholder texture hashes (e.g. ZZZ's default flat
/// normal map `ebac056e`) that dozens of unrelated characters reference at once.
const SHARED_ENGINE_HASHES: &[&str] = &["ebac056e"];

struct ScannedMod {
    installed: InstalledMod,
    hash_refs: Vec<ScannedHash>,
}

/// Split the ZZMI `DISABLED_` prefix without regard to casing (folders may be
/// renamed by other tools).
pub fn split_disabled(folder_name: &str) -> (bool, String) {
    match folder_name.get(..DISABLED_PREFIX.len()) {
        Some(prefix) if prefix.eq_ignore_ascii_case(DISABLED_PREFIX) => {
            (true, folder_name[DISABLED_PREFIX.len()..].to_string())
        }
        _ => (false, folder_name.to_string()),
    }
}

/// Scan the Mods folder using the bundled fixer database (test helper).
#[cfg(test)]
pub fn scan<F>(mods_dir: &Path, on_progress: F) -> AppResult<ModScanResult>
where
    F: FnMut(ScanProgress),
{
    scan_in(mods_dir, None, on_progress)
}

/// Scan the Mods folder, consulting any installed fixer database under
/// `config_dir` for hash-based character identification. `on_progress` is
/// called with coarse progress so the command layer can forward it to the UI
/// without blocking the webview.
pub fn scan_in<F>(
    mods_dir: &Path,
    config_dir: Option<&Path>,
    mut on_progress: F,
) -> AppResult<ModScanResult>
where
    F: FnMut(ScanProgress),
{
    if !mods_dir.is_dir() {
        return Err(AppError::ModsDirMissing(mods_dir.display().to_string()));
    }

    let database = if crate::api::active_game().fixer {
        Some(
            config_dir
                .map(Database::load_active)
                .unwrap_or_else(|| Database::bundled().clone()),
        )
    } else {
        None
    };

    let mut folders = read_mod_folders(mods_dir)?;
    folders.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));

    let total = folders.len() as u32;
    on_progress(ScanProgress {
        scanned: 0,
        total,
        folder_name: String::new(),
    });

    let mut scanned = Vec::with_capacity(folders.len());

    for (index, (folder_name, base_name, enabled)) in folders.into_iter().enumerate() {
        let path = mods_dir.join(&folder_name);

        // A folder with no INI is not a mod: 3DMigoto/ZZMI loads mods from INI
        // files, so a stray directory or a leftover dump would only add a
        // phantom entry to the library (and a wrong character to a group).
        match inspect_mod(&path, &folder_name, &base_name, enabled, database.as_ref()) {
            Some(scanned_mod) => scanned.push(scanned_mod),
            None => log::debug!("Skipping {folder_name}: no mod INI found"),
        }

        on_progress(ScanProgress {
            scanned: (index as u32) + 1,
            total,
            folder_name,
        });
    }

    let conflicts = build_conflicts(&scanned);
    let conflicted: HashSet<&str> = conflicts
        .iter()
        .flat_map(|conflict| conflict.mods.iter())
        .map(|part| part.folder_name.as_str())
        .collect();

    for scanned_mod in &mut scanned {
        scanned_mod.installed.has_conflict =
            conflicted.contains(scanned_mod.installed.folder_name.as_str());
    }

    let mods: Vec<InstalledMod> = scanned
        .into_iter()
        .map(|scanned_mod| scanned_mod.installed)
        .collect();

    Ok(ModScanResult {
        mods_dir: mods_dir.display().to_string(),
        enabled_count: mods.iter().filter(|item| item.enabled).count() as u32,
        disabled_count: mods.iter().filter(|item| !item.enabled).count() as u32,
        unlinked_count: mods.iter().filter(|item| !item.linked).count() as u32,
        mods,
        conflicts,
    })
}

fn read_mod_folders(mods_dir: &Path) -> AppResult<Vec<(String, String, bool)>> {
    let entries = fs::read_dir(mods_dir)?;
    let mut folders = Vec::new();

    for entry in entries.flatten() {
        let folder_name = entry.file_name().to_string_lossy().to_string();
        // System/tool folders and shell or editor leftovers are not mods.
        // Filtering here keeps them out of the library, not just out of the
        // character groups.
        if is_noise_name(&folder_name) || is_non_mod_folder(&folder_name) {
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

        folders.push((folder_name, base_name, !is_disabled));
    }

    Ok(folders)
}

/// Read one candidate folder. `None` when the tree holds no INI at all, which
/// means ZZMI has nothing to load: the folder is not a mod.
fn inspect_mod(
    path: &Path,
    folder_name: &str,
    base_name: &str,
    enabled: bool,
    database: Option<&Database>,
) -> Option<ScannedMod> {
    let metadata = metadata::read(path);
    let display_name = display_name(&metadata, base_name);

    let thumbnail_path = preview::find_thumbnail(path);
    // Only GameBanana-backed mods are "linked": `.zzmm.json` may also exist
    // purely because the user saved notes or a custom preview.
    let linked = metadata
        .as_ref()
        .map_or(false, |meta| meta.game_banana_mod_id.is_some());

    let mut info = IniInfo::default();
    collect_ini_info(path, path, 0, &mut info);

    if !info.has_ini {
        return None;
    }

    // The hashes inside the INIs are the mod's actual target (ZZZ fixer DB
    // only; other games have no hash DB yet so their scans skip this).
    let content_character = database.and_then(|db| hash_character(&info.hashes, db));

    // Every source is offered, strongest first: sidecar, UI/Bangboo target,
    // hashes, the folder/INI names, resource file names, then free text.
    let guess = characters::guess_with_signals(
        metadata.as_ref(),
        &characters::ModSignals {
            base_name,
            display_name: &display_name,
            name_hints: &info.name_hints,
            resource_hints: &info.resource_hints,
            text_hints: &info.text_hints,
            content_character: content_character.as_deref(),
        },
    );

    let character_inferred = guess.inferred();
    let character_manual = metadata
        .as_ref()
        .map_or(false, |meta| meta.character_manual);
    let character = guess.name;

    let mut hashes: Vec<String> = info
        .hashes
        .iter()
        .map(|hash_ref| hash_ref.hash.clone())
        .collect();
    hashes.sort();
    hashes.dedup();

    let favorite = metadata.as_ref().is_some_and(|meta| meta.favorite);

    Some(ScannedMod {
        installed: InstalledMod {
            folder_name: folder_name.to_string(),
            base_name: base_name.to_string(),
            display_name,
            character,
            character_inferred,
            character_manual,
            enabled,
            linked,
            thumbnail_path,
            hashes,
            hotkey_count: info.hotkey_count,
            has_conflict: false,
            favorite,
            metadata,
        },
        hash_refs: info.hashes,
    })
}

/// The name shown for a mod: the sidecar's, or the folder-derived base name.
fn display_name(metadata: &Option<metadata::ModMetadata>, base_name: &str) -> String {
    metadata
        .as_ref()
        .and_then(|meta| meta.name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(base_name)
        .to_string()
}

/// The character the mod's own `hash = ...` lines point at, from the fixer
/// database that owns those hashes. Each distinct hash gets one vote, so a
/// section repeated in several INIs cannot outvote the real one. A tie means
/// the content names two characters (a shared or mixed mod), which is not a
/// confident answer; names are then used instead.
fn hash_character(hashes: &[ScannedHash], database: &Database) -> Option<String> {
    // Prefer hashes from active INIs; only fall back to disabled backup INIs
    // when the mod has no active hashes at all.
    let has_active = hashes.iter().any(|h| h.active);
    let mut votes: HashMap<String, usize> = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut total_unique = 0usize;

    for scanned in hashes {
        if has_active && !scanned.active {
            continue;
        }
        let hash = scanned.hash.as_str();
        if !seen.insert(hash) {
            continue;
        }
        total_unique += 1;

        let Some(entry) = database.get(hash) else {
            continue;
        };
        let Some(character) = characters::fixer_module_character(&entry.character) else {
            continue;
        };

        *votes.entry(character).or_default() += 1;
    }

    let mut best: Option<(String, usize)> = None;
    let mut tied = false;
    for (character, count) in votes {
        if best
            .as_ref()
            .map_or(false, |(_, best_count)| count == *best_count)
        {
            tied = true;
            continue;
        }

        if best
            .as_ref()
            .map_or(true, |(_, best_count)| count > *best_count)
        {
            best = Some((character, count));
            tied = false;
        }
    }

    if tied {
        return None;
    }

    // Guard against a single stray/shared hash inside a large mod for a newer
    // character not yet in the fixer database (e.g. Lindverne Sunbringer)
    // hijacking an explicit folder/INI name.
    let (character, count) = best?;
    if total_unique >= 8 && count == 1 {
        return None;
    }
    Some(character)
}

/// The confident character of a mod folder that is already on disk, or `None`
/// when it cannot be pinned to a known ZZZ character. Used by the installer so
/// a second mod for the same character lands disabled. Only INI *names* are
/// read here, never their bodies, so classifying an existing library stays
/// cheap.
pub fn installed_character(mod_dir: &Path, base_name: &str) -> Option<String> {
    let metadata = metadata::read(mod_dir);
    let display_name = display_name(&metadata, base_name);
    let hints = collect_name_hints(mod_dir, mod_dir, 0);

    characters::confident_character(metadata.as_ref(), base_name, &display_name, &hints)
}

/// The confident character of mod roots that are about to be installed under
/// `base_name`. `hint` is a character the download source already knows
/// (GameBanana's character subcategory) before any `.zzmm.json` has been
/// written.
pub fn staged_character(
    base_name: &str,
    roots: &[PathBuf],
    hint: Option<&str>,
) -> Option<String> {
    let metadata = roots.iter().find_map(|root| metadata::read(root));
    let display_name = display_name(&metadata, base_name);

    let mut hints = Vec::new();
    for root in roots {
        hints.extend(collect_name_hints(root, root, 0));
    }
    if let Some(hint) = hint {
        hints.push(hint.to_string());
    }

    characters::confident_character(metadata.as_ref(), base_name, &display_name, &hints)
}



/// Everything one mod's tree contributes to identification. Filled during the
/// single walk that reads the INIs; the content signals are bounded so a huge
/// mod cannot stall the scan.
#[derive(Default)]
struct IniInfo {
    /// True once any INI that counts as mod content was seen.
    has_ini: bool,
    hashes: Vec<ScannedHash>,
    hotkey_count: u32,
    /// INI file names and the folders that hold them.
    name_hints: Vec<String>,
    /// Stems of `.ib` / `.buf` / `.dds` / `.png` resources inside the mod.
    resource_hints: Vec<String>,
    /// Bounded free-text lines from INI bodies and readme files.
    text_hints: Vec<String>,
    text_files: usize,
}

/// Walk a mod tree once, collecting texture hashes, active `[Key*]` bindings,
/// and the name/content hints that identify the character.
fn collect_ini_info(dir: &Path, root: &Path, depth: usize, info: &mut IniInfo) {
    if depth > MAX_INI_DEPTH {
        return;
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut entries: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| !is_noise_name(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    entries.sort();

    for path in entries {
        let Ok(file_type) = fs::symlink_metadata(&path).map(|metadata| metadata.file_type()) else {
            continue;
        };

        if file_type.is_dir() {
            if !is_non_mod_folder(&path.file_name().unwrap_or_default().to_string_lossy()) {
                collect_ini_info(&path, root, depth + 1, info);
            }
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        if is_ini_file(&path) {
            collect_ini(&path, root, info);
            continue;
        }

        if is_resource_file(&path) {
            // The resource's name, not its bytes: `GracebodyA.dds` names Grace.
            if info.resource_hints.len() < MAX_RESOURCE_NAMES {
                if let Some(stem) = path.file_stem() {
                    let stem = stem.to_string_lossy();
                    if !stem.trim().is_empty() {
                        info.resource_hints.push(stem.to_string());
                    }
                }
            }
            continue;
        }

        // Readme files are only worth opening near the top of the mod.
        if depth <= 1 && is_readme_file(&path) {
            collect_readme(&path, info);
        }
    }
}

/// Read one INI: hashes, hotkeys, name hints and its text.
fn collect_ini(path: &Path, root: &Path, info: &mut IniInfo) {
    info.has_ini = true;

    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    // ZZMI ignores `DISABLED*.ini`, and desktop.ini is shell metadata.
    let hotkeys_active = is_active_hotkey_ini(&file_name);

    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.len() > MAX_INI_BYTES {
        log::warn!(
            "Skipping oversized INI ({} bytes): {}",
            metadata.len(),
            path.display()
        );
        return;
    }

    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let text = decode_ini(&bytes);
    let relative = path
        .strip_prefix(root)
        .map(|value| value.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().to_string());

    // Character hints. Creators often ship a generic folder (`Outfit 01`)
    // but name the INI after the character (`Dialyn.ini`), or put the name
    // on a sub-folder. Without these the roster matcher only ever saw the
    // folder itself and fell back to "Uncategorized".
    info.name_hints.extend(ini_name_hints(path, root));
    // Promote explicit INI `namespace = ...` (e.g. `namespace = lindverne_lunabelle`)
    // as a structured name hint alongside the INI filename.
    for line in text.lines().take(24) {
        let trimmed = line.split(';').next().unwrap_or("").trim();
        if let Some((lhs, rhs)) = trimmed.split_once('=') {
            if lhs.trim().eq_ignore_ascii_case("namespace") {
                let ns = rhs.trim();
                if !ns.is_empty() {
                    info.name_hints.push(ns.to_string());
                }
                break;
            }
        }
    }

    parse_ini_hashes(&text, &relative, hotkeys_active, &mut info.hashes);

    if hotkeys_active && parser::has_key_sections(&text) {
        let lines = parser::split_lines(&text);
        info.hotkey_count = info.hotkey_count.saturating_add(
            parser::parse_hotkeys(&lines)
                .iter()
                .filter(|hotkey| hotkey.has_key)
                .count() as u32,
        );
    }

    push_text(&text, info);
}

/// Read one readme-like file into the bounded free-text pool.
fn collect_readme(path: &Path, info: &mut IniInfo) {
    if info.text_files >= MAX_TEXT_FILES || info.text_hints.len() >= MAX_TEXT_LINES {
        return;
    }

    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.len() > MAX_TEXT_FILE_BYTES {
        return;
    }

    let Ok(bytes) = fs::read(path) else {
        return;
    };

    info.text_files += 1;
    push_text(&decode_ini(&bytes), info);
}

/// Append a file's lines to the free-text pool, up to [`MAX_TEXT_LINES`] lines
/// of [`MAX_TEXT_LINE_CHARS`] characters. The cap is what keeps content
/// scanning cheap on a shader pack full of minified lines.
fn push_text(text: &str, info: &mut IniInfo) {
    for line in text.lines() {
        if info.text_hints.len() >= MAX_TEXT_LINES {
            return;
        }

        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        info.text_hints
            .push(line.chars().take(MAX_TEXT_LINE_CHARS).collect());
    }
}

/// True for a file whose extension is one of `extensions`, whatever its case.
fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .map(|extension| {
            let extension = extension.to_string_lossy();
            extensions
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
        .unwrap_or(false)
}

/// True for a `.ini` file, whatever the case of its extension.
fn is_ini_file(path: &Path) -> bool {
    has_extension(path, &["ini"])
}

fn is_resource_file(path: &Path) -> bool {
    has_extension(path, RESOURCE_EXTENSIONS)
}

fn is_readme_file(path: &Path) -> bool {
    has_extension(path, README_EXTENSIONS)
}

/// Character hints one INI contributes: its own stem, plus every intermediate
/// folder between the mod root and the INI (so `Pack/Ellen/Body/mod.ini` still
/// sees `Ellen`).
fn ini_name_hints(path: &Path, root: &Path) -> Vec<String> {
    let mut hints = Vec::new();

    if let Some(stem) = path.file_stem() {
        let stem = stem.to_string_lossy();
        if !stem.trim().is_empty() && !is_ignored_ini_stem(&stem) {
            hints.push(stem.to_string());
        }
    }

    if let Ok(relative) = path.strip_prefix(root) {
        if let Some(parent) = relative.parent() {
            for component in parent.components() {
                let folder = component.as_os_str().to_string_lossy();
                if !folder.trim().is_empty() && !is_noise_name(&folder) {
                    hints.push(folder.to_string());
                }
            }
        }
    }

    hints
}

/// Collect only the character hints (INI names and their folders) from a mod
/// tree, without opening a single INI. Mirrors the INI walk in
/// [`collect_ini_info`], which gathers the same hints while it reads each body.
fn collect_name_hints(dir: &Path, root: &Path, depth: usize) -> Vec<String> {
    let mut hints = Vec::new();

    if depth > MAX_INI_DEPTH {
        return hints;
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return hints;
    };

    let mut entries: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| !is_noise_name(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    entries.sort();

    for path in entries {
        let Ok(file_type) = fs::symlink_metadata(&path).map(|metadata| metadata.file_type()) else {
            continue;
        };

        if file_type.is_dir() {
            if !is_non_mod_folder(&path.file_name().unwrap_or_default().to_string_lossy()) {
                hints.extend(collect_name_hints(&path, root, depth + 1));
            }
            continue;
        }
        if !file_type.is_file() || !is_ini_file(&path) {
            continue;
        }

        hints.extend(ini_name_hints(&path, root));
    }

    hints
}

fn decode_ini(bytes: &[u8]) -> String {
    crate::ini_parser::text::decode(bytes).0
}

fn parse_ini_hashes(text: &str, file: &str, active: bool, out: &mut Vec<ScannedHash>) {
    let mut section = String::new();
    let mut section_hashes: Vec<(String, u32)> = Vec::new();
    let mut has_skin_texture_run = false;
    let mut has_real_override = false;

    let flush = |section: &str,
                 section_hashes: &mut Vec<(String, u32)>,
                 has_skin_texture_run: bool,
                 has_real_override: bool,
                 out: &mut Vec<ScannedHash>| {
        // Legacy auto-fixer scripts appended empty `[TextureOverride*]` stubs
        // containing only `hash = ...`, `run = CommandListSkinTexture`, and
        // `match_priority = 0` to unrelated mods. Those stubs do not replace
        // any buffer or texture, so they must not report cross-character hash
        // conflicts.
        let overrides_resource = !has_skin_texture_run || has_real_override;
        for (hash, line) in section_hashes.drain(..) {
            out.push(ScannedHash {
                hash,
                file: file.to_string(),
                section: section.to_string(),
                line,
                active,
                overrides_resource,
            });
        }
    };

    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }

        if line.starts_with('[') {
            flush(
                &section,
                &mut section_hashes,
                has_skin_texture_run,
                has_real_override,
                out,
            );
            section.clear();
            has_skin_texture_run = false;
            has_real_override = false;
            if let Some(end) = line.find(']') {
                section = line[1..end].trim().to_string();
            }
            continue;
        }

        if !section.to_ascii_lowercase().starts_with("textureoverride") {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key_lower = key.trim().to_ascii_lowercase();
        let val_clean = value.split(';').next().unwrap_or("").trim();

        if key_lower == "hash" {
            let token = val_clean.split_whitespace().next().unwrap_or("");
            let token = token.trim_start_matches("0x").trim_start_matches("0X");
            let hash = token.to_ascii_lowercase();

            if !hash.is_empty() && hash.chars().all(|character| character.is_ascii_hexdigit()) {
                section_hashes.push((hash, (index + 1) as u32));
            }
            continue;
        }

        if key_lower == "run" && val_clean.eq_ignore_ascii_case("commandlistskintexture") {
            has_skin_texture_run = true;
            continue;
        }

        if !key_lower.starts_with("match_") && key_lower != "filter_index" {
            has_real_override = true;
        }
    }

    flush(
        &section,
        &mut section_hashes,
        has_skin_texture_run,
        has_real_override,
        out,
    );
}

fn build_conflicts(scanned: &[ScannedMod]) -> Vec<HashConflict> {
    let mut by_hash: HashMap<&str, Vec<(&ScannedMod, &ScannedHash)>> = HashMap::new();

    // Only enabled mods and INIs that ZZMI actually loads affect load order.
    for scanned_mod in scanned.iter().filter(|item| item.installed.enabled) {
        for hash_ref in scanned_mod.hash_refs.iter().filter(|hash_ref| {
            hash_ref.active
                && hash_ref.overrides_resource
                && !SHARED_ENGINE_HASHES.contains(&hash_ref.hash.as_str())
        }) {
            by_hash
                .entry(hash_ref.hash.as_str())
                .or_default()
                .push((scanned_mod, hash_ref));
        }
    }

    let mut conflicts = Vec::new();

    for (hash, refs) in by_hash {
        let distinct_mods: HashSet<&str> = refs
            .iter()
            .map(|(scanned_mod, _)| scanned_mod.installed.folder_name.as_str())
            .collect();
        if distinct_mods.len() < 2 {
            continue;
        }

        let mut mods: Vec<HashConflictPart> = refs
            .iter()
            .map(|(scanned_mod, hash_ref)| HashConflictPart {
                folder_name: scanned_mod.installed.folder_name.clone(),
                base_name: scanned_mod.installed.base_name.clone(),
                display_name: scanned_mod.installed.display_name.clone(),
                file: hash_ref.file.clone(),
                section: hash_ref.section.clone(),
                line: hash_ref.line,
            })
            .collect();

        mods.sort_by(|a, b| {
            (&a.folder_name, &a.file, &a.section, a.line).cmp(&(
                &b.folder_name,
                &b.file,
                &b.section,
                b.line,
            ))
        });
        mods.dedup_by(|a, b| {
            a.folder_name == b.folder_name
                && a.file == b.file
                && a.section == b.section
                && a.line == b.line
        });
        mods.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });

        conflicts.push(HashConflict {
            hash: hash.to_string(),
            mods,
        });
    }

    conflicts.sort_by(|a, b| {
        b.mods
            .len()
            .cmp(&a.mods.len())
            .then_with(|| a.hash.cmp(&b.hash))
    });
    conflicts
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_mods_dir() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("zzmm-scan-test-{}-{unique}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        let mut file = fs::File::create(path).expect("create file");
        file.write_all(contents.as_bytes()).expect("write file");
    }

    #[test]
    fn splits_disabled_prefix_case_insensitively() {
        assert_eq!(split_disabled("DISABLED_Foo"), (true, "Foo".to_string()));
        assert_eq!(split_disabled("disabled_Foo"), (true, "Foo".to_string()));
        assert_eq!(split_disabled("Foo"), (false, "Foo".to_string()));
    }

    #[test]
    fn only_a_preview_image_scans_as_the_thumbnail() {
        let root = temp_mods_dir();

        write_file(
            &root.join("Texture Only/mod.ini"),
            "[TextureOverrideBody]\nshader = ps\n",
        );
        write_file(&root.join("Texture Only/body_diffuse.png"), "stub");
        write_file(&root.join("Texture Only/body_normal.png"), "stub");
        write_file(&root.join("Texture Only/thumbnail.png"), "stub");
        write_file(
            &root.join("Has Preview/mod.ini"),
            "[TextureOverrideBody]\nshader = ps\n",
        );
        write_file(&root.join("Has Preview/body_diffuse.png"), "stub");
        write_file(&root.join("Has Preview/Preview_2.png"), "stub");
        write_file(&root.join("Has Preview/Preview.png"), "stub");

        let result = scan(&root, |_| {}).expect("scan");

        let texture_only = result
            .mods
            .iter()
            .find(|item| item.folder_name == "Texture Only")
            .expect("texture-only mod");
        assert_eq!(texture_only.thumbnail_path, None);

        let has_preview = result
            .mods
            .iter()
            .find(|item| item.folder_name == "Has Preview")
            .expect("preview mod");
        assert!(
            has_preview
                .thumbnail_path
                .as_deref()
                .is_some_and(|path| path.ends_with("Preview.png")),
            "the shortest preview name wins, not a texture"
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn ignores_disabled_and_shell_inis_for_hotkeys() {
        assert!(is_active_hotkey_ini("mod.ini"));
        assert!(is_active_hotkey_ini("Keys.INI"));
        assert!(!is_active_hotkey_ini("DISABLED_extra.ini"));
        assert!(!is_active_hotkey_ini("disabled_extra.ini"));
        assert!(!is_active_hotkey_ini("Desktop.ini"));
        assert!(!is_active_hotkey_ini("desktop.ini"));
    }

    /// A folder and INI name that carry no character at all: only the hashes
    /// inside the INI identify the target.
    #[test]
    fn identifies_a_generic_folder_from_its_ini_hashes() {
        let root = temp_mods_dir();

        write_file(
            &root.join("1Mod/mod.ini"),
            "[TextureOverrideVelinaFace]\nhash = 19ead1b7\n\n\
             [TextureOverrideVelinaBody]\nhash = 1300e048\n",
        );

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods.len(), 1);
        assert_eq!(result.mods[0].folder_name, "1Mod");
        assert_eq!(
            result.mods[0].character, "Velina Airgid",
            "the INI hashes name the character even when the folder does not"
        );

        fs::remove_dir_all(&root).ok();
    }

    /// An explicit sidecar label remains the user's authoritative override,
    /// even when the hashes point elsewhere.
    #[test]
    fn a_sidecar_character_overrides_hash_content() {
        let root = temp_mods_dir();

        write_file(
            &root.join("1Mod/mod.ini"),
            "[TextureOverrideVelinaFace]\nhash = 19ead1b7\n",
        );
        write_file(
            &root.join("1Mod/.zzmm.json"),
            r#"{"character":"Ellen Joe"}"#,
        );

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Ellen Joe");

        fs::remove_dir_all(&root).ok();
    }

    /// A gamebanana category the roster does not name is auto-registered, so a
    /// mod for it gets that category instead of collapsing into `Uncategorized`.
    #[test]
    fn an_auto_registered_category_stays_its_own_group() {
        let _guard = characters::registry_test_lock();
        let root = temp_mods_dir();

        write_file(
            &root.join("NewChar/mod.ini"),
            "[TextureOverrideBody]\nshader = ps\n",
        );
        write_file(
            &root.join("NewChar/.zzmm.json"),
            r#"{"character":"Nova Quill"}"#,
        );

        characters::set_auto_categories(vec!["Nova Quill".to_string()]);
        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Nova Quill");

        characters::set_auto_categories(Vec::<String>::new());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scans_mods_metadata_and_hash_conflicts() {
        let root = temp_mods_dir();

        write_file(
            &root.join("[Ellen Joe] Streetwear/mod.ini"),
            "[TextureOverrideEllenBody]\nhash = 1A2B3C4D\n;\nhash = deadbeef\n\n[Other]\nhash = ffffffff\n",
        );
        write_file(
            &root.join("[Ellen Joe] Streetwear/keys.ini"),
            "; Swap outfit\n[KeySwap]\nkey = ctrl VK_1\ntype = cycle\n$active = 0,1,2\n",
        );
        // ZZMI ignores this file, so its binding must not be counted.
        write_file(
            &root.join("[Ellen Joe] Streetwear/DISABLED_extra.ini"),
            "[KeyIgnored]\nkey = VK_F9\n",
        );
        write_file(&root.join("[Ellen Joe] Streetwear/preview.png"), "stub");

        write_file(
            &root.join("Nicole_Test/mod.ini"),
            "[TextureOverrideNicole]\n  hash=1a2b3c4d ; shared\n",
        );

        write_file(
            &root.join("DISABLED_Yixuan Manual/mod.ini"),
            "[TextureOverrideYixuan]\nhash = feedface\n",
        );
        write_file(
            &root.join("DISABLED_Yixuan Manual/.zzmm.json"),
            r#"{"gameBananaModId":123,"gameBananaFileId":9,"name":"Yixuan Red","character":"Yixuan","version":"1.0"}"#,
        );

        let result = scan(&root, |_| {}).expect("scan");

        assert_eq!(result.mods.len(), 3);
        assert_eq!(result.enabled_count, 2);
        assert_eq!(result.disabled_count, 1);
        assert_eq!(result.unlinked_count, 2);

        let ellen = result
            .mods
            .iter()
            .find(|item| item.folder_name.contains("Ellen"))
            .expect("ellen mod");
        assert!(ellen.enabled);
        assert!(!ellen.linked);
        assert_eq!(ellen.character, "Ellen Joe");
        assert_eq!(ellen.hashes.len(), 2);
        assert_eq!(ellen.hotkey_count, 1);
        assert!(ellen.has_conflict);
        assert!(ellen.thumbnail_path.is_some());

        let nicole = result
            .mods
            .iter()
            .find(|item| item.folder_name == "Nicole_Test")
            .expect("nicole mod");
        assert_eq!(nicole.character, "Nicole Demara");

        let yixuan = result
            .mods
            .iter()
            .find(|item| item.folder_name.starts_with("DISABLED_"))
            .expect("yixuan mod");
        assert!(!yixuan.enabled);
        assert!(yixuan.linked);
        assert_eq!(yixuan.display_name, "Yixuan Red");
        assert_eq!(yixuan.character, "Yixuan");
        assert_eq!(yixuan.hashes, vec!["feedface".to_string()]);

        assert_eq!(result.conflicts.len(), 1);
        assert_eq!(result.conflicts[0].hash, "1a2b3c4d");
        assert_eq!(result.conflicts[0].mods.len(), 2);

        fs::remove_dir_all(&root).ok();
    }

    /// A hand-installed mod whose folder and INI names are generic is named by
    /// the character mentioned inside the INI.
    #[test]
    fn names_a_mod_from_its_ini_text() {
        let root = temp_mods_dir();

        write_file(
            &root.join("Outfit 01/mod.ini"),
            "; Ellen Joe summer dress\n; Ellen Joe alt outfit\n[TextureOverrideBody]\nshader = ps\n",
        );

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Ellen Joe");
        assert!(result.mods[0].character_inferred);

        fs::remove_dir_all(&root).ok();
    }

    /// A mod whose only clue is the name of a resource it ships.
    #[test]
    fn names_a_mod_from_a_resource_file_name() {
        let root = temp_mods_dir();

        write_file(
            &root.join("Outfit 01/mod.ini"),
            "[TextureOverrideBody]\nshader = ps\n",
        );
        write_file(&root.join("Outfit 01/GracebodyADiffuse.dds"), "stub");
        write_file(&root.join("Outfit 01/GracehairBDiffuse.dds"), "stub");

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Grace Howard");
        assert!(result.mods[0].character_inferred);

        fs::remove_dir_all(&root).ok();
    }

    /// An auto-registered GameBanana category is recovered from the mod's text,
    /// so a brand-new character is grouped like any other category.
    #[test]
    fn names_an_auto_registered_character_from_ini_text() {
        let _guard = characters::registry_test_lock();
        characters::set_auto_categories(vec!["Kafka".to_string()]);

        let root = temp_mods_dir();
        write_file(
            &root.join("Outfit 01/mod.ini"),
            "; Kafka, Blade of the End\n[TextureOverrideKafkaBody]\nshader = ps\n",
        );

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Kafka");
        assert!(result.mods[0].character_inferred);

        characters::set_auto_categories(Vec::<String>::new());
        fs::remove_dir_all(&root).ok();
    }

    /// A mod that only says `body` / `face` / `normal` names nobody.
    #[test]
    fn generic_words_in_content_leave_a_mod_uncategorized() {
        let root = temp_mods_dir();

        write_file(
            &root.join("Outfit 01/mod.ini"),
            "; Body, hair and suit textures\n[TextureOverrideBody]\nshader = ps\n",
        );
        write_file(&root.join("Outfit 01/bodyA.dds"), "stub");
        write_file(&root.join("Outfit 01/Face.dds"), "stub");
        write_file(&root.join("Outfit 01/normal.dds"), "stub");

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Uncategorized");
        assert!(!result.mods[0].character_inferred);

        fs::remove_dir_all(&root).ok();
    }

    /// Folders that carry no INI — a stray texture dump, a mip folder — and
    /// tool/system folders are not mods: they never reach the library, so they
    /// cannot become a character group. Shell INIs and archived copies inside a
    /// real mod neither classify it.
    #[test]
    fn skips_what_is_not_a_mod() {
        let root = temp_mods_dir();

        write_file(
            &root.join("Real Mod/mod.ini"),
            "[TextureOverrideVelinaFace]\nhash = 19ead1b7\n",
        );
        write_file(&root.join("Real Mod/desktop.ini"), "[.ShellClassInfo]\n");
        write_file(
            &root.join("Real Mod/Ellen.ini.bak"),
            "; Ellen Joe\n; Ellen Joe\n",
        );
        write_file(&root.join("Leftover Dump/body_diffuse.dds"), "stub");
        write_file(
            &root.join("ShaderFixes/fix.ini"),
            "[ShaderOverride]\nhash = feedface\n",
        );
        write_file(&root.join("StreamingAssets.zip"), "stub");

        let result = scan(&root, |_| {}).expect("scan");

        assert_eq!(result.mods.len(), 1);
        assert_eq!(result.mods[0].folder_name, "Real Mod");
        assert_eq!(result.mods[0].character, "Velina Airgid");

        fs::remove_dir_all(&root).ok();
    }

    /// A manual choice lives in the sidecar and survives a rescan, even when
    /// the folder name and the INI hashes point at another character.
    #[test]
    fn a_manual_category_survives_a_rescan() {
        let root = temp_mods_dir();

        write_file(
            &root.join("EllenMod/mod.ini"),
            "[TextureOverrideVelinaFace]\nhash = 19ead1b7\n",
        );

        let first = scan(&root, |_| {}).expect("first scan");
        assert_eq!(first.mods[0].character, "Velina Airgid");
        assert!(!first.mods[0].character_manual);

        crate::mods::actions::set_character(&root, "EllenMod", Some("Nova Quill"))
            .expect("set character");

        let second = scan(&root, |_| {}).expect("rescan");
        assert_eq!(second.mods[0].character, "Nova Quill");
        assert!(second.mods[0].character_manual);

        // Clearing the choice hands the mod back to automatic detection.
        crate::mods::actions::set_character(&root, "EllenMod", None).expect("clear character");

        let third = scan(&root, |_| {}).expect("third scan");
        assert_eq!(third.mods[0].character, "Velina Airgid");
        assert!(!third.mods[0].character_manual);

        fs::remove_dir_all(&root).ok();
    }

    /// Two equally strong resource names tie: never a coin flip.
    #[test]
    fn two_resource_names_that_tie_are_uncategorized() {
        let root = temp_mods_dir();

        write_file(
            &root.join("Outfit 01/mod.ini"),
            "[TextureOverrideBody]\nshader = ps\n",
        );
        write_file(&root.join("Outfit 01/GracebodyA.dds"), "stub");
        write_file(&root.join("Outfit 01/PiperbodyA.dds"), "stub");

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Uncategorized");

        fs::remove_dir_all(&root).ok();
    }

    /// An explicit sidecar label is still never replaced by content.
    #[test]
    fn a_sidecar_label_beats_ini_content() {
        let root = temp_mods_dir();

        write_file(
            &root.join("Outfit 01/mod.ini"),
            "; Ellen Joe summer dress\n[TextureOverrideEllenBody]\nshader = ps\n",
        );
        write_file(&root.join("Outfit 01/.zzmm.json"), r#"{"character":"Zhu Yuan"}"#);

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].character, "Zhu Yuan");
        assert!(!result.mods[0].character_inferred);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn disabled_inis_inside_enabled_mods_do_not_conflict() {
        let root = temp_mods_dir();

        write_file(
            &root.join("ModA/mod.ini"),
            "[TextureOverrideBody]\nhash = deadbeef\n",
        );
        write_file(
            &root.join("ModB/mod.ini"),
            "[TextureOverrideOther]\nhash = 12345678\n",
        );
        write_file(
            &root.join("ModB/DISABLED_BACKUP_mod.ini"),
            "[TextureOverrideBody]\nhash = deadbeef\n",
        );

        let result = scan(&root, |_| {}).expect("scan");
        assert!(
            result.conflicts.is_empty(),
            "DISABLED*.ini backups are ignored by ZZMI and must not conflict: {:?}",
            result.conflicts
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn utf8_bom_ini_parses_first_section_hashes() {
        let root = temp_mods_dir();
        let path = root.join("BomMod/mod.ini");
        fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"[TextureOverrideBody]\nhash = cafe1234\n");
        fs::write(&path, bytes).expect("write bom");

        let result = scan(&root, |_| {}).expect("scan");
        assert_eq!(result.mods[0].hashes, vec!["cafe1234".to_string()]);

        fs::remove_dir_all(&root).ok();
    }
}
