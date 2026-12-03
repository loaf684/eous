//! In-app application updates.
//!
//! The updater is deliberately thin: [`tauri_plugin_updater`] owns the manifest
//! fetch, the download and the signature check (which cannot be disabled), while
//! this module wraps it in app commands and progress events. A build with no
//! configured public key reports itself as unconfigured instead of attempting a
//! check, so an unverifiable package can never be offered for install.

use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

use crate::error::{AppError, AppResult};

/// Progress events consumed by the React update banner.
pub const UPDATE_PROGRESS_EVENT: &str = "update:progress";

/// A check is a small JSON request; a hung GitHub should not block the UI.
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// The installer is tens of megabytes, so the download must not be cut short by
/// the same timeout used for the manifest request.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    /// False when this build has no updater public key baked into its config.
    pub configured: bool,
    pub current_version: String,
    pub available: bool,
    pub version: Option<String>,
    /// The version the release feed advertises, even when it is not newer than
    /// this build. Without it a local (or not-yet-published) build reports
    /// "up to date" for a feed that is simply *older*, which reads as a broken
    /// updater.
    pub latest_version: Option<String>,
    pub notes: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    /// `downloading` while bytes arrive, `installing` once the package is
    /// verified and handed to the NSIS/MSI installer.
    pub stage: &'static str,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: u8,
}

