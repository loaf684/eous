//! Community model assets.
//!
//! `leotorrez/ZZ-Model-Importer-Assets` publishes the game's own per-component
//! data: `PlayerCharacterData/<Character>/<Component>Diffuse.dds`, the vanilla
//! position/index dumps (`-vb0=<hash>.txt`, `-ib=<hash>.txt`) and a `hash.json`
//! per entity that maps a component to its buffer and texture hashes.
//!
//! A mod ships only what it replaces, so the preview has nothing to paint the
//! parts a mod leaves to the game (a face, a vanilla body, a tail it only
//! re-geometries). This module keeps a local copy of that index, fetched from
//! the repository the user points at — the files are never bundled with ZZMM,
//! and nothing is written into the game folder.
//!
//! Sync is pinned to a commit: the head of `main` is read once, the file tree
//! for that commit is stored (so later lookups can download one file on demand
//! from `raw.githubusercontent.com`), and every `hash.json` is downloaded.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

pub mod index;

use crate::api::client;
use crate::error::{AppError, AppResult};

/// Upstream repository. Pinned by commit, never by branch, so a build of a
/// preview is reproducible and a mid-sync upstream change cannot mix versions.
const REPO: &str = "leotorrez/ZZ-Model-Importer-Assets";
const BRANCH: &str = "main";
const API: &str = "https://api.github.com";
const RAW: &str = "https://raw.githubusercontent.com";

/// Top-level folders that hold one directory per entity.
const ENTITY_ROOTS: [&str; 4] = [
    "PlayerCharacterData",
    "BangbooData",
    "NPCData",
    "MiscellaneousData",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelAssetsStatus {
    /// True once a commit's index is on disk.
    pub synced: bool,
    /// Commit the local copy was pinned to.
    pub commit: Option<String>,
    /// Unix seconds of the last successful sync.
    pub synced_at: Option<u64>,
    /// Entities found in that commit's tree, alphabetical.
    pub characters: Vec<String>,
    /// Where the copy lives (the app's config folder).
    pub dir: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StateFile {
    commit: Option<String>,
    synced_at: Option<u64>,
    characters: Vec<String>,
}

/// Where the synced copy lives. Public so the preview can hand the same folder
/// to [`index::AssetIndex`].
pub fn assets_dir(app: &AppHandle) -> AppResult<PathBuf> {
    Ok(app.path().app_config_dir()?.join("model-assets"))
}

/// Commit the local copy is pinned to, when it has been synced.
pub fn pinned_commit(dir: &Path) -> Option<String> {
    read_state(dir).commit
}

/// Download one file of the pinned commit into the local copy, unless it is
/// already there. Returns the local path.
pub async fn ensure_file(dir: &Path, commit: &str, relative: &str) -> AppResult<PathBuf> {
    let target = dir.join(relative);
    if target.is_file() {
        return Ok(target);
    }

    let client = client::client()?;
    let response = client
        .get(raw_url(commit, relative))
        .send()
        .await
        .map_err(|error| AppError::Network(format!("Could not fetch {relative}: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::Network(format!(
            "GitHub answered {} for {relative}.",
            response.status()
        )));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| AppError::Network(format!("Could not read {relative}: {error}")))?;

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&target, &bytes)?;
    Ok(target)
}

fn state_file(dir: &Path) -> PathBuf {
    dir.join("state.json")
}

fn tree_file(dir: &Path) -> PathBuf {
    dir.join("tree.json")
}

