use std::path::Path;

use serde::{Deserialize, Serialize};

pub const METADATA_FILE: &str = ".zzmm.json";

/// Sidecar metadata written by the installer/browser. Every field is optional
/// so older or hand-written files never break scanning.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModMetadata {
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub game_banana_mod_id: Option<u64>,
    #[serde(default)]
    pub game_banana_file_id: Option<u64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub character: Option<String>,
    /// True when `character` is the user's own choice from the mod detail
    /// panel. Manual labels are never re-derived by the scanner, so a rescan
    /// cannot overwrite them; clearing the choice removes the label.
    #[serde(default)]
    pub character_manual: bool,
    #[serde(default)]
    pub version: Option<String>,
    /// Original creator on GameBanana, when the installer knows it.
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub installed_at: Option<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    /// Free-form user notes, edited from the mod detail panel.
    #[serde(default)]
    pub notes: Option<String>,
    /// User-pinned favorite marker.
    #[serde(default)]
    pub favorite: bool,
    /// User-defined tags (e.g. `NSFW`, `Alt`, `WIP`), stored normalized.
    #[serde(default)]
    pub tags: Vec<String>,
}

const MAX_TAG_LENGTH: usize = 32;
const MAX_TAGS_PER_MOD: usize = 20;

/// Trim, strip control characters, cap length/count, and deduplicate tags
/// case-insensitively while preserving the first-seen casing.
pub fn normalize_tags(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for tag in raw {
        let cleaned: String = tag
            .trim()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(MAX_TAG_LENGTH)
            .collect();
        let cleaned = cleaned.trim().to_string();
        if cleaned.is_empty() {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        if seen.insert(lower) {
            out.push(cleaned);
            if out.len() >= MAX_TAGS_PER_MOD {
                break;
            }
        }
    }

    out
}

/// Write the sidecar file atomically so an interrupted install cannot leave a
/// half-written `.zzmm.json` behind.
pub fn write(mod_dir: &Path, metadata: &ModMetadata) -> std::io::Result<()> {
    let path = mod_dir.join(METADATA_FILE);
    let json = serde_json::to_string_pretty(metadata).map_err(std::io::Error::other)?;

    crate::util::write_atomic(&path, json.as_bytes())
}

/// Returns `None` when the file is absent or invalid. Invalid metadata is logged
/// and treated as an unlinked manual mod rather than failing the whole scan.
pub fn read(mod_dir: &Path) -> Option<ModMetadata> {
    let path = mod_dir.join(METADATA_FILE);
    let raw = std::fs::read_to_string(&path).ok()?;

    match serde_json::from_str::<ModMetadata>(&raw) {
        Ok(metadata) => Some(metadata),
        Err(error) => {
            log::warn!("Ignoring invalid {}: {error}", path.display());
            None
        }
    }
}
