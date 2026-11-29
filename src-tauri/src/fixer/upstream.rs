//! Upstream revision awareness for the bundled fixer database.
//!
//! The fixer works offline from `assets/zzz-mod-fixer/database.json`, which is
//! compiled into the binary (`include_str!`). That snapshot comes from
//! [ZZZ-Mod-Fixer](https://github.com/Vonksdesu/ZZZ-Mod-Fixer), whose fix data is
//! **executable Python**: `Source Codes/Assets/PlayerCharacterPYData/*.py`
//! modules loaded with `importlib`. There is no independently consumable fixer
//! data file upstream - the JSON catalog under `ZZZHashIDCharactersDatabase` is
//! a raw per-component hash inventory, not the update/section/buffer commands
//! the fixer executes, and the upstream tools never read it.
//!
//! Downloading and running that Python inside ZZMM would be arbitrary remote
//! code execution, and re-implementing the generator at runtime would still
//! mean interpreting untrusted code. So this module deliberately stops at the
//! safe boundary:
//!
//! - ask the GitHub API for the tracked branch's head revision and the newest
//!   versioned catalog directory (metadata only, bounded and schema-checked);
//! - persist the result in `fixer-upstream.json` with an atomic temp-file +
//!   rename, never touching the bundled database;
//! - report when upstream has moved so a maintainer can port it, while fixing
//!   keeps using the last shipped database offline.
//!
//! `docs/fixer-upstream.md` records the evidence and the reviewed port steps.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AppResult;
use crate::fixer::database::Database;
use crate::ini_parser::text;
use crate::util::unix_now;

/// Upstream repository. `Database::source().repo` carries the same URL in the
/// bundled asset; this constant is the endpoint the check talks to.
pub const UPSTREAM_REPO: &str = "Vonksdesu/ZZZ-Mod-Fixer";

/// Upstream moved active source updates to this branch (its README says `main`
/// now only carries key information). The bundled asset was generated from a
/// `main` commit before that move, so its revision is shown separately.
pub const TRACKED_BRANCH: &str = "gui-version";

/// Versioned hash catalogs are split by resolution. 2048p is the maintained
/// one; listing it gives the newest `Database_<game version>` directory.
pub const CATALOG_RESOLUTION: &str = "2048p";

/// The catalog directory has a handful of version folders. Anything larger is
/// not the shape we expect and is rejected rather than parsed.
const MAX_CATALOG_ENTRIES: usize = 64;

/// GitHub's branch payload is a few hundred bytes plus the embedded commit
/// message. 64 KiB is generous while still bounding what we accept.
const MAX_BRANCH_BODY: usize = 64 * 1024;

/// A directory listing for one resolution is small (one entry per game
/// version). 512 KiB leaves room for GitHub metadata but rejects a payload
/// that is clearly not a listing.
const MAX_CATALOG_BODY: usize = 512 * 1024;

/// Automatic checks run at most this often; the user can always check now.
pub const AUTO_CHECK_INTERVAL_SECS: u64 = 6 * 60 * 60;

const STATE_FILE: &str = "fixer-upstream.json";
const SCHEMA_VERSION: u32 = 1;

/// Persisted check state. Everything network-derived is optional so a failed
/// first check still leaves a readable status, and a corrupt file is replaced
/// by the next check instead of taking the fixer down.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredState {
    #[serde(default = "schema_version")]
    pub version: u32,
    /// Last check attempt, successful or not (Unix seconds).
    #[serde(default)]
    pub last_attempt_at: Option<u64>,
    /// Last check that returned a validated upstream revision.
    #[serde(default)]
    pub last_success_at: Option<u64>,
    /// Human-readable reason the most recent attempt failed.
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub remote_revision: Option<String>,
    #[serde(default)]
    pub remote_commit_date: Option<String>,
    /// Newest `Database_X.Y` directory seen in the upstream catalog listing.
    #[serde(default)]
    pub remote_game_version: Option<String>,
    #[serde(default)]
    pub tracked_branch: Option<String>,
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for StoredState {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            last_attempt_at: None,
            last_success_at: None,
            last_error: None,
            remote_revision: None,
            remote_commit_date: None,
            remote_game_version: None,
            tracked_branch: None,
        }
    }
}

