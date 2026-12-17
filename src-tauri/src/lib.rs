mod api;
mod error;
mod fixer;
mod games;
mod ini_parser;
mod installer;
mod mesh_loader;
mod mods;
mod settings;
mod state;
mod texture;
mod updater;
mod util;
mod window_state;

use std::path::Path;

use tauri::{Manager, Wry};
use tauri_plugin_log::{Target, TargetKind};

use crate::settings::{commands, paths, store};
use crate::state::AppState;

/// File + console logging. The log directory is the platform app-log directory
/// (on Windows: %LOCALAPPDATA%\<identifier>\logs).
fn logger() -> tauri::plugin::TauriPlugin<Wry> {
    tauri_plugin_log::Builder::new()
        .clear_targets()
        .target(Target::new(TargetKind::LogDir {
            file_name: Some("eous".into()),
        }))
        .target(Target::new(TargetKind::Stdout))
        .level(log::LevelFilter::Info)
        .max_file_size(5 * 1024 * 1024)
        .build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    let mut builder = tauri::Builder::default()
        .plugin(logger())
        .plugin(tauri_plugin_dialog::init())
        // Restores position/size/maximized on launch and saves them on close.
        // Visibility is deliberately not persisted: the window is created
        // hidden and shown only after the clamp below.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::POSITION
                        | tauri_plugin_window_state::StateFlags::MAXIMIZED,
                )
                .build(),
        )
        // Must be registered after window-state so the saved geometry is
        // restored before it is clamped into the current work area.
        .plugin(window_state::clamp_plugin())
        .setup(|app| {
            let paths = paths::AppPaths::resolve(app.handle())?;
            store::ensure_config_dir(&paths)?;
            texture::set_cache_dir(paths.config_dir.join("cache").join("preview-textures"));

            // Synced character portraits live under the config folder and are
            // served through the asset protocol, like mod thumbnails.
            let icons_dir = mods::character_map::icons_dir(&paths.config_dir);
            if let Err(error) = std::fs::create_dir_all(&icons_dir) {
                log::warn!(
                    "Could not create the character icon folder {}: {error}",
                    icons_dir.display()
                );
            }
            if let Err(error) = mods::asset_scope::allow(app.handle(), &icons_dir) {
                log::warn!("Could not grant character icon access: {error}");
            }

            let settings = store::load(&paths.settings_file);

            // Browse, search and the category sync are keyed to one game; the
            // saved profile decides which before the first command runs.
            api::set_active_game(&settings.game);

            log::info!(
                "Eous {} starting — config: {}, logs: {}",
                app.package_info().version,
                paths.config_dir.display(),
                paths.log_dir.display()
            );
            match &settings.mods_dir {
                Some(dir) => {
                    log::info!("Mods directory configured: {dir}");
                    // Preview images are served through the asset protocol, whose
                    // scope is granted at runtime because the folder is user-chosen.
                    if let Err(error) = mods::asset_scope::allow(app.handle(), Path::new(dir)) {
                        log::warn!("Could not grant thumbnail access to {dir}: {error}");
                    }
                }
                None => log::info!("No mods directory configured yet"),
            }

            // Character categories: load the persisted mapping (or the bundled
            // baseline) before any command runs, so the first browse page can
            // resolve names, then refresh in the background when it is due. The
            // refresh never blocks startup and a failure keeps the loaded map.
            let character_map = mods::character_map::load(&paths.config_dir);
            if mods::character_map::is_stale(&character_map) {
                let config_dir = paths.config_dir.clone();
                tauri::async_runtime::spawn(async move {
                    mods::character_map::refresh(&config_dir, false).await;
                });
            }

            app.manage(AppState::new(paths, settings));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::validate_mods_dir,
            commands::choose_mods_folder,
            commands::detect_mods_dirs,
            commands::set_active_game,
            mods::commands::scan_mods,
            mods::commands::set_mod_enabled,
            mods::commands::set_mod_favorite,
            mods::commands::set_mod_tags,
            mods::commands::save_mod_preview_bytes,
            mods::commands::bulk_delete_mods,
            mods::commands::bulk_set_mod_character,
            mods::commands::bulk_add_mod_tag,
            mods::commands::apply_mod_states,
            mods::commands::set_mod_character,
            mods::commands::list_character_categories,
            mods::commands::delete_mod,
            mods::commands::open_mod_folder,
            mods::commands::get_mod_details,
            mods::commands::set_mod_notes,
            mods::commands::rename_mod,
            mods::commands::change_mod_preview,
            mods::commands::open_external_url,
            mods::commands::list_loadouts,
            mods::commands::save_loadout,
            mods::commands::save_loadout_from_selection,
            mods::commands::delete_loadout,
            mods::commands::apply_loadout,
            mods::commands::scan_library_health,
            installer::commands::install_archives,
            installer::commands::pick_mod_folders,
            installer::commands::pick_mod_archives,
            installer::commands::cancel_install,
            api::commands::browse_gamebanana,
            api::commands::get_gamebanana_mod,
            api::commands::get_gamebanana_categories,
            api::commands::get_game_icons,
            api::commands::browse_gamebanana_rails,
            api::commands::get_character_map,
            api::commands::sync_character_map,
            api::commands::install_gamebanana_mod,
            api::commands::cancel_gamebanana_install,
            api::commands::check_mod_updates,
            ini_parser::commands::list_mod_ini_files,
            ini_parser::commands::get_mod_hotkeys,
            ini_parser::commands::read_mod_ini,
            ini_parser::commands::save_mod_ini_raw,
            ini_parser::commands::update_ini_setting,
            ini_parser::commands::apply_mod_hotkey_edits,
            ini_parser::commands::scan_hotkey_conflicts,
            mesh_loader::commands::load_mod_preview,
            mesh_loader::commands::load_mod_preview_controls,
            mesh_loader::commands::load_preview_texture_bytes,
            mesh_loader::commands::save_preview_toggles,
            mesh_loader::commands::get_preview_toggles,
            fixer::commands::fixer_scan,
            fixer::commands::fixer_apply,
            fixer::commands::fixer_undo,
            fixer::commands::fixer_state,
            fixer::commands::fixer_ignore,
            fixer::commands::fixer_database_status,
            fixer::commands::fixer_database_check,
            fixer::commands::fixer_database_update,
            updater::check_app_update,
            updater::install_app_update,
        ]);

    // No public key means nothing can be verified, so the updater plugin is not
    // registered at all (it would reject a config without one). The commands
    // read the same config and report `configured: false` before touching it.
    if updater::is_configured(context.config()) {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    let result = builder.run(context);

    // A failed `run` means the event loop never started (usually a missing
    // WebView2 runtime or a broken window config). With `panic = "abort"` an
    // `expect` here would kill the process silently, so log it and exit with a
    // non-zero code that the installer and shells can see.
    if let Err(error) = result {
        log::error!("Eous stopped: {error}");
        std::process::exit(1);
    }
}
