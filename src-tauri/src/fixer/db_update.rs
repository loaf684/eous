//! Signed, versioned fixer-database updates.
//!
//! The release workflow translates upstream fix data into `database.json`,
//! wraps it in a domain-separated envelope and signs it with the repository's
//! release key. This module is the consumer:
//!
//! 1. `fixer-db.json` (small metadata) and its `.sig` are fetched, bounded and
//!    verified before anything else;
//! 2. a newer `databaseVersion` downloads `database.json` and `.sig`, checks the
//!    size, SHA-256 and minisign signature, then validates the strict schema;
//! 3. the payload is written to a staging file, re-parsed, the previous active
//!    database is copied to `fixer-db.backup.json`, and only then is the staged
//!    file renamed over `fixer-db.json`.
//!
//! Anything offline, unsignable, malformed, older or structurally invalid keeps
//! the previous database active. The bundled asset remains the final fallback.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::AppResult;
use crate::fixer::database::{self, Database};
use crate::fixer::schema;
use crate::fixer::verify;
use crate::ini_parser::text;
use crate::settings::model::Settings;
use crate::util::unix_now;

/// The feed lives on a separate `fixer-db` release. The workflow creates it
/// with `make_latest: false`, so it cannot steal the app updater's
/// `releases/latest/download/latest.json` URL.
pub const MANIFEST_URL: &str = concat!(
    "https://github.com/loaf684/zzmm/releases/download/fixer-db/fixer-db.json"
);
const MANIFEST_SIG_URL: &str = concat!(
    "https://github.com/loaf684/zzmm/releases/download/fixer-db/fixer-db.json.sig"
);
const DATABASE_URL: &str = concat!(
    "https://github.com/loaf684/zzmm/releases/download/fixer-db/database.json"
);
const DATABASE_SIG_URL: &str = concat!(
    "https://github.com/loaf684/zzmm/releases/download/fixer-db/database.json.sig"
);

pub const AUTO_CHECK_INTERVAL_SECS: u64 = 6 * 60 * 60;

const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_SIGNATURE_BYTES: usize = 16 * 1024;
const MANIFEST_SCHEMA: u32 = 1;
const STATE_SCHEMA: u32 = 1;
const STATE_FILE: &str = "fixer-db-state.json";

/// Metadata for one published database.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub database_version: u64,
    pub game_version: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    pub ref_date: String,
    pub size: u64,
    pub sha256: String,
}

/// Persisted check/install state. Never holds the database itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredState {
    #[serde(default = "state_schema")]
    pub version: u32,
    #[serde(default)]
    pub last_attempt_at: Option<u64>,
    #[serde(default)]
    pub last_success_at: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub latest_database_version: Option<u64>,
    #[serde(default)]
    pub latest_game_version: Option<String>,
    #[serde(default)]
    pub latest_ref: Option<String>,
    #[serde(default)]
    pub latest_ref_date: Option<String>,
    #[serde(default)]
    pub installed_at: Option<u64>,
    #[serde(default)]
    pub installed_version: Option<u64>,
}

fn state_schema() -> u32 {
    STATE_SCHEMA
}

impl Default for StoredState {
    fn default() -> Self {
        Self {
            version: STATE_SCHEMA,
            last_attempt_at: None,
            last_success_at: None,
            last_error: None,
            latest_database_version: None,
            latest_game_version: None,
            latest_ref: None,
            latest_ref_date: None,
            installed_at: None,
            installed_version: None,
        }
    }
}