/// What the UI sees. Bundled provenance comes from the compiled database; the
/// remote side comes from the state file. `status` is one of `unchecked`,
/// `current`, `update-available`, `error`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixerUpstreamStatus {
    pub repo: String,
    pub tracked_branch: &'static str,
    pub bundled_ref: String,
    pub bundled_ref_date: String,
    pub bundled_game_version: String,
    pub bundled_license: String,
    pub remote_revision: Option<String>,
    pub remote_commit_date: Option<String>,
    pub remote_game_version: Option<String>,
    pub last_attempt_at: Option<u64>,
    pub last_success_at: Option<u64>,
    pub last_error: Option<String>,
    pub status: &'static str,
    /// True when the bundled database is not the tracked upstream revision.
    /// Upstream data is Python-only, so this means "port required", not
    /// "download available".
    pub port_required: bool,
    pub auto_check_interval_secs: u64,
}

/// A validated branch-head response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRevision {
    pub revision: String,
    pub commit_date: String,
}

/// `<config dir>/fixer-upstream.json`.
pub fn path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(STATE_FILE)
}

/// Read the state file. Missing or unreadable files read as "never checked";
/// the caller never has to fail a fixer scan because this status is absent.
pub fn load(path: &Path) -> StoredState {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return StoredState::default();
        }
        Err(error) => {
            log::warn!("Could not read {}: {error}", path.display());
            return StoredState::default();
        }
    };

    match serde_json::from_str::<StoredState>(&raw) {
        Ok(state) => state,
        Err(error) => {
            log::warn!(
                "{} is not valid JSON ({error}); the next upstream check replaces it",
                path.display()
            );
            StoredState::default()
        }
    }
}

/// Write the state with the project's temp-file + rename. A failed write leaves
/// the previous file untouched; the bundled database is never written at all.
pub fn save(path: &Path, state: &StoredState) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let json = serde_json::to_string_pretty(state)?;
    text::write_atomic(path, json.as_bytes())
}

/// Automatic launch checks are throttled; a manual check bypasses this.
pub fn is_stale(state: &StoredState) -> bool {
    state
        .last_attempt_at
        .map_or(true, |attempt| {
            unix_now().saturating_sub(attempt) >= AUTO_CHECK_INTERVAL_SECS
        })
}

/// The status view for a persisted state, without any network access.
pub fn view(state: &StoredState) -> FixerUpstreamStatus {
    let source = Database::bundled().source();
    let status = classify(state, &source.git_ref);

    FixerUpstreamStatus {
        repo: source.repo.clone(),
        tracked_branch: TRACKED_BRANCH,
        bundled_ref: source.git_ref.clone(),
        bundled_ref_date: source.ref_date.clone(),
        bundled_game_version: source.game_version.clone(),
        bundled_license: source.license.clone(),
        remote_revision: state.remote_revision.clone(),
        remote_commit_date: state.remote_commit_date.clone(),
        remote_game_version: state.remote_game_version.clone(),
        last_attempt_at: state.last_attempt_at,
        last_success_at: state.last_success_at,
        last_error: state.last_error.clone(),
        status,
        port_required: status == "update-available",
        auto_check_interval_secs: AUTO_CHECK_INTERVAL_SECS,
    }
}

fn classify(state: &StoredState, bundled_ref: &str) -> &'static str {
    let has_remote = state.remote_revision.is_some();
    let differs = state
        .remote_revision
        .as_deref()
        .is_some_and(|revision| revision != bundled_ref);

    if differs {
        return "update-available";
    }

    let attempt = state.last_attempt_at.unwrap_or(0);
    let success = state.last_success_at.unwrap_or(0);
    let failed_after_success = state.last_error.is_some() && attempt > success;

    if failed_after_success || (!has_remote && state.last_attempt_at.is_some()) {
        "error"
    } else if has_remote {
        "current"
    } else {
        "unchecked"
    }
}

/// Record one check attempt. Network failure keeps the last good revision and
/// marks the error; the write is best-effort so a read-only config folder still
/// shows the result for this session.
pub fn record(
    path: &Path,
    mut state: StoredState,
    remote: Result<RemoteData, String>,
) -> StoredState {
    state.version = SCHEMA_VERSION;
    state.last_attempt_at = Some(unix_now());
    state.tracked_branch = Some(TRACKED_BRANCH.to_string());

    match remote {
        Ok(data) => {
            let revision_changed =
                state.remote_revision.as_deref() != Some(data.revision.as_str());

            state.last_success_at = state.last_attempt_at;
            state.last_error = None;
            state.remote_revision = Some(data.revision);
            state.remote_commit_date = Some(data.commit_date);

            // Keep the previous catalog version across a transient listing
            // failure, but never pair a new revision with an old catalog.
            if data.game_version.is_some() || revision_changed {
                state.remote_game_version = data.game_version;
            }
        }
        Err(error) => {
            log::warn!("Fixer upstream check failed: {error}");
            state.last_error = Some(error);
        }
    }

    if let Err(error) = save(path, &state) {
        log::warn!(
            "Could not save fixer upstream state to {}: {error}",
            path.display()
        );
    }

    state
}

