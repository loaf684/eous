//! Read-only Library Health Check across the active game's `Mods` folder.
//!
//! Flags the most common reasons a mod breaks or disappears in-game:
//! - Active `.ini` `[Resource*]` `filename = …` references whose target file is missing on disk
//! - Active hash conflicts between enabled mods
//! - Outdated hashes that Mod Fixer can repair (for games with a fixer database)
//! - Empty / INI-less folders inside `Mods/` that the loader ignores
//! - Single-child wrapper folders that bury a mod one or more levels deep
//! - Duplicate GameBanana installs sharing the same `gameBananaModId`

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::fixer::database::Database;
use crate::ini_parser::parser;
use crate::mods::scanner::{self, split_disabled};

const MAX_INI_DEPTH: usize = 6;
const MAX_INI_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MISSING_PER_MOD: usize = 5;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HealthKind {
    MissingFile,
    HashConflict,
    FixerNeeded,
    EmptyFolder,
    NestedWrapper,
    DuplicateMod,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthIssue {
    pub id: String,
    pub kind: HealthKind,
    pub severity: HealthSeverity,
    pub folder_name: String,
    pub base_name: String,
    pub display_name: String,
    pub enabled: bool,
    pub title: String,
    pub detail: String,
    pub related_folders: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryHealthReport {
    pub scanned_mods: u32,
    pub error_count: u32,
    pub warning_count: u32,
    pub info_count: u32,
    pub issues: Vec<HealthIssue>,
}

/// Run a read-only diagnostic audit over `mods_dir`.
pub fn scan_health(mods_dir: &Path, config_dir: Option<&Path>) -> AppResult<LibraryHealthReport> {
    if !mods_dir.is_dir() {
        return Err(AppError::ModsDirMissing(mods_dir.display().to_string()));
    }

    let scan = scanner::scan_in(mods_dir, config_dir, |_| {})?;
    let database = if crate::api::active_game().fixer {
        Some(
            config_dir
                .map(Database::load_active)
                .unwrap_or_else(|| Database::bundled().clone()),
        )
    } else {
        None
    };

    let mut issues: Vec<HealthIssue> = Vec::new();
    let mut scanned_folders: HashSet<String> = HashSet::new();
    let mut by_gb_id: HashMap<u64, Vec<&crate::mods::model::InstalledMod>> = HashMap::new();

    // 1. Per-mod checks: missing resource files, fixer-eligible hashes, nested wrappers.
    for mod_entry in &scan.mods {
        scanned_folders.insert(mod_entry.folder_name.to_ascii_lowercase());
        if let Some(gb_id) = mod_entry
            .metadata
            .as_ref()
            .and_then(|meta| meta.game_banana_mod_id)
        {
            by_gb_id.entry(gb_id).or_default().push(mod_entry);
        }

        let mod_path = mods_dir.join(&mod_entry.folder_name);

        // 1a. Missing resource files referenced by active INIs.
        let missing = find_missing_resource_files(&mod_path);
        if !missing.is_empty() {
            let shown: Vec<String> = missing
                .iter()
                .take(MAX_MISSING_PER_MOD)
                .map(|(ini, rel)| format!("{rel} (in {ini})"))
                .collect();
            let extra = missing.len().saturating_sub(MAX_MISSING_PER_MOD);
            let suffix = if extra > 0 {
                format!(" (+{extra} more)")
            } else {
                String::new()
            };
            issues.push(HealthIssue {
                id: format!("missing:{}", mod_entry.folder_name),
                kind: HealthKind::MissingFile,
                severity: HealthSeverity::Error,
                folder_name: mod_entry.folder_name.clone(),
                base_name: mod_entry.base_name.clone(),
                display_name: mod_entry.display_name.clone(),
                enabled: mod_entry.enabled,
                title: format!(
                    "{} missing resource file{}",
                    missing.len(),
                    if missing.len() == 1 { "" } else { "s" }
                ),
                detail: format!("{}{suffix}", shown.join(", ")),
                related_folders: Vec::new(),
            });
        }

        // 1b. Outdated hashes fixable by Mod Fixer.
        if let Some(db) = database.as_ref() {
            let outdated: Vec<&str> = mod_entry
                .hashes
                .iter()
                .filter(|hash| {
                    db.get(hash)
                        .is_some_and(|entry| entry.commands.iter().any(|cmd| cmd.cmd != "log"))
                })
                .map(String::as_str)
                .collect();
            if !outdated.is_empty() {
                issues.push(HealthIssue {
                    id: format!("fixer:{}", mod_entry.folder_name),
                    kind: HealthKind::FixerNeeded,
                    severity: HealthSeverity::Warning,
                    folder_name: mod_entry.folder_name.clone(),
                    base_name: mod_entry.base_name.clone(),
                    display_name: mod_entry.display_name.clone(),
                    enabled: mod_entry.enabled,
                    title: format!(
                        "{} outdated hash{} (Mod Fixer available)",
                        outdated.len(),
                        if outdated.len() == 1 { "" } else { "es" }
                    ),
                    detail: format!(
                        "Run Mod Fixer to update {}",
                        outdated
                            .iter()
                            .take(4)
                            .copied()
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    related_folders: Vec::new(),
                });
            }
        }

        // 1c. Deeply nested wrapper folder (no root INIs and only a single wrapper child).
        if let Some(nested_path) = detect_nested_wrapper(&mod_path) {
            issues.push(HealthIssue {
                id: format!("nested:{}", mod_entry.folder_name),
                kind: HealthKind::NestedWrapper,
                severity: HealthSeverity::Info,
                folder_name: mod_entry.folder_name.clone(),
                base_name: mod_entry.base_name.clone(),
                display_name: mod_entry.display_name.clone(),
                enabled: mod_entry.enabled,
                title: "Nested wrapper folder".to_string(),
                detail: format!(
                    "The mod files live inside a nested folder ({nested_path}); flattening keeps the library tidy."
                ),
                related_folders: Vec::new(),
            });
        }
    }

    // 2. Hash conflicts between enabled mods.
    for conflict in &scan.conflicts {
        if conflict.mods.len() < 2 {
            continue;
        }
        let first = &conflict.mods[0];
        let others: Vec<String> = conflict.mods.iter().map(|m| m.folder_name.clone()).collect();
        let names: Vec<&str> = conflict
            .mods
            .iter()
            .map(|m| m.display_name.as_str())
            .collect();
        issues.push(HealthIssue {
            id: format!("conflict:{}:{}", conflict.hash, first.folder_name),
            kind: HealthKind::HashConflict,
            severity: HealthSeverity::Warning,
            folder_name: first.folder_name.clone(),
            base_name: first.base_name.clone(),
            display_name: names.join(" vs "),
            enabled: true,
            title: format!("Active hash conflict ({})", conflict.hash),
            detail: format!(
                "{} enabled mods override hash {}: {}",
                conflict.mods.len(),
                conflict.hash,
                names.join(", ")
            ),
            related_folders: others,
        });
    }

    // 3. Duplicate GameBanana mod IDs installed side by side.
    for (gb_id, group) in &by_gb_id {
        if group.len() < 2 {
            continue;
        }
        let primary = group[0];
        let related: Vec<String> = group.iter().map(|m| m.folder_name.clone()).collect();
        issues.push(HealthIssue {
            id: format!("duplicate:{gb_id}"),
            kind: HealthKind::DuplicateMod,
            severity: HealthSeverity::Info,
            folder_name: primary.folder_name.clone(),
            base_name: primary.base_name.clone(),
            display_name: primary.display_name.clone(),
            enabled: group.iter().any(|m| m.enabled),
            title: format!("{} copies of GameBanana #{gb_id}", group.len()),
            detail: format!(
                "Multiple folders share this mod ID: {}",
                related.join(", ")
            ),
            related_folders: related,
        });
    }

    // 4. Empty / INI-less folders in `mods_dir` ignored by the scanner.
    if let Ok(entries) = fs::read_dir(mods_dir) {
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let folder_name = entry.file_name().to_string_lossy().to_string();
            let lower = folder_name.trim().to_ascii_lowercase();
            if lower.is_empty()
                || lower.starts_with('.')
                || NON_MOD_FOLDERS.contains(&lower.as_str())
                || scanned_folders.contains(&lower)
            {
                continue;
            }
            let (is_disabled, base_name) = split_disabled(&folder_name);
            if base_name.trim().is_empty() {
                continue;
            }

            issues.push(HealthIssue {
                id: format!("empty:{folder_name}"),
                kind: HealthKind::EmptyFolder,
                severity: HealthSeverity::Warning,
                folder_name: folder_name.clone(),
                base_name: base_name.clone(),
                display_name: base_name,
                enabled: !is_disabled,
                title: "No .ini files found".to_string(),
                detail: "This folder contains no .ini files, so XXMI skips it and it is hidden from Installed."
                    .to_string(),
                related_folders: Vec::new(),
            });
        }
    }

    issues.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let error_count = issues
        .iter()
        .filter(|issue| issue.severity == HealthSeverity::Error)
        .count() as u32;
    let warning_count = issues
        .iter()
        .filter(|issue| issue.severity == HealthSeverity::Warning)
        .count() as u32;
    let info_count = issues
        .iter()
        .filter(|issue| issue.severity == HealthSeverity::Info)
        .count() as u32;

    Ok(LibraryHealthReport {
        scanned_mods: scan.mods.len() as u32,
        error_count,
        warning_count,
        info_count,
        issues,
    })
}

fn find_missing_resource_files(mod_root: &Path) -> Vec<(String, String)> {
    let mut inis = Vec::new();
    collect_active_inis(mod_root, 0, &mut inis);

    let mut missing = Vec::new();
    let mut seen = HashSet::new();

    for ini_path in inis {
        let Ok(meta) = fs::metadata(&ini_path) else {
            continue;
        };
        if meta.len() > MAX_INI_BYTES {
            continue;
        }
        let Ok((content, _)) = crate::ini_parser::text::read(&ini_path) else {
            continue;
        };
        let Some(ini_dir) = ini_path.parent() else {
            continue;
        };
        let ini_rel = ini_path
            .strip_prefix(mod_root)
            .unwrap_or(&ini_path)
            .to_string_lossy()
            .replace('\\', "/");

        let mut in_resource_section = false;
        for line in parser::split_lines(&content) {
            let trimmed = line.text.trim();
            if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
                continue;
            }
            if trimmed.starts_with('[') {
                if let Some(end) = trimmed.find(']') {
                    let section = trimmed[1..end].trim();
                    in_resource_section = section.to_ascii_lowercase().starts_with("resource");
                }
                continue;
            }
            if !in_resource_section {
                continue;
            }
            let uncommented = trimmed.split(';').next().unwrap_or_default().trim();
            let Some((key, value)) = uncommented.split_once('=') else {
                continue;
            };
            if !key.trim().eq_ignore_ascii_case("filename") {
                continue;
            }

            let raw = value.trim().trim_matches('"').trim();
            if raw.is_empty() {
                continue;
            }
            let normalized = raw.replace('\\', "/");
            let candidate = ini_dir.join(&normalized);
            if !candidate.exists() && !exists_case_insensitive(ini_dir, &normalized) {
                let dedup_key = format!("{}|{}", ini_rel.to_ascii_lowercase(), normalized.to_ascii_lowercase());
                if seen.insert(dedup_key) {
                    missing.push((ini_rel.clone(), normalized));
                }
            }
        }
    }

    missing
}

fn exists_case_insensitive(base: &Path, relative: &str) -> bool {
    let mut current = base.to_path_buf();
    for segment in relative.split('/').filter(|part| !part.is_empty()) {
        if segment == "." {
            continue;
        }
        if segment == ".." {
            if !current.pop() {
                return false;
            }
            continue;
        }
        let direct = current.join(segment);
        if direct.exists() {
            current = direct;
            continue;
        }
        let Ok(entries) = fs::read_dir(&current) else {
            return false;
        };
        let matched = entries.flatten().find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(segment)
        });
        match matched {
            Some(entry) => current = entry.path(),
            None => return false,
        }
    }
    current.exists()
}