/// What the Fixer page shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixerDatabaseStatus {
    pub repo: String,
    /// Importer whose game this database covers: the hash data is Zenless Zone
    /// Zero's, so the Fixer page is honest about which profile can use it.
    pub game: &'static str,
    pub active_version: u64,
    pub active_schema_version: u32,
    /// `bundled` or `installed`.
    pub active_origin: &'static str,
    pub active_ref: String,
    pub active_ref_date: String,
    pub active_game_version: String,
    pub characters: u32,
    pub hash_count: u32,
    pub latest_version: Option<u64>,
    pub latest_game_version: Option<String>,
    pub latest_ref: Option<String>,
    pub latest_ref_date: Option<String>,
    pub last_attempt_at: Option<u64>,
    pub last_success_at: Option<u64>,
    pub last_error: Option<String>,
    pub installed_version: Option<u64>,
    pub last_installed_at: Option<u64>,
    pub auto_update: bool,
    /// `unchecked`, `current`, `available`, `incompatible` or `error`.
    pub status: &'static str,
    pub auto_check_interval_secs: u64,
}

/// `<config dir>/fixer-db-state.json`.
pub fn state_path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(STATE_FILE)
}

pub fn load_state(path: &Path) -> StoredState {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|error| {
            log::warn!(
                "{} is not valid fixer database state ({error}); starting fresh",
                path.display()
            );
            StoredState::default()
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => StoredState::default(),
        Err(error) => {
            log::warn!("Could not read {}: {error}", path.display());
            StoredState::default()
        }
    }
}

pub fn save_state(path: &Path, state: &StoredState) -> AppResult<()> {
    let json = serde_json::to_string_pretty(state)?;
    text::write_atomic(path, json.as_bytes())
}

pub fn is_stale(state: &StoredState) -> bool {
    state.last_attempt_at.map_or(true, |attempt| {
        unix_now().saturating_sub(attempt) >= AUTO_CHECK_INTERVAL_SECS
    })
}

/// A manual check always runs. An automatic one runs only when the user kept
/// automatic updates on and the six-hour throttle has elapsed.
pub fn auto_check_due(manual: bool, auto_update: bool, state: &StoredState) -> bool {
    manual || (auto_update && is_stale(state))
}

pub fn view(database: &Database, state: &StoredState, settings: &Settings) -> FixerDatabaseStatus {
    let source = database.source();
    let latest = state.latest_database_version;
    let active = database.version();
    // A failed latest attempt is the headline even when an earlier success had
    // seen a newer version: the user needs to know the check failed now.
    let failed_last = state.last_error.is_some()
        && state.last_attempt_at.unwrap_or(0) > state.last_success_at.unwrap_or(0);
    let status = if failed_last {
        "error"
    } else {
        // The status must agree with `is_upgrade`, or the panel keeps offering
        // an update the install path refuses (a higher build number for an
        // older game version would show "available" forever).
        match (latest, state.latest_game_version.as_deref()) {
            (None, _) => "unchecked",
            (Some(version), Some(game)) => {
                if is_upgrade_versions(version, game, active, &source.game_version) {
                    "available"
                } else if version > active {
                    // Newer build, but for a game version the installer rejects.
                    "incompatible"
                } else {
                    "current"
                }
            }
            // A version with no recorded game version cannot be judged
            // installable; the next check fills the game version in.
            (Some(_), None) => "current",
        }
    };

    FixerDatabaseStatus {
        repo: source.repo.clone(),
        game: crate::games::DEFAULT_GAME,
        active_version: active,
        active_schema_version: database.schema_version(),
        active_origin: database.origin().as_str(),
        active_ref: source.git_ref.clone(),
        active_ref_date: source.ref_date.clone(),
        active_game_version: source.game_version.clone(),
        characters: database.character_count(),
        hash_count: database.hash_count(),
        latest_version: latest,
        latest_game_version: state.latest_game_version.clone(),
        latest_ref: state.latest_ref.clone(),
        latest_ref_date: state.latest_ref_date.clone(),
        last_attempt_at: state.last_attempt_at,
        last_success_at: state.last_success_at,
        last_error: state.last_error.clone(),
        installed_version: state.installed_version,
        last_installed_at: state.installed_at,
        auto_update: settings.fixer_auto_update,
        status,
        auto_check_interval_secs: AUTO_CHECK_INTERVAL_SECS,
    }
}