/// Everything one successful check fetched. All fields are validated before
/// this struct exists.
#[derive(Debug, Clone)]
pub struct RemoteData {
    pub revision: String,
    pub commit_date: String,
    pub game_version: Option<String>,
}

/// Ask GitHub for the tracked branch head and its newest catalog version.
///
/// The revision is the only required part. The catalog listing is best-effort:
/// a repository reorganisation or a rate-limited second call must not turn a
/// good revision check into a total failure.
pub async fn fetch() -> Result<RemoteData, String> {
    let branch_url = format!(
        "https://api.github.com/repos/{UPSTREAM_REPO}/branches/{TRACKED_BRANCH}"
    );
    let payload = get_json_limited(&branch_url, MAX_BRANCH_BODY).await?;
    let revision = parse_branch(&payload, TRACKED_BRANCH)?;

    let catalog_url = format!(
        "https://api.github.com/repos/{UPSTREAM_REPO}/contents/Source%20Codes/ZZZHashIDCharactersDatabase/{CATALOG_RESOLUTION}?ref={}",
        revision.revision
    );

    let game_version = match get_json_limited(&catalog_url, MAX_CATALOG_BODY).await {
        Ok(payload) => match parse_catalog(&payload) {
            Ok(version) => version,
            Err(error) => {
                log::warn!("Upstream fixer catalog listing was rejected: {error}");
                None
            }
        },
        Err(error) => {
            log::warn!("Could not read the upstream fixer catalog listing: {error}");
            None
        }
    };

    log::info!(
        "Fixer upstream: {TRACKED_BRANCH}@{} ({}, catalog {})",
        &revision.revision[..12.min(revision.revision.len())],
        revision.commit_date,
        game_version.as_deref().unwrap_or("unknown")
    );

    Ok(RemoteData {
        revision: revision.revision,
        commit_date: revision.commit_date,
        game_version,
    })
}

async fn get_json_limited(url: &str, max_bytes: usize) -> Result<Value, String> {
    let response = crate::api::client::client()
        .map_err(|error| error.to_string())?
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|error| format!("GitHub could not be reached: {error}"))?;

    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            403 | 429 => {
                "GitHub refused the fixer data check (rate limit or access policy). Try again later."
                    .to_string()
            }
            404 => format!("GitHub has no {TRACKED_BRANCH} branch at {UPSTREAM_REPO}."),
            other => format!("GitHub answered the fixer data check with HTTP {other}."),
        });
    }

    if let Some(length) = response.content_length() {
        if length > max_bytes as u64 {
            return Err(body_too_large(max_bytes));
        }
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|error| format!("GitHub closed the fixer data response: {error}"))?;
    ensure_body_size(bytes.len(), max_bytes)?;

    serde_json::from_slice(&bytes)
        .map_err(|error| format!("GitHub returned an unexpected fixer data response: {error}"))
}

fn ensure_body_size(length: usize, max_bytes: usize) -> Result<(), String> {
    if length > max_bytes {
        Err(body_too_large(max_bytes))
    } else {
        Ok(())
    }
}

fn body_too_large(max_bytes: usize) -> String {
    format!(
        "GitHub returned more than the {} KiB limit for a fixer data response.",
        max_bytes / 1024
    )
}

/// Validate the branch-head payload. Extra fields are ignored; a missing name,
/// a different branch, a non-SHA revision or a malformed date is rejected.
fn parse_branch(value: &Value, expected_branch: &str) -> Result<RemoteRevision, String> {
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .ok_or("GitHub's branch response has no name.")?;
    if name != expected_branch {
        return Err(format!(
            "GitHub returned branch {name:?} while {expected_branch:?} was requested."
        ));
    }

    let revision = value
        .pointer("/commit/sha")
        .and_then(Value::as_str)
        .ok_or("GitHub's branch response has no commit SHA.")?;
    if !is_full_sha(revision) {
        return Err("GitHub's branch response has a malformed commit SHA.".to_string());
    }

    let commit_date = value
        .pointer("/commit/commit/committer/date")
        .and_then(Value::as_str)
        .ok_or("GitHub's branch response has no commit date.")?;
    if !is_commit_date(commit_date) {
        return Err("GitHub's branch response has a malformed commit date.".to_string());
    }

    Ok(RemoteRevision {
        revision: revision.to_ascii_lowercase(),
        commit_date: commit_date.to_string(),
    })
}