fn collect_active_inis(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_INI_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            if !name.to_ascii_lowercase().starts_with("disabled") {
                collect_active_inis(&path, depth + 1, out);
            }
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("ini"))
            && scanner::is_active_hotkey_ini(&name)
            && !name.eq_ignore_ascii_case("d3dx_user.ini")
        {
            out.push(path);
        }
    }
}

/// Detect when a mod folder has zero `.ini` files at its root and only a single
/// non-metadata subfolder carrying the mod (e.g. `MyMod/MyMod_v2/mod.ini`).
fn detect_nested_wrapper(mod_root: &Path) -> Option<String> {
    let Ok(entries) = fs::read_dir(mod_root) else {
        return None;
    };

    let mut subdirs = Vec::new();
    let mut has_root_ini = false;
    let mut has_root_data = false;

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            subdirs.push((name, entry.path()));
        } else if file_type.is_file() {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".ini") {
                has_root_ini = true;
            } else if lower.ends_with(".buf") || lower.ends_with(".ib") || lower.ends_with(".dds") {
                has_root_data = true;
            }
        }
    }

    if has_root_ini || has_root_data || subdirs.len() != 1 {
        return None;
    }

    let (only_name, only_path) = &subdirs[0];
    let mut nested_inis = Vec::new();
    collect_active_inis(only_path, 0, &mut nested_inis);
    if nested_inis.is_empty() {
        return None;
    }

    // Only flag when the single child folder looks like a mod wrapper (not a
    // standard resource subfolder like `Textures` or `Buffer`).
    let lower = only_name.to_ascii_lowercase();
    if matches!(lower.as_str(), "textures" | "buffers" | "buffer" | "meshes" | "mesh") {
        return None;
    }

    Some(only_name.clone())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::mods::metadata::{self, ModMetadata};

    fn temp_dir() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("zzmm-health-test-{}-{unique}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn flags_missing_files_conflicts_empty_wrappers_and_duplicates() {
        let root = temp_dir();

        // 1. Mod with missing .dds + .buf referenced in [Resource*]
        let broken = root.join("BrokenMod");
        fs::create_dir_all(&broken).expect("broken");
        fs::write(
            broken.join("mod.ini"),
            "[TextureOverrideBody]\nhash = aabbccdd\n\n[ResourceBodyDiffuse]\nfilename = missing_diffuse.dds\n\n[ResourceBodyPos]\nfilename = present.buf\n",
        )
        .expect("broken ini");
        fs::write(broken.join("present.buf"), b"ok").expect("present buf");
        metadata::write(
            &broken,
            &ModMetadata {
                game_banana_mod_id: Some(999),
                ..Default::default()
            },
        )
        .expect("meta1");

        // 2. Second enabled mod conflicting on aabbccdd and duplicating GB #999
        let conflict = root.join("ConflictMod");
        fs::create_dir_all(&conflict).expect("conflict");
        fs::write(
            conflict.join("mod.ini"),
            "[TextureOverrideBody]\nhash = aabbccdd\n",
        )
        .expect("conflict ini");
        metadata::write(
            &conflict,
            &ModMetadata {
                game_banana_mod_id: Some(999),
                ..Default::default()
            },
        )
        .expect("meta2");

        // 3. Empty folder with no INI
        fs::create_dir_all(root.join("EmptyJunk")).expect("empty");
        fs::write(root.join("EmptyJunk/readme.txt"), b"hello").expect("readme");

        // 4. Nested wrapper folder
        fs::create_dir_all(root.join("Wrapped/InnerMod")).expect("wrapped");
        fs::write(
            root.join("Wrapped/InnerMod/skin.ini"),
            "[TextureOverrideHair]\nhash = 11223344\n",
        )
        .expect("wrapped ini");

        let report = scan_health(&root, None).expect("health scan");
        assert_eq!(report.scanned_mods, 3);
        assert!(report
            .issues
            .iter()
            .any(|i| i.kind == HealthKind::MissingFile && i.folder_name == "BrokenMod"));
        assert!(report
            .issues
            .iter()
            .any(|i| i.kind == HealthKind::HashConflict && i.title.contains("aabbccdd")));
        assert!(report
            .issues
            .iter()
            .any(|i| i.kind == HealthKind::EmptyFolder && i.folder_name == "EmptyJunk"));
        assert!(report
            .issues
            .iter()
            .any(|i| i.kind == HealthKind::NestedWrapper && i.folder_name == "Wrapped"));
        assert!(report
            .issues
            .iter()
            .any(|i| i.kind == HealthKind::DuplicateMod && i.title.contains("#999")));
        assert!(report.error_count >= 1);
        assert!(report.warning_count >= 2);
        assert!(report.info_count >= 2);

        fs::remove_dir_all(&root).ok();
    }
}
