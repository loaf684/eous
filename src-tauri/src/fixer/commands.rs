//! Tauri commands for the mod fixer. Thin wrappers: all the work happens on a
//! blocking thread so a large Mods folder never stalls the webview.
//!
//! The ignore list lives in one JSON file in the app config folder
//! (`fixer::store`), the per-mod undo snapshots in `fixer-undo` beside it
//! (`fixer::undo`). Commands read them before a scan/apply and write them after
//! an apply, an ignore toggle or an undo; nothing outside those folders is
//! touched by ignoring a mod.
//!
//! Scan and apply use [`Database::load_active`]: the signed, verified database
//! installed in the config folder when one exists, otherwise the bundled asset.

use std::path::Path;

use tauri::State;

use crate::error::{AppError, AppResult};
use crate::fixer::database::Database;
use crate::fixer::db_update::{self, FixerDatabaseStatus};
use crate::fixer::model::{
    FixerApplyResult, FixerIgnoredEntry, FixerScanResult, FixerStateView, FixerUndoResult,
};
use crate::fixer::ops;
use crate::fixer::store::{self, IgnoreSet};
use crate::settings::model::Settings;
use crate::state::AppState;
use crate::util::unix_now;

/// The hash database and its INI rewrites were built for Zenless Zone Zero, the
/// one game a project publishes patch data for. For any other game every scan
/// would find nothing and an apply would be a no-op dressed as a fix, so the
/// fixer answers plainly instead (see [`crate::games::GameProfile::fixer`]).
fn ensure_fixable_game() -> AppResult<()> {
    let game = crate::api::active_game();
    if game.fixer {
        Ok(())
    } else {
        Err(AppError::FixerUnsupportedGame(game.game.to_string()))
    }
}

/// Read-only scan of a Mods folder: nothing is written, not even a snapshot.
/// INIs the ignore list covers whole are counted, not listed.
#[tauri::command]
pub async fn fixer_scan(
    state: State<'_, AppState>,
    mods_dir: String,
) -> AppResult<FixerScanResult> {
    ensure_fixable_game()?;
    let config_dir = state.paths.config_dir.clone();
    let game_id = crate::api::active_game().id;
    blocking(move || {
        let ignored = IgnoreSet::from_state(&store::load(&store::path_in(&config_dir, game_id)));
        let database = Database::load_active(&config_dir);
        ops::scan(Path::new(&mods_dir), &ignored, &database)
    })
    .await
}

/// Rewrite the named INIs. With `snapshot`, the pre-fix bytes of every file
/// written are stored as its mod's single undo snapshot, replacing the previous
/// one; without it, a stale snapshot for a written mod is dropped.
/// Ignored files are left alone.
#[tauri::command]
pub async fn fixer_apply(
    state: State<'_, AppState>,
    mods_dir: String,
    ini_paths: Vec<String>,
    snapshot: bool,
) -> AppResult<FixerApplyResult> {
    ensure_fixable_game()?;
    let config_dir = state.paths.config_dir.clone();
    let game_id = crate::api::active_game().id;
    blocking(move || {
        let ignored = IgnoreSet::from_state(&store::load(&store::path_in(&config_dir, game_id)));
        let database = Database::load_active(&config_dir);
        ops::apply(
            Path::new(&mods_dir),
            &config_dir,
            game_id,
            &ini_paths,
            snapshot,
            &ignored,
            &database,
        )
    })
    .await
}

/// Put one mod back from its undo snapshot - the state right before its most
/// recent fix. Files that come back are consumed; the rest stay restorable.
#[tauri::command]
pub async fn fixer_undo(
    state: State<'_, AppState>,
    mods_dir: String,
    folder: String,
) -> AppResult<FixerUndoResult> {
    if folder.trim().is_empty() {
        return Err(AppError::InvalidModFolder(folder));
    }

    let config_dir = state.paths.config_dir.clone();
    let game_id = crate::api::active_game().id;
    blocking(move || ops::undo(Path::new(&mods_dir), &config_dir, game_id, &folder)).await
}