fn is_full_sha(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_commit_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.len() == 20
        && bytes.get(4) == Some(&b'-')
        && bytes.get(7) == Some(&b'-')
        && bytes.get(10) == Some(&b'T')
        && value.ends_with('Z')
}

/// Validate the directory listing and pick the highest `Database_<major>.<minor>`
/// numerically (`3.10` beats `3.9`, which lexicographic sorting gets wrong).
fn parse_catalog(value: &Value) -> Result<Option<String>, String> {
    let entries = value
        .as_array()
        .ok_or("The upstream catalog listing is not an array.")?;
    if entries.len() > MAX_CATALOG_ENTRIES {
        return Err(format!(
            "The upstream catalog listing has {} entries; the limit is {MAX_CATALOG_ENTRIES}.",
            entries.len()
        ));
    }

    let mut newest: Option<(u32, u32)> = None;

    for entry in entries {
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .ok_or("An upstream catalog entry has no name.")?;
        if name.is_empty() || name.len() > 128 {
            return Err("An upstream catalog entry has an unreasonable name.".to_string());
        }

        let kind = entry.get("type").and_then(Value::as_str).unwrap_or_default();
        if kind != "dir" {
            continue;
        }

        if let Some(version) = parse_database_version(name) {
            newest = Some(newest.map_or(version, |current| current.max(version)));
        }
    }

    Ok(newest.map(|(major, minor)| format!("{major}.{minor}")))
}