pub fn validate_manifest(manifest: &Manifest) -> Result<(), String> {
    if manifest.schema_version != MANIFEST_SCHEMA {
        return Err(format!(
            "unsupported manifest schema {}",
            manifest.schema_version
        ));
    }
    if manifest.database_version == 0 {
        return Err("manifest databaseVersion must be positive".to_string());
    }
    if !schema::is_game_version(&manifest.game_version) {
        return Err("manifest gameVersion is not major.minor".to_string());
    }
    if !schema::is_exact_hash(&manifest.git_ref, 40) {
        return Err("manifest ref is not a 40-hex commit".to_string());
    }
    if !schema::is_date(&manifest.ref_date) {
        return Err("manifest refDate is not YYYY-MM-DD".to_string());
    }
    if manifest.size == 0 || manifest.size > schema::MAX_DATABASE_BYTES as u64 {
        return Err("manifest size is outside the accepted range".to_string());
    }
    if !schema::is_exact_hash(&manifest.sha256, 64) {
        return Err("manifest sha256 is not a lowercase 64-hex digest".to_string());
    }
    Ok(())
}

/// True when the manifest is a genuine upgrade. The database version is
/// monotonic, and a payload may not target an older game version than the
/// active one even if its build number is higher.
pub fn is_upgrade(manifest: &Manifest, active_version: u64, active_game: &str) -> bool {
    is_upgrade_versions(
        manifest.database_version,
        &manifest.game_version,
        active_version,
        active_game,
    )
}

/// The upgrade rule the install path and the status view share: a payload is
/// installable only when its database version is strictly higher and its game
/// version is not older than the active database's.
pub fn is_upgrade_versions(
    candidate_version: u64,
    candidate_game: &str,
    active_version: u64,
    active_game: &str,
) -> bool {
    let candidate_game = schema::game_version_tuple(candidate_game);
    let active_game = schema::game_version_tuple(active_game);
    candidate_version > active_version
        && matches!((candidate_game, active_game), (Some(candidate), Some(active)) if candidate >= active)
}

/// Fetch and verify the small manifest. This is the only network call a check
/// makes.
pub async fn fetch_manifest() -> Result<Manifest, String> {
    let signature = get_text_limited(MANIFEST_SIG_URL, MAX_SIGNATURE_BYTES, false).await?;
    let bytes = get_bytes_limited(MANIFEST_URL, MAX_MANIFEST_BYTES, false).await?;
    verify::verify_payload(verify::MANIFEST_PREFIX, &bytes, &signature)?;

    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("the fixer database manifest is malformed: {error}"))?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

/// Download and fully verify a database. Nothing is written here.
pub async fn download_verified(manifest: &Manifest) -> Result<Vec<u8>, String> {
    let signature = get_text_limited(DATABASE_SIG_URL, MAX_SIGNATURE_BYTES, true).await?;
    let bytes = get_bytes_limited(DATABASE_URL, schema::MAX_DATABASE_BYTES, true).await?;

    if bytes.len() as u64 != manifest.size {
        return Err(format!(
            "the downloaded database is {} bytes; the manifest says {}",
            bytes.len(),
            manifest.size
        ));
    }
    verify::verify_payload(verify::DATABASE_PREFIX, &bytes, &signature)?;

    let digest = format!("{:x}", Sha256::digest(&bytes));
    if digest != manifest.sha256 {
        return Err("the downloaded database does not match the manifest digest".to_string());
    }

    let file = schema::validate_document(&bytes)?;
    if file.database_version != manifest.database_version {
        return Err(format!(
            "the signed database is v{} but the manifest says v{}",
            file.database_version, manifest.database_version
        ));
    }
    if file.source.git_ref != manifest.git_ref || file.source.game_version != manifest.game_version {
        return Err("the signed database source does not match the manifest".to_string());
    }

    log::info!(
        "Fixer database v{} verified ({} hashes, game {})",
        file.database_version,
        file.hash_count,
        file.source.game_version
    );
    Ok(bytes)
}