fn read_state(dir: &Path) -> StateFile {
    fs::read_to_string(state_file(dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn status_of(dir: &Path) -> ModelAssetsStatus {
    let state = read_state(dir);
    ModelAssetsStatus {
        synced: state.commit.is_some() && dir.is_dir(),
        commit: state.commit,
        synced_at: state.synced_at,
        characters: state.characters,
        dir: dir.to_string_lossy().to_string(),
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

/// The `hash.json` indexes are what the preview resolves against; everything
/// else (textures, buffer dumps) stays remote until a part needs it.
fn hash_index(path: &str) -> bool {
    path.ends_with("/hash.json") || path == "hash.json"
}

/// Entity folders in the tree: `PlayerCharacterData/<Name>/…` → `<Name>`.
fn entity_names(paths: &[String]) -> Vec<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for path in paths {
        let mut segments = path.split('/');
        let Some(root) = segments.next() else {
            continue;
        };
        if !ENTITY_ROOTS.contains(&root) {
            continue;
        }
        if let Some(name) = segments.next() {
            if !name.is_empty() {
                names.insert(name.to_string());
            }
        }
    }
    names.into_iter().collect()
}

fn raw_url(commit: &str, path: &str) -> String {
    format!("{RAW}/{REPO}/{commit}/{path}")
}

/// Head commit of `main`, as the single request a status refresh costs.
async fn head_commit() -> AppResult<String> {
    let client = client::client()?;
    let url = format!("{API}/repos/{REPO}/commits/{BRANCH}");
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|error| AppError::Network(format!("Could not reach GitHub: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::Network(format!(
            "GitHub answered {} for the asset repository.",
            response.status()
        )));
    }
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|error| AppError::Network(format!("Readable JSON expected: {error}")))?;
    body.get("sha")
        .and_then(|value| value.as_str())
        .filter(|sha| !sha.is_empty())
        .map(str::to_string)
        .ok_or_else(|| AppError::Network("The asset repository returned no commit.".into()))
}

async fn tree_paths(commit: &str) -> AppResult<Vec<String>> {
    let client = client::client()?;
    let url = format!("{API}/repos/{REPO}/git/trees/{commit}?recursive=1");
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|error| AppError::Network(format!("Could not read the file tree: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::Network(format!(
            "GitHub answered {} for the asset tree.",
            response.status()
        )));
    }
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|error| AppError::Network(format!("Readable JSON expected: {error}")))?;
    let paths = body
        .get("tree")
        .and_then(|tree| tree.as_array())
        .map(|entries| {
            entries
                .iter()
                .filter(|entry| entry.get("type").and_then(|kind| kind.as_str()) == Some("blob"))
                .filter_map(|entry| entry.get("path").and_then(|path| path.as_str()))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if paths.is_empty() {
        return Err(AppError::Network(
            "The asset repository returned an empty file tree.".into(),
        ));
    }
    Ok(paths)
}

#[tauri::command]
pub async fn model_assets_status(app: AppHandle) -> AppResult<ModelAssetsStatus> {
    Ok(status_of(&assets_dir(&app)?))
}

/// Bring the local index up to the head commit of the upstream repository.
///
/// `force` re-downloads even when the pin already matches, which is what the
/// UI's "re-sync" does after a corrupted copy.
#[tauri::command]
pub async fn sync_model_assets(app: AppHandle, force: bool) -> AppResult<ModelAssetsStatus> {
    let dir = assets_dir(&app)?;
    let state = read_state(&dir);
    let commit = head_commit().await?;

    if !force && state.commit.as_deref() == Some(commit.as_str()) && dir.is_dir() {
        log::info!("Model assets already at {commit}");
        return Ok(status_of(&dir));
    }

    let paths = tree_paths(&commit).await?;
    fs::create_dir_all(&dir)?;
    fs::write(tree_file(&dir), serde_json::to_vec(&paths)?)?;

    let client = client::client()?;
    let mut downloaded = 0usize;
    for path in paths.iter().filter(|path| hash_index(path)) {
        let response = match client.get(raw_url(&commit, path)).send().await {
            Ok(response) => response,
            // One unreadable index must not cost the whole sync; the preview
            // only needs the entities it is asked about.
            Err(error) => {
                log::warn!("Skipping {path}: {error}");
                continue;
            }
        };
        if !response.status().is_success() {
            log::warn!("Skipping {path}: HTTP {}", response.status());
            continue;
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| AppError::Network(format!("Could not read {path}: {error}")))?;
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, &bytes)?;
        downloaded += 1;
    }

    let state = StateFile {
        commit: Some(commit.clone()),
        synced_at: Some(now_seconds()),
        characters: entity_names(&paths),
    };
    fs::write(state_file(&dir), serde_json::to_vec_pretty(&state)?)?;
    log::info!(
        "Model assets synced at {commit}: {downloaded} indexes, {} entities",
        state.characters.len()
    );
    Ok(status_of(&dir))
}

#[cfg(test)]
mod tests {
    use super::{entity_names, hash_index, raw_url};

    #[test]
    fn only_hash_indexes_are_downloaded_up_front() {
        assert!(hash_index("PlayerCharacterData/Yidhari/hash.json"));
        assert!(hash_index("hash.json"));
        assert!(!hash_index("PlayerCharacterData/Yidhari/YidhariBodyADiffuse.dds"));
        assert!(!hash_index("PlayerCharacterData/Yidhari/YidhariBodyA-vb0=1a2b.txt"));
        assert!(!hash_index("PlayerCharacterData/Yidhari/hash.json.bak"));
    }

    #[test]
    fn entities_come_from_the_known_roots() {
        let paths = vec![
            "PlayerCharacterData/Yidhari/YidhariBodyADiffuse.dds".to_string(),
            "PlayerCharacterData/Yidhari/hash.json".to_string(),
            "BangbooData/Amillion/hash.json".to_string(),
            "SkillData/Whatever/x.txt".to_string(),
            "README.md".to_string(),
        ];
        assert_eq!(
            entity_names(&paths),
            vec!["Amillion".to_string(), "Yidhari".to_string()]
        );
    }

    #[test]
    fn raw_urls_pin_the_commit() {
        assert_eq!(
            raw_url("abc123", "PlayerCharacterData/X/hash.json"),
            "https://raw.githubusercontent.com/leotorrez/ZZ-Model-Importer-Assets/abc123/PlayerCharacterData/X/hash.json"
        );
    }
}