fn parse_database_version(name: &str) -> Option<(u32, u32)> {
    let version = name.strip_prefix("Database_")?;
    let (major, minor) = version.split_once('.')?;
    if major.is_empty()
        || minor.is_empty()
        || !major.bytes().all(|byte| byte.is_ascii_digit())
        || !minor.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }

    let major: u32 = major.parse().ok()?;
    let minor: u32 = minor.parse().ok()?;
    (major <= 999 && minor <= 999).then_some((major, minor))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;

    fn branch_payload(sha: &str, date: &str) -> Value {
        json!({
            "name": "gui-version",
            "commit": {
                "sha": sha,
                "commit": { "committer": { "date": date } }
            }
        })
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zzmm-fixer-upstream-{}-{label}",
            std::process::id()
        ));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn a_valid_branch_payload_is_accepted() {
        let sha = "aac198dad41e0e3fcd7a1ec05e04a1ba2f20c1f4";
        let remote = parse_branch(
            &branch_payload(sha, "2026-11-21T14:34:57Z"),
            "gui-version",
        )
        .expect("valid");

        assert_eq!(remote.revision, sha);
        assert_eq!(remote.commit_date, "2026-11-21T14:34:57Z");
    }

    #[test]
    fn malformed_branch_payloads_are_rejected() {
        let sha = "aac198dad41e0e3fcd7a1ec05e04a1ba2f20c1f4";

        assert!(parse_branch(&branch_payload("abc", "2026-11-21T14:34:57Z"), "gui-version").is_err());
        assert!(parse_branch(&branch_payload(sha, "yesterday"), "gui-version").is_err());
        assert!(parse_branch(&json!({ "name": "main", "commit": { "sha": sha } }), "gui-version").is_err());
        assert!(parse_branch(&json!({ "name": "gui-version" }), "gui-version").is_err());
    }

    #[test]
    fn oversized_responses_are_rejected_before_parsing() {
        assert!(ensure_body_size(1024, 1024).is_ok());
        assert!(ensure_body_size(1025, 1024).is_err());
    }

    #[test]
    fn the_newest_catalog_version_is_chosen_numerically() {
        let payload = json!([
            { "name": "Database_3.9", "type": "dir" },
            { "name": "Database_3.10", "type": "dir" },
            { "name": "Database_2.8", "type": "dir" },
            { "name": "Hash变动日志.txt", "type": "file" }
        ]);

        assert_eq!(parse_catalog(&payload).expect("catalog"), Some("3.10".to_string()));
    }

    #[test]
    fn a_catalog_without_versions_is_empty_not_an_error() {
        let payload = json!([{ "name": "readme.txt", "type": "file" }]);
        assert_eq!(parse_catalog(&payload).expect("catalog"), None);
    }

    #[test]
    fn malformed_or_oversized_catalogs_are_rejected() {
        assert!(parse_catalog(&json!({ "not": "an array" })).is_err());
        assert!(parse_catalog(&json!([{ "type": "dir" }])).is_err());

        let entries: Vec<Value> = (0..=MAX_CATALOG_ENTRIES)
            .map(|index| json!({ "name": format!("Database_3.{index}"), "type": "dir" }))
            .collect();
        assert!(parse_catalog(&json!(entries)).is_err());
    }

    #[test]
    fn status_reports_a_port_when_upstream_moved() {
        let bundled = Database::bundled().source().git_ref.clone();
        let mut state = StoredState::default();
        state.last_attempt_at = Some(1);
        state.last_success_at = Some(1);
        state.remote_revision = Some("f".repeat(40));

        let view = view(&state);
        assert_eq!(view.status, "update-available");
        assert!(view.port_required);
        assert_ne!(view.remote_revision.as_deref(), Some(bundled.as_str()));
    }

    #[test]
    fn status_reports_current_when_the_revision_matches() {
        let bundled = Database::bundled().source().git_ref.clone();
        let mut state = StoredState::default();
        state.last_attempt_at = Some(1);
        state.last_success_at = Some(1);
        state.remote_revision = Some(bundled);

        let view = view(&state);
        assert_eq!(view.status, "current");
        assert!(!view.port_required);
    }

    #[test]
    fn a_failed_first_check_is_an_error_and_a_failed_later_check_keeps_the_revision() {
        let mut failed_once = StoredState::default();
        failed_once.last_attempt_at = Some(10);
        failed_once.last_error = Some("offline".to_string());
        assert_eq!(view(&failed_once).status, "error");

        let mut later_failure = StoredState::default();
        later_failure.last_attempt_at = Some(20);
        later_failure.last_success_at = Some(10);
        later_failure.last_error = Some("offline".to_string());
        later_failure.remote_revision = Some("f".repeat(40));
        let view = view(&later_failure);
        // The useful last-known revision stays visible even though the check failed.
        assert_eq!(view.status, "update-available");
        assert_eq!(view.last_error.as_deref(), Some("offline"));
    }

    #[test]
    fn automatic_checks_are_throttled_but_manual_ones_are_not() {
        let mut fresh = StoredState::default();
        assert!(is_stale(&fresh), "never checked is stale");
        fresh.last_attempt_at = Some(unix_now());
        assert!(!is_stale(&fresh));

        fresh.last_attempt_at = Some(unix_now().saturating_sub(AUTO_CHECK_INTERVAL_SECS + 1));
        assert!(is_stale(&fresh));
    }

    #[test]
    fn state_is_saved_atomically_and_round_trips() {
        let dir = temp_dir("state");
        let path = dir.join(STATE_FILE);

        let mut state = StoredState::default();
        state.last_attempt_at = Some(42);
        state.remote_revision = Some("a".repeat(40));
        save(&path, &state).expect("save");

        let loaded = load(&path);
        assert_eq!(loaded.last_attempt_at, Some(42));
        assert_eq!(loaded.remote_revision, Some("a".repeat(40)));

        let files: Vec<String> = fs::read_dir(&dir)
            .expect("read dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(files, vec![STATE_FILE.to_string()], "no temp file is left behind");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_check_is_persisted_without_dropping_the_last_revision() {
        let dir = temp_dir("failure");
        let path = dir.join(STATE_FILE);

        let mut previous = StoredState::default();
        previous.last_success_at = Some(7);
        previous.remote_revision = Some("b".repeat(40));
        previous.remote_game_version = Some("3.3".to_string());

        let next = record(&path, previous, Err("offline".to_string()));
        assert_eq!(next.last_error.as_deref(), Some("offline"));
        assert_eq!(next.remote_revision, Some("b".repeat(40)));
        assert_eq!(next.remote_game_version.as_deref(), Some("3.3"));

        let loaded = load(&path);
        assert_eq!(loaded.last_error.as_deref(), Some("offline"));
        assert_eq!(loaded.remote_revision, Some("b".repeat(40)));

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_corrupt_state_file_reads_as_never_checked() {
        let dir = temp_dir("corrupt");
        let path = dir.join(STATE_FILE);
        fs::write(&path, "{ not json").expect("seed");

        let state = load(&path);
        assert!(state.last_attempt_at.is_none());
        assert!(state.remote_revision.is_none());

        fs::remove_dir_all(&dir).ok();
    }
}