/// Read the updater public key from `plugins.updater.pubkey` in the Tauri
/// config. The same value feeds the plugin, so there is exactly one place to
/// configure the release key.
fn pubkey_from_plugins(plugins: &tauri::utils::config::PluginConfig) -> String {
    plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn config_pubkey(config: &tauri::Config) -> String {
    pubkey_from_plugins(&config.plugins)
}

/// The release feeds from `plugins.updater.endpoints`, in order. The first is
/// the one the plugin consults and the one this module reports on.
fn endpoints_from_plugins(plugins: &tauri::utils::config::PluginConfig) -> Vec<String> {
    plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("endpoints"))
        .and_then(|value| value.as_array())
        .map(|endpoints| {
            endpoints
                .iter()
                .filter_map(|value| value.as_str())
                .map(|url| url.trim().to_string())
                .filter(|url| !url.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The `version` field of a release manifest, if the body is one.
fn manifest_version(body: &[u8]) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_slice(body).ok()?;
    manifest
        .get("version")
        .and_then(|value| value.as_str())
        .map(|version| version.trim().to_string())
        .filter(|version| !version.is_empty())
}

/// What the release feed currently advertises.
///
/// Only read when no update is available: the answer is what lets the panel say
/// "newest published release" when it means it, and "this build is newer than
/// the feed" when a local build would otherwise claim to be up to date. Any
/// failure is silent — it is a label, not the update check itself.
async fn published_version(app: &AppHandle) -> Option<String> {
    let endpoint = endpoints_from_plugins(&app.config().plugins)
        .into_iter()
        .next()?;

    let response = crate::api::client::client()
        .ok()?
        .get(endpoint)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }

    manifest_version(&response.bytes().await.ok()?)
}

/// A build with no public key cannot verify anything, so the plugin is not
/// registered and the commands stay inert instead of failing at startup.
pub fn is_configured(config: &tauri::Config) -> bool {
    !config_pubkey(config).is_empty()
}

fn configured_pubkey(app: &AppHandle) -> String {
    config_pubkey(app.config())
}

fn updater(app: &AppHandle, timeout: Duration) -> AppResult<tauri_plugin_updater::Updater> {
    app.updater_builder()
        .timeout(timeout)
        .build()
        .map_err(|error| AppError::Updater(error.to_string()))
}

/// Ask the release manifest for a newer version.
///
/// `configured: false` is a normal result for local builds: it means the owner
/// has not installed a signing key yet, not that the check failed.
#[tauri::command]
pub async fn check_app_update(app: AppHandle) -> AppResult<AppUpdateInfo> {
    let current_version = app.package_info().version.to_string();

    if configured_pubkey(&app).is_empty() {
        return Ok(AppUpdateInfo {
            configured: false,
            current_version,
            available: false,
            version: None,
            latest_version: None,
            notes: None,
            published_at: None,
        });
    }

    let update = updater(&app, CHECK_TIMEOUT)?
        .check()
        .await
        .map_err(|error| AppError::Updater(error.to_string()))?;

    Ok(match update {
        Some(update) => AppUpdateInfo {
            configured: true,
            current_version,
            available: true,
            latest_version: Some(update.version.clone()),
            version: Some(update.version.clone()),
            notes: update.body.clone(),
            published_at: update.date.map(|date| date.to_string()),
        },
        None => AppUpdateInfo {
            configured: true,
            current_version,
            available: false,
            version: None,
            latest_version: published_version(&app).await,
            notes: None,
            published_at: None,
        },
    })
}

/// Download the published update, verify its signature, then hand it to the
/// Windows installer. The app exits on Windows once the installer starts; the
/// installer relaunches the new build.
#[tauri::command]
pub async fn install_app_update(app: AppHandle) -> AppResult<()> {
    if configured_pubkey(&app).is_empty() {
        return Err(AppError::UpdaterNotConfigured);
    }

    let updater = updater(&app, DOWNLOAD_TIMEOUT)?;
    let update = updater
        .check()
        .await
        .map_err(|error| AppError::Updater(error.to_string()))?
        .ok_or(AppError::NoUpdate)?;

    let progress_app = app.clone();
    let mut downloaded: u64 = 0;
    let mut last_percent: i16 = -1;

    let on_chunk = move |chunk: usize, total: Option<u64>| {
        downloaded = downloaded.saturating_add(chunk as u64);
        let percent = total
            .filter(|total| *total > 0)
            .map(|total| (downloaded.saturating_mul(100) / total).min(100) as u8)
            .unwrap_or(0);

        // One event per percentage point keeps the webview cheap on large files.
        if percent as i16 != last_percent {
            last_percent = percent as i16;
            let _ = progress_app.emit(
                UPDATE_PROGRESS_EVENT,
                UpdateProgress {
                    stage: "downloading",
                    downloaded,
                    total,
                    percent,
                },
            );
        }
    };

    let installing_app = app.clone();
    let on_download_finish = move || {
        let _ = installing_app.emit(
            UPDATE_PROGRESS_EVENT,
            UpdateProgress {
                stage: "installing",
                downloaded: 0,
                total: None,
                percent: 100,
            },
        );
    };

    log::info!(
        "Installing ZZMM {} over {}",
        update.version,
        update.current_version
    );

    // Verification happens inside `download_and_install` before any installer
    // runs; it is not optional.
    update
        .download_and_install(on_chunk, on_download_finish)
        .await
        .map_err(|error| AppError::Updater(error.to_string()))?;

    // Windows exits inside the plugin. This line only runs on platforms that
    // relaunch after install, which ZZMM does not ship.
    log::info!("Updater finished; restart the app to load the new version");
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::{json, Value};
    use tauri::utils::config::PluginConfig;

    use super::{endpoints_from_plugins, manifest_version, pubkey_from_plugins};

    fn plugins(updater: Option<Value>) -> PluginConfig {
        let mut root = HashMap::new();
        if let Some(updater) = updater {
            root.insert("updater".to_string(), updater);
        }
        PluginConfig(root)
    }

    #[test]
    fn missing_updater_config_is_unconfigured() {
        assert!(pubkey_from_plugins(&plugins(None)).is_empty());
    }

    #[test]
    fn missing_or_blank_pubkey_is_unconfigured() {
        assert!(pubkey_from_plugins(&plugins(Some(json!({})))).is_empty());
        assert!(pubkey_from_plugins(&plugins(Some(json!({ "pubkey": "" })))).is_empty());
        assert!(pubkey_from_plugins(&plugins(Some(json!({ "pubkey": "   " })))).is_empty());
        assert!(pubkey_from_plugins(&plugins(Some(json!({ "pubkey": 42 })))).is_empty());
    }

    #[test]
    fn a_configured_pubkey_is_passed_through_trimmed() {
        assert_eq!(
            pubkey_from_plugins(&plugins(Some(
                json!({ "pubkey": "  test-public-key-line  " })
            ))),
            "test-public-key-line"
        );
    }

    /// The updater base64-decodes `plugins.updater.pubkey` and parses the result
    /// as a minisign public key file. This pins the committed value to the
    /// supplied key (both lines) and checks it with the same crate the plugin
    /// verifies packages with.
    #[test]
    fn configured_pubkey_is_the_supplied_minisign_key() {
        use base64::Engine;

        const SUPPLIED: &str = "untrusted comment: minisign public key: 10B56915FDCF001D\nRWQdAM/9FWm1EIU6MHk+Rno/F5ERnrLuZM4+8UDVKL3xRiPiHA6XSYpn\n";

        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let configured = config["plugins"]["updater"]["pubkey"]
            .as_str()
            .expect("plugins.updater.pubkey is configured");

        let decoded = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(configured)
                .expect("pubkey is base64"),
        )
        .expect("pubkey decodes to UTF-8");

        assert_eq!(decoded, SUPPLIED);
        minisign_verify::PublicKey::decode(&decoded).expect("valid minisign public key");
    }

    /// Without this flag the plugin accepts a feed whose `version` is not the
    /// version the artifact was signed for, which lets a tampered manifest pair a
    /// new version number with the signature of an older release.
    #[test]
    fn the_updater_requires_the_signed_version() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();

        assert_eq!(
            config["plugins"]["updater"]["requireSignedVersion"],
            serde_json::json!(true)
        );
    }

    /// The feed's version is what lets the panel tell "newest published release"
    /// from "this build is newer than the feed", so the field has to survive the
    /// manifest's real shape and must never invent a version.
    #[test]
    fn reads_the_version_a_manifest_advertises() {
        assert_eq!(
            manifest_version(br#"{"version":"2.4.0","platforms":{}}"#),
            Some("2.4.0".to_string())
        );
        assert_eq!(
            manifest_version(br#"{"version":"  2.4.0  "}"#),
            Some("2.4.0".to_string())
        );
        // A number, an empty string, a missing field and junk are all "unknown".
        assert_eq!(manifest_version(br#"{"version":2}"#), None);
        assert_eq!(manifest_version(br#"{"version":""}"#), None);
        assert_eq!(manifest_version(br#"{"platforms":{}}"#), None);
        assert_eq!(manifest_version(b"<html>404</html>"), None);
    }

    #[test]
    fn reads_the_release_feeds_in_order() {
        let configured = plugins(Some(json!({
            "endpoints": ["  https://example.com/a.json  ", "", "https://example.com/b.json", 7]
        })));

        assert_eq!(
            endpoints_from_plugins(&configured),
            vec![
                "https://example.com/a.json".to_string(),
                "https://example.com/b.json".to_string()
            ]
        );
        assert!(endpoints_from_plugins(&plugins(None)).is_empty());
        assert!(
            endpoints_from_plugins(&plugins(Some(json!({ "endpoints": "not a list" })))).is_empty()
        );
    }
}