/// The ignore list and the mods an undo can still put back, for the Mod Fixer
/// page. Reads disk only: whether a snapshot is still there is answered per
/// call, not cached.
#[tauri::command]
pub async fn fixer_state(state: State<'_, AppState>) -> AppResult<FixerStateView> {
    ensure_fixable_game()?;
    let config_dir = state.paths.config_dir.clone();
    let game_id = crate::api::active_game().id;
    blocking(move || {
        Ok(store::view(
            &config_dir,
            game_id,
            &store::load(&store::path_in(&config_dir, game_id)),
        ))
    })
    .await
}

/// Add or remove an ignore entry: a whole mod (`ini_path` and `key` absent),
/// one INI (`key` absent), or one recommendation (`key` set).
///
/// This never touches a mod's INI, so ignoring anything is reversible and the
/// file stops being fixed from the next scan on.
#[tauri::command]
pub async fn fixer_ignore(
    state: State<'_, AppState>,
    folder: String,
    ini_path: Option<String>,
    key: Option<String>,
    label: String,
    ignored: bool,
) -> AppResult<FixerStateView> {
    if key.is_some() && ini_path.is_none() {
        return Err(AppError::IniPath(
            "a recommendation ignore needs the ini path it belongs to".to_string(),
        ));
    }
    if folder.trim().is_empty() {
        return Err(AppError::InvalidModFolder(folder));
    }

    let config_dir = state.paths.config_dir.clone();
    let game_id = crate::api::active_game().id;
    blocking(move || {
        let state_file = store::path_in(&config_dir, game_id);
        let mut persisted = store::load(&state_file);
        let entry = FixerIgnoredEntry {
            folder,
            ini_path,
            key,
            label,
            ignored_at: unix_now(),
        };

        store::set_ignored(&mut persisted, entry, ignored);
        store::save(&state_file, &persisted)?;
        log::info!("Fixer ignore list updated ({ignored})");

        Ok(store::view(&config_dir, game_id, &persisted))
    })
    .await
}

/// The active database's version/provenance plus the last check/install state.
/// Reads disk only; no network request.
#[tauri::command]
pub async fn fixer_database_status(state: State<'_, AppState>) -> AppResult<FixerDatabaseStatus> {
    ensure_fixable_game()?;
    let config_dir = state.paths.config_dir.clone();
    let settings = settings_snapshot(&state)?;
    blocking(move || status_now(&config_dir, &settings)).await
}

/// Check the signed fixer-database feed.
///
/// `manual` bypasses both the six-hour throttle and the auto-update switch. An
/// automatic check (launch) does nothing when the switch is off, and installs a
/// verified newer database when it is on. A network, signature, schema or
/// version failure is reported in the returned status; the previous database
/// stays active either way.
#[tauri::command]
pub async fn fixer_database_check(
    state: State<'_, AppState>,
    manual: bool,
) -> AppResult<FixerDatabaseStatus> {
    ensure_fixable_game()?;
    let config_dir = state.paths.config_dir.clone();
    let settings = settings_snapshot(&state)?;
    let _guard = state.database_lock.lock().await;

    let stored_path = db_update::state_path_in(&config_dir);
    let stored = blocking({
        let path = stored_path.clone();
        move || Ok(db_update::load_state(&path))
    })
    .await?;

    if !db_update::auto_check_due(manual, settings.fixer_auto_update, &stored) {
        log::debug!("Fixer database automatic check skipped (disabled or recent)");
        return blocking(move || status_now(&config_dir, &settings)).await;
    }

    let (active_version, active_game) = blocking({
        let config = config_dir.clone();
        move || {
            let database = Database::load_active(&config);
            Ok((database.version(), database.source().game_version.clone()))
        }
    })
    .await?;

    match db_update::fetch_manifest().await {
        Ok(manifest) => {
            blocking({
                let path = stored_path.clone();
                let manifest = manifest.clone();
                move || Ok(db_update::record_check(&path, stored, Ok(manifest)))
            })
            .await?;

            if !manual
                && settings.fixer_auto_update
                && db_update::is_upgrade(&manifest, active_version, &active_game)
            {
                install_verified(&config_dir, manifest).await?;
            }
        }
        Err(error) => {
            blocking(move || Ok(db_update::record_check(&stored_path, stored, Err(error)))).await?;
        }
    }

    blocking(move || status_now(&config_dir, &settings)).await
}