/// Stage, re-validate, back up the previous database and atomically activate.
///
/// The previous active file is copied to `fixer-db.backup.json` before the
/// rename. A failure at any step leaves the previous active database in place.
pub fn activate(config_dir: &Path, bytes: &[u8], expected_version: u64) -> Result<(), String> {
    fs::create_dir_all(config_dir).map_err(|error| format!("cannot create config dir: {error}"))?;

    let staged = database::staged_path_in(config_dir);
    let active = database::path_in(config_dir);
    let backup = database::backup_path_in(config_dir);

    // Parse before touching the filesystem so a bad payload cannot even leave a
    // staging file behind.
    let file = schema::validate_document(bytes)?;
    if file.database_version != expected_version {
        return Err(format!(
            "staged database v{} does not match the expected v{expected_version}",
            file.database_version
        ));
    }

    {
        let mut handle = fs::File::create(&staged)
            .map_err(|error| format!("cannot create the staging file: {error}"))?;
        handle
            .write_all(bytes)
            .and_then(|_| handle.sync_all())
            .map_err(|error| {
                let _ = fs::remove_file(&staged);
                format!("cannot write the staging file: {error}")
            })?;
    }

    // Re-read the staged bytes: the file that activates is exactly the file that
    // was validated, not an in-memory buffer that could have diverged.
    let staged_bytes = match fs::read(&staged) {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = fs::remove_file(&staged);
            return Err(format!("cannot read back the staging file: {error}"));
        }
    };
    if let Err(error) = schema::validate_document(&staged_bytes) {
        let _ = fs::remove_file(&staged);
        return Err(format!("the staged database failed validation: {error}"));
    }

    let had_active = active.is_file();
    if had_active {
        if let Err(error) = fs::copy(&active, &backup) {
            let _ = fs::remove_file(&staged);
            return Err(format!("cannot back up the previous database: {error}"));
        }
        // Keep the backup durable before the activation rename.
        if let Ok(handle) = fs::File::open(&backup) {
            let _ = handle.sync_all();
        }
    }

    if let Err(error) = fs::rename(&staged, &active) {
        let _ = fs::remove_file(&staged);
        // A failed rename leaves the previous file untouched on Windows. If it
        // did not, restore the backup explicitly.
        if had_active && !active.is_file() {
            let _ = fs::copy(&backup, &active);
        }
        return Err(format!("cannot activate the new database: {error}"));
    }

    // Final read-back through the same loader the fixer uses.
    match Database::load_active(config_dir) {
        database if database.is_installed() && database.version() == expected_version => {}
        _ => {
            if had_active {
                let _ = fs::copy(&backup, &active);
            } else {
                let _ = fs::remove_file(&active);
            }
            return Err("the activated database did not load; the previous one was restored".into());
        }
    }

    log::info!(
        "Fixer database activated: v{expected_version} ({} bytes, backup: {})",
        bytes.len(),
        if had_active { "yes" } else { "none" }
    );
    Ok(())
}

/// Record a check attempt. State writes are best effort so a read-only config
/// folder still shows the result for this session.
pub fn record_check(path: &Path, mut state: StoredState, result: Result<Manifest, String>) -> StoredState {
    state.version = STATE_SCHEMA;
    state.last_attempt_at = Some(unix_now());

    match result {
        Ok(manifest) => {
            state.last_success_at = state.last_attempt_at;
            state.last_error = None;
            state.latest_database_version = Some(manifest.database_version);
            state.latest_game_version = Some(manifest.game_version);
            state.latest_ref = Some(manifest.git_ref);
            state.latest_ref_date = Some(manifest.ref_date);
        }
        Err(error) => {
            log::warn!("Fixer database check failed: {error}");
            state.last_error = Some(error);
        }
    }

    if let Err(error) = save_state(path, &state) {
        log::warn!("Could not save {}: {error}", path.display());
    }
    state
}