/// Download, verify, stage and activate the published database.
///
/// This is the **Update fixer database** button: always available, even when
/// automatic checks are disabled. It never installs an older or equal version.
#[tauri::command]
pub async fn fixer_database_update(state: State<'_, AppState>) -> AppResult<FixerDatabaseStatus> {
    ensure_fixable_game()?;
    let config_dir = state.paths.config_dir.clone();
    let settings = settings_snapshot(&state)?;
    let _guard = state.database_lock.lock().await;

    let stored_path = db_update::state_path_in(&config_dir);
    let (active_version, active_game) = blocking({
        let config = config_dir.clone();
        move || {
            let database = Database::load_active(&config);
            Ok((database.version(), database.source().game_version.clone()))
        }
    })
    .await?;

    let manifest = match db_update::fetch_manifest().await {
        Ok(manifest) => manifest,
        Err(error) => {
            let stored = blocking({
                let path = stored_path.clone();
                move || Ok(db_update::load_state(&path))
            })
            .await?;
            blocking(move || Ok(db_update::record_check(&stored_path, stored, Err(error)))).await?;
            return blocking(move || status_now(&config_dir, &settings)).await;
        }
    };

    let stored = blocking({
        let path = stored_path.clone();
        let manifest = manifest.clone();
        move || Ok(db_update::record_check(&path, db_update::load_state(&path), Ok(manifest)))
    })
    .await?;
    let _ = stored;

    if !db_update::is_upgrade(&manifest, active_version, &active_game) {
        log::info!(
            "Fixer database v{} is not newer than the active v{active_version}; nothing to install",
            manifest.database_version
        );
        return blocking(move || status_now(&config_dir, &settings)).await;
    }

    install_verified(&config_dir, manifest).await?;
    blocking(move || status_now(&config_dir, &settings)).await
}

/// Download, verify, stage, back up and activate one manifest. Records both
/// success and failure in the state file; never returns a DB error just because
/// an update failed.
async fn install_verified(
    config_dir: &Path,
    manifest: db_update::Manifest,
) -> AppResult<()> {
    let config = config_dir.to_path_buf();
    let version = manifest.database_version;

    match db_update::download_verified(&manifest).await {
        Ok(bytes) => {
            let activated = blocking({
                let config = config.clone();
                move || Ok(db_update::activate(&config, &bytes, version))
            })
            .await?;

            let state_path = db_update::state_path_in(&config);
            blocking(move || {
                match activated {
                    Ok(()) => {
                        let state = db_update::load_state(&state_path);
                        db_update::record_installed(&state_path, state, version);
                    }
                    Err(error) => {
                        let state = db_update::load_state(&state_path);
                        db_update::record_install_error(&state_path, state, error);
                    }
                }
                Ok(())
            })
            .await?;
        }
        Err(error) => {
            let state_path = db_update::state_path_in(&config);
            blocking(move || {
                let state = db_update::load_state(&state_path);
                db_update::record_install_error(&state_path, state, error);
                Ok(())
            })
            .await?;
        }
    }

    Ok(())
}

fn settings_snapshot(state: &State<'_, AppState>) -> AppResult<Settings> {
    state
        .settings
        .read()
        .map_err(|_| AppError::StateLock)
        .map(|settings| settings.clone())
}

fn status_now(config_dir: &Path, settings: &Settings) -> AppResult<FixerDatabaseStatus> {
    let database = Database::load_active(config_dir);
    let state = db_update::load_state(&db_update::state_path_in(config_dir));
    Ok(db_update::view(&database, &state, settings))
}

async fn blocking<T, F>(work: F) -> AppResult<T>
where
    F: FnOnce() -> AppResult<T> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| AppError::Task(error.to_string()))?
}