pub fn record_installed(path: &Path, mut state: StoredState, version: u64) -> StoredState {
    state.installed_at = Some(unix_now());
    state.installed_version = Some(version);
    state.last_error = None;
    if let Err(error) = save_state(path, &state) {
        log::warn!("Could not save {}: {error}", path.display());
    }
    state
}

pub fn record_install_error(path: &Path, mut state: StoredState, error: String) -> StoredState {
    log::warn!("Fixer database update failed: {error}");
    state.last_error = Some(error);
    if let Err(save_error) = save_state(path, &state) {
        log::warn!("Could not save {}: {save_error}", path.display());
    }
    state
}

async fn get_bytes_limited(url: &str, max_bytes: usize, download: bool) -> Result<Vec<u8>, String> {
    let client = if download {
        crate::api::client::download_client().map_err(|error| error.to_string())?
    } else {
        crate::api::client::client().map_err(|error| error.to_string())?
    };

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| format!("could not reach the fixer database feed: {error}"))?;

    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            404 => "no fixer database has been published yet".to_string(),
            status => format!("the fixer database feed answered HTTP {status}"),
        });
    }
    if let Some(length) = response.content_length() {
        if length > max_bytes as u64 {
            return Err(format!("the feed payload is larger than {max_bytes} bytes"));
        }
    }

    // Count the bytes as they arrive instead of trusting the response: a server
    // that omits or lies about Content-Length must not be able to grow this
    // buffer without bound. The pre-check above is only a fast path.
    let mut response = response;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("the fixer database response was cut short: {error}"))?
    {
        if body.len() + chunk.len() > max_bytes {
            return Err(format!("the feed payload is larger than {max_bytes} bytes"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn get_text_limited(url: &str, max_bytes: usize, download: bool) -> Result<String, String> {
    let bytes = get_bytes_limited(url, max_bytes, download).await?;
    String::from_utf8(bytes).map_err(|_| "the feed response is not UTF-8".to_string())
}

/// Convenience for tests: a manifest for a payload.
#[cfg(test)]
pub fn manifest_for(bytes: &[u8], version: u64, game: &str, git_ref: &str) -> Manifest {
    Manifest {
        schema_version: MANIFEST_SCHEMA,
        database_version: version,
        game_version: game.to_string(),
        git_ref: git_ref.to_string(),
        ref_date: "2026-11-21".to_string(),
        size: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zzmm-fixer-db-update-{}-{label}",
            std::process::id()
        ));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn document(version: u64, hash: &str, game: &str) -> Vec<u8> {
        let mut document: Value =
            serde_json::from_str(include_str!("../../assets/zzz-mod-fixer/database.json"))
                .expect("asset");
        document["databaseVersion"] = serde_json::json!(version);
        document["source"]["gameVersion"] = serde_json::json!(game);
        document["hashCommands"] = serde_json::json!({
            hash: {
                "character": "Test",
                "label": "Test entry",
                "commands": [
                    { "cmd": "update_hash", "args": { "new_hash": "deadbeef" } }
                ]
            }
        });
        document["hashCount"] = serde_json::json!(1);
        document["characters"] = serde_json::json!(1);
        document["commands"] = serde_json::json!({ "used": ["update_hash"], "bufferPass": [] });
        serde_json::to_vec(&document).expect("json")
    }

    #[test]
    fn a_manual_check_bypasses_the_switch_but_an_automatic_one_does_not() {
        let mut stale = StoredState::default();
        assert!(auto_check_due(true, false, &stale), "manual always works");
        assert!(!auto_check_due(false, false, &stale), "disabled suppresses auto");
        assert!(auto_check_due(false, true, &stale), "never checked is due");

        stale.last_attempt_at = Some(unix_now());
        assert!(!auto_check_due(false, true, &stale), "throttled");
        assert!(auto_check_due(true, true, &stale), "manual ignores the throttle");
    }

    #[test]
    fn only_a_higher_version_is_an_upgrade() {
        let bytes = document(2, "0123abcd", "3.3");
        let manifest = manifest_for(&bytes, 2, "3.3", &"a".repeat(40));
        assert!(validate_manifest(&manifest).is_ok());
        assert!(is_upgrade(&manifest, 1, "3.0"));
        assert!(!is_upgrade(&manifest, 2, "3.3"), "equal versions are not an upgrade");
        assert!(!is_upgrade(&manifest, 3, "3.3"));
        assert!(!is_upgrade(&manifest, 1, "3.4"), "no game-version downgrade");
    }

    #[test]
    fn the_upgrade_rule_covers_the_four_status_cases() {
        // candidate_version, candidate_game, active_version, active_game.
        assert!(!is_upgrade_versions(2, "3.3", 2, "3.3"), "equal version");
        assert!(!is_upgrade_versions(1, "3.3", 2, "3.3"), "older version");
        assert!(
            !is_upgrade_versions(3, "3.2", 2, "3.3"),
            "a higher build for an older game version is not installable"
        );
        assert!(is_upgrade_versions(3, "3.3", 2, "3.3"), "genuine newer version");
        assert!(is_upgrade_versions(3, "3.4", 2, "3.3"), "a newer game version installs");
    }

    #[test]
    fn malformed_or_code_like_manifests_are_rejected() {
        let bytes = document(2, "0123abcd", "3.3");
        let good = manifest_for(&bytes, 2, "3.3", &"a".repeat(40));

        let mut bad = good.clone();
        bad.database_version = 0;
        assert!(validate_manifest(&bad).is_err());

        let mut bad = good.clone();
        bad.sha256 = "nothex".to_string();
        assert!(validate_manifest(&bad).is_err());

        let mut bad = good.clone();
        bad.git_ref = "short".to_string();
        assert!(validate_manifest(&bad).is_err());

        let mut value = serde_json::to_value(&good).expect("json");
        value["script"] = serde_json::json!("print(1)");
        let parsed: Result<Manifest, _> = serde_json::from_value(value);
        assert!(parsed.is_err(), "unknown code-like key must be rejected");
    }

    #[test]
    fn activation_backs_up_the_previous_database_and_is_atomic_on_failure() {
        let dir = temp_dir("activate");
        let v2 = document(2, "0123abcd", "3.3");
        let v3 = document(3, "0123abce", "3.3");

        activate(&dir, &v2, 2).expect("first activation");
        assert_eq!(Database::load_active(&dir).version(), 2);
        assert!(!database::backup_path_in(&dir).exists());

        activate(&dir, &v3, 3).expect("second activation");
        assert_eq!(Database::load_active(&dir).version(), 3);
        assert!(database::backup_path_in(&dir).exists());
        let backup = fs::read(database::backup_path_in(&dir)).expect("backup");
        assert_eq!(schema::validate_document(&backup).expect("backup").database_version, 2);

        // A corrupt candidate must not touch the active or backup file.
        let before_active = fs::read(database::path_in(&dir)).expect("active");
        let before_backup = fs::read(database::backup_path_in(&dir)).expect("backup");
        assert!(activate(&dir, b"{ not a database", 4).is_err());
        assert_eq!(fs::read(database::path_in(&dir)).expect("active"), before_active);
        assert_eq!(fs::read(database::backup_path_in(&dir)).expect("backup"), before_backup);
        assert!(!database::staged_path_in(&dir).exists(), "no staging file is left");

        // A version mismatch must be refused before writing anything.
        assert!(activate(&dir, &v3, 9).is_err());
        assert_eq!(Database::load_active(&dir).version(), 3);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_check_keeps_the_last_known_version_and_active_database() {
        let dir = temp_dir("state");
        let state_path = state_path_in(&dir);
        let v2 = document(2, "0123abcd", "3.3");
        activate(&dir, &v2, 2).expect("activate");

        let mut state = StoredState::default();
        state.latest_database_version = Some(2);
        let state = record_check(&state_path, state, Err("offline".to_string()));

        assert_eq!(state.latest_database_version, Some(2));
        assert_eq!(state.last_error.as_deref(), Some("offline"));
        assert_eq!(Database::load_active(&dir).version(), 2);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn status_reports_available_current_and_error_clearly() {
        let bundled = Database::bundled();
        let settings = Settings::default();
        let active_game = bundled.source().game_version.clone();
        let mut state = StoredState::default();
        assert_eq!(view(bundled, &state, &settings).status, "unchecked");

        state.latest_database_version = Some(bundled.version() + 1);
        state.latest_game_version = Some(active_game.clone());
        assert_eq!(view(bundled, &state, &settings).status, "available");

        state.latest_database_version = Some(bundled.version());
        assert_eq!(view(bundled, &state, &settings).status, "current");

        // A higher build for an older game version: `is_upgrade` refuses it, so
        // the status must not offer it either.
        state.latest_database_version = Some(bundled.version() + 1);
        state.latest_game_version = Some("3.2".to_string());
        assert_eq!(view(bundled, &state, &settings).status, "incompatible");

        // A version with no game version cannot be judged installable.
        state.latest_database_version = Some(bundled.version() + 1);
        state.latest_game_version = None;
        assert_eq!(view(bundled, &state, &settings).status, "current");

        state.latest_database_version = None;
        state.latest_game_version = None;
        state.last_attempt_at = Some(10);
        state.last_error = Some("offline".to_string());
        assert_eq!(view(bundled, &state, &settings).status, "error");

        // A failed latest attempt outranks a newer version an earlier success saw.
        state.latest_database_version = Some(bundled.version() + 1);
        state.last_attempt_at = Some(20);
        state.last_success_at = Some(5);
        assert_eq!(view(bundled, &state, &settings).status, "error");
    }

    #[test]
    fn the_status_never_offers_an_update_the_install_path_refuses() {
        let bundled = Database::bundled();
        let settings = Settings::default();
        let active = bundled.version();
        let active_game = bundled.source().game_version.clone();

        for (version, game) in [
            (active, active_game.clone()),
            (active.saturating_sub(1), active_game.clone()),
            (active + 1, "0.1".to_string()),
            (active + 1, active_game.clone()),
        ] {
            let mut state = StoredState::default();
            state.latest_database_version = Some(version);
            state.latest_game_version = Some(game.clone());
            let status = view(bundled, &state, &settings).status;
            let installable = is_upgrade_versions(version, &game, active, &active_game);
            assert_eq!(
                status == "available",
                installable,
                "v{version} for game {game}: status {status} disagrees with is_upgrade"
            );
            assert!(
                installable || status != "available",
                "an installable update must never be hidden"
            );
        }
    }

    #[test]
    fn the_manifest_round_trips_without_losing_the_pin() {
        let bytes = document(2, "0123abcd", "3.3");
        let manifest = manifest_for(&bytes, 2, "3.3", &"a".repeat(40));
        let value = serde_json::to_value(&manifest).expect("manifest");
        let parsed: Manifest = serde_json::from_value(value).expect("manifest");
        assert_eq!(parsed.git_ref, "a".repeat(40));
        assert_eq!(parsed.size, bytes.len() as u64);
    }

    #[test]
    fn refuses_a_feed_body_larger_than_the_cap() {
        // 4 MiB with no Content-Length, so the streamed count is the only
        // bound; the old code buffered the whole body before comparing sizes.
        let body_len = 4 * 1024 * 1024;
        let (url, server) = crate::api::test_http::serve_once(vec![b'x'; body_len], None);

        let error = tauri::async_runtime::block_on(get_bytes_limited(&url, 4 * 1024, false))
            .expect_err("an oversized feed body must be refused");

        assert!(error.contains("larger than"), "{error}");
        let served = server.join().expect("server");
        assert!(
            served < body_len,
            "the capped read must stop early; the server sent {served} of {body_len} bytes"
        );
    }
}
