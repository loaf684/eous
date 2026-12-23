mod buffers;
mod controls;
mod textures;
#[cfg(test)]
mod tests;

use self::buffers::*;
use self::controls::*;
use self::textures::*;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use serde::Serialize;
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::ini_parser::commands::collect_ini_files;
use crate::ini_parser::{parser, text};
use crate::mesh_loader::decode;
use crate::mesh_loader::model::{
    MeshPart, MeshPreview, PreviewTexture, PreviewToggle, PreviewToggleValue, RecolorSpec,
};
use crate::mesh_loader::optimize;
use crate::mesh_loader::resources::{self, IniResource};
use crate::mesh_loader::sync::{self, TogglePlan};
use crate::mesh_loader::toggles;
use crate::mesh_loader::variants::{self, Harvest, ToggleState};
use crate::mesh_loader::roles;
use crate::mods::{actions, metadata, scanner};
use crate::state::AppState;
use crate::texture;

const MAX_RESOURCE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PARTS: usize = 96;
const MAX_INIS: usize = 64;

/// Files the loader/manager leaves behind: its own backups (`DISABLED_*`),
/// hand-made copies (`old seed.ini`, `backup ...`), and editor temp files.
/// Merging them adds a second, stale copy of every resource, which stacks
/// duplicate geometry and points textures at removed files.
fn is_ignored_ini_name(name: &str) -> bool {
    let name = name.trim();
    name.starts_with("disabled")
        || name.starts_with("old ")
        || name.starts_with("old_")
        || name.starts_with("old-")
        || name.starts_with("backup")
        || name.starts_with('~')
        || name.ends_with(".bak")
        || name.contains(" - copy")
        || name.contains("_backup")
}

fn mods_dir(state: &AppState) -> AppResult<PathBuf> {
    let dir = state
        .settings
        .read()
        .map_err(|_| AppError::StateLock)?
        .mods_dir
        .clone();

    dir.map(PathBuf::from).ok_or(AppError::NoModsDir)
}

#[tauri::command]
pub async fn load_mod_preview(
    state: State<'_, AppState>,
    folder_name: String,
    toggles: Option<Vec<PreviewToggleValue>>,
    gpu_formats: Option<texture::GpuTextureSupport>,
) -> AppResult<tauri::ipc::Response> {
    let mods = mods_dir(&state)?;
    let config_dir = state.paths.config_dir.clone();

    let payload = tauri::async_runtime::spawn_blocking(move || {
        let preview = build_preview_with_gpu_and_config(
            &mods,
            Some(&config_dir),
            &folder_name,
            toggles,
            false,
            gpu_formats.as_ref(),
        )?;
        preview.to_binary_payload()
    })
    .await
    .map_err(|error| AppError::Task(error.to_string()))??;

    Ok(tauri::ipc::Response::new(payload))
}

/// The prepared bytes for one texture key (raw RGBA or GPU-compressed BCn mip
/// chain), sent straight over Tauri's binary IPC response.
#[tauri::command]
pub async fn load_preview_texture_bytes(key: String) -> AppResult<tauri::ipc::Response> {
    let texture = texture::prepared_texture(&key)
        .ok_or_else(|| AppError::Texture(format!("texture {key} is no longer decoded")))?;

    Ok(tauri::ipc::Response::new(texture.bytes.as_ref().clone()))
}

/// The inputs a deferred control list needs from a preview that is already
/// built: the parsed INIs, their prepared harvest source, the known file-backed
/// resources, and the state they were harvested under.
struct PreviewContext {
    folder: String,
    /// The viewer's explicit choices, already unwrapped: the same list the
    /// preview was built with has to arrive back for the controls to match.
    overrides: Vec<PreviewToggleValue>,
    parsed: Vec<ParsedIni>,
    source: variants::HarvestSource,
    known_resources: HashSet<String>,
    foreign_hashes: HashSet<String>,
    /// Pre-`[Present]` toggle state so `probe_state` always evaluates a clean
    /// steady-state frame (never mid-animation).
    base_state: ToggleState,
    state: ToggleState,
    harvest: Harvest,
}

/// The most recent preview's inputs, kept so the panel can ask for its controls
/// without the model being built twice.
static PREVIEW_CONTEXT: LazyLock<Mutex<Option<PreviewContext>>> =
    LazyLock::new(|| Mutex::new(None));

fn remember_context(context: PreviewContext) {
    *PREVIEW_CONTEXT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(context);
}

/// The switches this mod offers, for a preview the panel has already shown.
///
/// Building the list re-walks every INI once per candidate value, which on a mod
/// with many selectors costs far more than the mesh does. The viewer therefore
/// asks for the model first and for these when they are ready.
#[tauri::command]
pub async fn load_mod_preview_controls(
    state: State<'_, AppState>,
    folder_name: String,
    toggles: Option<Vec<PreviewToggleValue>>,
) -> AppResult<Vec<PreviewToggle>> {
    let mods = mods_dir(&state)?;
    let config_dir = state.paths.config_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let cached = {
            let mut slot = PREVIEW_CONTEXT
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match slot.as_ref() {
                Some(context)
                    if context.folder == folder_name
                        && context.overrides == toggles.clone().unwrap_or_default() =>
                {
                    slot.take()
                }
                _ => None,
            }
        };

        if let Some(context) = cached {
            return Ok(supported_toggles_with_source(
                &context.parsed,
                &context.source,
                &context.base_state,
                &context.state,
                &context.overrides,
                &context.harvest,
                Some(&context.known_resources),
                (!context.foreign_hashes.is_empty()).then_some(&context.foreign_hashes),
            ));
        }

        // The panel asked about a mod that is no longer the one on screen: build
        // its preview again rather than answering with another mod's switches.
        let preview = build_preview_with_gpu_and_config(
            &mods,
            Some(&config_dir),
            &folder_name,
            toggles,
            true,
            None,
        )?;
        Ok(preview.toggles)
    })
    .await
    .map_err(|error| AppError::Task(error.to_string()))?
}

/// A parsed INI: its path relative to the mod root, its absolute path, and the
/// lines that feed both the resource scan and the toggle harvest.
type ParsedIni = (String, PathBuf, Vec<parser::IniLine>);

/// What a save wrote, so the panel can say exactly which values the game will
/// load and which toggles it could not place.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SavedToggles {
    pub file: String,
    pub backup: Option<String>,
    pub written: Vec<String>,
    /// Toggles this mod does not declare (stale panel state, non-numeric value).
    pub missing: Vec<String>,
    /// Toggles declared by more than one INI, so the namespace the loader
    /// keeps them under cannot be decided without guessing.
    pub ambiguous: Vec<String>,
    /// True when the game was running at save time, so a watcher keeps the
    /// values in `d3dx_user.ini` after 3DMigoto rewrites the file.
    pub game_running: bool,
    /// What to keep applied; internal, never sent to the panel.
    #[serde(skip)]
    pub plan: Option<TogglePlan>,
}

/// Persist the preview's toggle choices where the loader reads them, so the
/// game starts with the same outfit the preview shows.
#[tauri::command]
pub async fn save_preview_toggles(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    folder_name: String,
    values: Vec<PreviewToggleValue>,
) -> AppResult<SavedToggles> {
    let mods = mods_dir(&state)?;
    let config_dir = state.paths.config_dir.clone();
    let registry = state.toggle_sync.clone();

    let mut saved = tauri::async_runtime::spawn_blocking(move || {
        write_preview_toggles(&mods, &config_dir, &folder_name, &values)
    })
    .await
    .map_err(|error| AppError::Task(error.to_string()))??;

    // 3DMigoto rewrites `d3dx_user.ini` from its in-memory values while it
    // runs, so a value written now would be clobbered on the next F10/exit.
    // While the game is up, keep re-merging only our keys — bounded, debounced,
    // and reported to the panel if it cannot keep up or the file is locked.
    saved.game_running = sync::game_running();
    if saved.game_running {
        if let Some(plan) = saved.plan.take() {
            sync::arm(&app, &registry, plan);
        }
    }

    Ok(saved)
}

/// The toggle values the app remembers for one mod, what it dropped because the
/// mod no longer declares them, and what it adopted from `d3dx_user.ini`.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PreviewToggleState {
    /// Stored values for this mod, one per declared `$variable`.
    pub values: Vec<PreviewToggleValue>,
    /// Variables dropped from the store because the mod no longer declares
    /// them; they can neither resurface nor be applied.
    pub dropped: Vec<String>,
    /// Variables whose value was adopted from `d3dx_user.ini` because it
    /// predates this store.
    pub migrated: Vec<String>,
    /// The store file the values live in.
    pub file: String,
}

/// The toggle values the app remembers for one mod.
#[tauri::command]
pub async fn get_preview_toggles(
    state: State<'_, AppState>,
    folder_name: String,
) -> AppResult<PreviewToggleState> {
    let mods = mods_dir(&state)?;
    let config_dir = state.paths.config_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        read_preview_toggles(&mods, &config_dir, &folder_name)
    })
    .await
    .map_err(|error| AppError::Task(error.to_string()))?
}

/// Directories the loader's `d3dx_user.ini` / `3DUser.ini` can live in, most
/// specific first: the mod folder, the Mods folder, then the loader root.
fn user_config_dirs(mods: &Path, root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.to_path_buf(), mods.to_path_buf()];
    if let Some(parent) = mods.parent() {
        dirs.push(parent.to_path_buf());
        if let Some(grandparent) = parent.parent() {
            dirs.push(grandparent.to_path_buf());
        }
    }
    dirs
}

fn find_user_ini(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .flat_map(|dir| ["d3dx_user.ini", "3DUser.ini"].map(|name| dir.join(name)))
        .find(|path| path.is_file())
}

/// The mod's non-backup INIs, read once: relative path and parsed lines.
fn parse_mod_inis(root: &Path) -> Vec<(String, Vec<parser::IniLine>)> {
    collect_ini_files(root)
        .into_iter()
        .filter(|(relative, _, _)| {
            let name = relative
                .rsplit('/')
                .next()
                .unwrap_or(relative)
                .to_ascii_lowercase();
            !is_ignored_ini_name(&name)
        })
        .take(MAX_INIS)
        .filter_map(|(relative, path, _size)| {
            let (content, _encoding) = text::read(&path).ok()?;
            Some((relative, parser::split_lines(&content)))
        })
        .collect()
}

/// The `namespace = …` names the mod's INIs declare, in file order.
fn declared_namespaces(parsed: &[(String, Vec<parser::IniLine>)]) -> Vec<String> {
    parsed
        .iter()
        .filter_map(|(_, lines)| variants::namespace_of(lines))
        .collect()
}

/// `(INI relative path, variable)` pairs the mod's `[Constants]` blocks declare.
/// A stored value must still be in this set to be read back or applied.
fn toggle_declarations(root: &Path) -> Vec<(String, String)> {
    let mut declarations = Vec::new();
    for (relative, lines) in parse_mod_inis(root) {
        for name in variants::declared_constants(&lines) {
            declarations.push((relative.clone(), name));
        }
    }
    declarations
}

/// Write each value under the namespace of the INI that declares it:
/// `$\mods\<folder>\<ini>\<var> = <value>` in `d3dx_user.ini`, which the
/// loader reads back on the next start, and remember it in the app store so a
/// switch, a disable or a restart cannot lose it. Only variables this mod
/// itself declares in `[Constants]` are written, and only numeric values, so a
/// stale panel selection cannot invent a variable or push a text value into the
/// file.
fn write_preview_toggles(
    mods: &Path,
    config_dir: &Path,
    folder_name: &str,
    values: &[PreviewToggleValue],
) -> AppResult<SavedToggles> {
    let root = actions::mod_dir(mods, folder_name)?;
    // Texture slots mean different things per loader; the table comes from the
    // loader that owns this Mods folder (`Core/<importer>/*.ini`).
    roles::install(roles::for_mod_root(&root));
    // The folder keeps the `DISABLED_` prefix on disk, but the loader names the
    // persisted namespace after the mod folder itself, so a value survives a
    // disable and a re-enable under one key.
    let (_, base_name) = scanner::split_disabled(folder_name);
    let user_ini = find_user_ini(&user_config_dirs(mods, &root)).ok_or_else(|| {
        AppError::Preview(
            "No d3dx_user.ini or 3DUser.ini was found next to the loader, so there is nowhere the game would read the saved values from."
                .to_string(),
        )
    })?;

    // Only the INIs that declare a variable can name its namespace; a variable
    // from a stale panel is reported, never written.
    let mut parsed = parse_mod_inis(&root);
    // A mod that ships `namespace = …` is keyed under it, not under its
    // deployed path: writing `$\mods\<folder>\…` there reaches nothing.
    let namespaces: HashMap<String, String> = parsed
        .iter()
        .filter_map(|(relative, lines)| {
            variants::namespace_of(lines).map(|namespace| (relative.clone(), namespace))
        })
        .collect();

    let mut entries: Vec<(String, String, String)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    // Declared without `persist` the loader re-initializes these from
    // `[Constants]` on every start and ignores `d3dx_user.ini`, so saving one
    // used to change the preview only (Sunbringer Eldreda declares all five
    // toggles this way). On save the declaration is marked `persist` in the
    // mod INI first, keeping a `.bak` copy, so the value reaches the game.
    // If the declaration cannot be patched it is reported as preview-only.
    let mut preview_only: Vec<String> = Vec::new();
    let mut ambiguous: Vec<String> = Vec::new();
    for value in values {
        let Some(number) = variants::numeric_literal(&value.value) else {
            missing.push(value.name.clone());
            continue;
        };
        let declaring: Vec<String> = parsed
            .iter()
            .filter(|(_, lines)| variants::declares_constant(lines, &value.name))
            .map(|(relative, _)| relative.clone())
            .collect();
        let relative = match declaring.len() {
            0 => {
                missing.push(value.name.clone());
                continue;
            }
            // The loader keys a persisted variable by the INI that declares it.
            // Two INIs claiming the same variable means the right namespace is
            // unknowable, so report it instead of picking one and being wrong
            // in game.
            1 => declaring.into_iter().next().unwrap_or_default(),
            _ => {
                ambiguous.push(value.name.clone());
                continue;
            }
        };
        let parsed_index = parsed
            .iter()
            .position(|(relative_path, _)| relative_path == &relative)
            .unwrap_or(usize::MAX);
        let persist = parsed
            .get(parsed_index)
            .is_some_and(|(_, lines)| variants::is_persist_constant(lines, &value.name));
        if !persist {
            let ini_path = root.join(&relative);
            let (ini_content, ini_encoding) = text::read(&ini_path)?;
            let Some(patched) = variants::ensure_persist_constant(&ini_content, &value.name)
            else {
                preview_only.push(value.name.clone());
                continue;
            };
            text::backup_once(&ini_path)?;
            text::write_atomic(&ini_path, &text::encode(&patched, ini_encoding)).map_err(
                |error| {
                    AppError::Preview(format!(
                        "Could not update {} so ${} persists for the game: {error}",
                        ini_path.display(),
                        value.name
                    ))
                },
            )?;
            if let Some(entry) = parsed.get_mut(parsed_index) {
                entry.1 = parser::split_lines(&patched);
            }
        }
        entries.push((relative, value.name.clone(), number));
    }

    // Every staged value is preview-only: nothing reaches the game file, and
    // that is a reportable outcome, not an error - the panel shows these as
    // staying in the preview instead of a toast claiming the save failed.
    if entries.is_empty() && !preview_only.is_empty() && missing.is_empty() && ambiguous.is_empty() {
        return Ok(SavedToggles {
            file: user_ini.display().to_string(),
            backup: None,
            written: Vec::new(),
            missing: preview_only,
            ambiguous,
            game_running: false,
            plan: None,
        });
    }

    if entries.is_empty() {
        let mut reason =
            String::from("None of these toggles could be saved for this mod");
        if !ambiguous.is_empty() {
            reason.push_str(&format!(
                "; {} is declared by more than one INI, so its namespace is ambiguous",
                ambiguous.join(", ")
            ));
        }
        if !preview_only.is_empty() {
            reason.push_str(&format!(
                "; {} could not be marked persist in its [Constants] block, so the game would ignore d3dx_user.ini for it",
                preview_only.join(", ")
            ));
        }
        reason.push('.');
        return Err(AppError::Preview(reason));
    }

    let (content, encoding) = text::read(&user_ini)?;
    let mut updated = content;
    let mut written: Vec<String> = Vec::new();
    for (relative, name, number) in &entries {
        let key = variants::user_config_key(
            &base_name,
            relative,
            namespaces.get(relative).map(String::as_str),
            name,
        );
        if let Some(next) = variants::write_user_value(&updated, &key, number) {
            updated = next;
            written.push(key);
        }
    }

    let backup = if written.is_empty() {
        None
    } else {
        let backup = text::backup_once(&user_ini)?;
        // 3DMigoto holds `d3dx_user.ini` open while it saves; if that window is
        // hit, say so instead of a bare file-system error, and never pretend the
        // value reached the game.
        text::write_atomic(&user_ini, &text::encode(&updated, encoding)).map_err(|error| {
            AppError::Preview(format!(
                "Could not write {} — the game (or another program) may have the file open: {error}",
                user_ini.display()
            ))
        })?;
        backup
    };

    // Recorded after the game's file: a write that failed changes nothing here
    // either, so the preview and the game never start from different values.
    let store_path = toggles::path_in(config_dir);
    let mut store = toggles::load(&store_path);
    for (relative, name, number) in &entries {
        store.set(&base_name, relative, name, number);
    }
    toggles::save(&store_path, &store)?;

    // The exact lines a running game may clobber: only this mod's declared
    // toggles under the INI that declares them, nothing else in the file.
    let plan = Some(TogglePlan {
        file: user_ini.clone(),
        owned: entries
            .iter()
            .map(|(relative, name, number)| sync::OwnedKey {
                folder: toggles::folder_key(&base_name),
                key: variants::user_config_key(
                    &base_name,
                    relative,
                    namespaces.get(relative).map(String::as_str),
                    name,
                ),
                value: number.clone(),
            })
            .collect(),
    });

    // Preview-only values ride in `missing`: the panel already renders that
    // list as toggles that stayed in the preview, which is exactly what a
    // non-persist declaration means.
    missing.extend(preview_only);
    Ok(SavedToggles {
        file: user_ini.display().to_string(),
        backup,
        written,
        missing,
        ambiguous,
        game_running: false,
        plan,
    })
}

/// Read the stored toggle values for one mod, dropping what the mod no longer
/// declares and adopting what only exists in `d3dx_user.ini`.
fn read_preview_toggles(
    mods: &Path,
    config_dir: &Path,
    folder_name: &str,
) -> AppResult<PreviewToggleState> {
    let root = actions::mod_dir(mods, folder_name)?;
    let (_, base_name) = scanner::split_disabled(folder_name);
    let declared = toggle_declarations(&root);
    let namespaces = declared_namespaces(&parse_mod_inis(&root));

    let store_path = toggles::path_in(config_dir);
    let mut store = toggles::load(&store_path);

    // A value for a toggle the mod no longer declares must not resurface, and
    // one moved to another INI must start from the mod's own default: drop both.
    let mut dropped = store.retain_declared(&base_name, &declared);

    // Values the app wrote before this store existed live only in the game's
    // file. Adopt them once, so the game rewriting that file cannot lose them.
    let mut saved_dirs = user_config_dirs(mods, &root);
    saved_dirs.sort();
    saved_dirs.dedup();
    let saved = variants::read_toggle_state(&saved_dirs, &base_name, &namespaces);

    let mut migrated = Vec::new();
    if saved.from_user_config {
        for (ini, name) in &declared {
            if store.value(&base_name, name).is_some() {
                continue;
            }
            if let Some(value) = saved.value(name) {
                store.set(&base_name, ini, name, value);
                migrated.push(name.clone());
            }
        }
    }

    if !dropped.is_empty() || !migrated.is_empty() {
        toggles::save(&store_path, &store)?;
    }

    dropped.sort();
    dropped.dedup();
    migrated.sort();
    migrated.dedup();

    let mut values: Vec<PreviewToggleValue> = store
        .entries(&base_name)
        .into_iter()
        .map(|entry| PreviewToggleValue {
            name: entry.name,
            value: entry.value,
        })
        .collect();
    values.sort_by(|left, right| left.name.cmp(&right.name));

    Ok(PreviewToggleState {
        values,
        dropped,
        migrated,
        file: store_path.display().to_string(),
    })
}

#[cfg(test)]
fn build_preview(
    mods: &Path,
    folder_name: &str,
    overrides: Option<Vec<PreviewToggleValue>>,
    want_toggles: bool,
) -> AppResult<MeshPreview> {
    build_preview_with_gpu_and_config(mods, None, folder_name, overrides, want_toggles, None)
}

fn build_preview_with_gpu_and_config(
    mods: &Path,
    config_dir: Option<&Path>,
    folder_name: &str,
    overrides: Option<Vec<PreviewToggleValue>>,
    want_toggles: bool,
    gpu_formats: Option<&texture::GpuTextureSupport>,
) -> AppResult<MeshPreview> {
    let started = std::time::Instant::now();
    let root = actions::mod_dir(mods, folder_name)?;
    // Install the loader's slot-role table before harvesting so bare `ps-tN`
    // bindings across ZZMI, GIMI, SRMI, WWMI, EFMI and HIMI classify correctly.
    roles::install(roles::for_mod_root(&root));
    let importer = mods
        .parent()
        .and_then(|parent| parent.file_name())
        .map(|name| name.to_string_lossy().to_ascii_uppercase())
        .filter(|id| crate::games::by_id(id).is_some())
        .unwrap_or_else(|| crate::api::active_game().id.to_string());
    let meta = metadata::read(&root);
    let (_, base_name) = scanner::split_disabled(folder_name);
    let mod_name = meta
        .as_ref()
        .and_then(|meta| meta.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| base_name.clone());

    let mut warnings = Vec::new();
    let mut buffers: Vec<IniResource> = Vec::new();
    let mut textures: Vec<IniResource> = Vec::new();

    // Read each INI once: resource sections and the `if`/`endif` command lists
    // that choose between variants come from the same lines.
    let mut parsed: Vec<ParsedIni> = Vec::new();
    for (relative, path, _size) in collect_ini_files(&root)
        .into_iter()
        // `DISABLED_*` INIs are the manager's own backups: reading them would
        // add a second copy of every resource, pointing at stale paths, and
        // stack duplicate geometry over the live variant.
        .filter(|(relative, _, _)| {
            let name = relative
                .rsplit('/')
                .next()
                .unwrap_or(relative)
                .to_ascii_lowercase();
            !is_ignored_ini_name(&name)
        })
        .take(MAX_INIS)
    {
        let Ok((content, _encoding)) = text::read(&path) else {
            continue;
        };
        parsed.push((relative, path, parser::split_lines(&content)));
    }

    let ini_done = started.elapsed();

    // Toggle variables: INI defaults first, then whatever 3DMigoto saved for
    // this mod in `d3dx_user.ini` next to the loader.
    let mut toggle_state = ToggleState::default();
    for (_, _, lines) in &parsed {
        variants::collect_defaults(lines, &mut toggle_state);
    }

    let mut toggle_dirs = vec![root.clone(), mods.to_path_buf()];
    if let Some(parent) = mods.parent() {
        toggle_dirs.push(parent.to_path_buf());
        if let Some(grandparent) = parent.parent() {
            toggle_dirs.push(grandparent.to_path_buf());
        }
    }
    toggle_dirs.sort();
    toggle_dirs.dedup();

    // Overlay the app's own saved toggle store first (so disabled mods or a
    // wiped `d3dx_user.ini` still restore the user's saved choices), then let
    // `d3dx_user.ini` win on top when the game has live persisted values.
    let mut from_stored_toggles = false;
    if let Some(dir) = config_dir {
        let store = toggles::load(&toggles::path_in(dir));
        let declared_vars: HashSet<String> = parsed
            .iter()
            .flat_map(|(_, _, lines)| variants::declared_constants(lines))
            .collect();
        for entry in store.entries(&base_name) {
            if declared_vars.contains(&entry.name) {
                toggle_state.set(&entry.name, &entry.value);
                from_stored_toggles = true;
            }
        }
    }

    let namespaces: Vec<String> = parsed
        .iter()
        .filter_map(|(_, _, lines)| variants::namespace_of(lines))
        .collect();
    let saved = variants::read_toggle_state(&toggle_dirs, &base_name, &namespaces);
    toggle_state.absorb(&saved);

    // System values 3DMigoto/XXMI supplies at runtime. `DRAW_TYPE == 1` and
    // `is_color_shader == 1` / `is_outline_shader == 0` / `is_legacy == 0`
    // represent the normal character colour pass; `$active` and `$active0`/…
    // mark the equipped mod; a value saved by the user still wins because it
    // was absorbed above.
    toggle_state.set_if_absent("draw_type", "1");
    toggle_state.set_if_absent("active", "1");
    toggle_state.set_if_absent("is_color_shader", "1");
    toggle_state.set_if_absent("is_outline_shader", "0");
    toggle_state.set_if_absent("is_legacy", "0");
    for (_, _, lines) in &parsed {
        for flag in variants::collect_active_flags(lines) {
            toggle_state.set_if_absent(&flag, "1");
        }
    }

    // Snapshot the pre-`[Present]` base state before replaying `[Present]` so
    // `probe_state` evaluates every candidate toggle from a clean steady-state
    // frame instead of entering mid-transition animation branches.
    let base_toggle_state = toggle_state.clone();

    // The viewer's explicit toggle choices. Accept variables that gate bindings
    // OR are persisted constants (e.g. a persisted toggle that `[Present]`
    // mirrors into a draw-time animation variable like `$q546` -> `$q550`).
    // Applied once before `[Present]` (so a selector override propagates to its
    // derived guards) and again after it (so an override of a derived guard
    // itself wins).
    let mut gate_variables: BTreeSet<String> = parsed
        .iter()
        .flat_map(|(_, _, lines)| variants::condition_variables(lines))
        .collect();
    for (_, _, lines) in &parsed {
        gate_variables.extend(variants::declared_constants(lines));
    }
    let overrides = overrides.unwrap_or_default();
    apply_overrides(&mut toggle_state, &overrides, &gate_variables);

    // `[Present]` derives the draw toggles from the user's menu selection each
    // frame; replay across all merged INIs so cross-INI helpers resolve.
    let line_slices: Vec<&[parser::IniLine]> =
        parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    variants::apply_present_assignments_many(&line_slices, &mut toggle_state);

    apply_overrides(&mut toggle_state, &overrides, &gate_variables);

    for (_relative, path, lines) in &parsed {
        // `base_dir` keeps the INI *file* spelling: ranking (`in_root`,
        // `root_rank`) and the texture-scope comparisons read it. Resolution
        // uses `IniResource::resolve_dir`, which `scan_lines` derives from this
        // path, so a relative `filename` is read next to the INI that declared
        // it without touching those consumers.
        let found = resources::scan_lines(lines, Some(path.as_path()));

        // Texture-only INIs are common (`0.ini`, `seed/face.ini`): they hold
        // the diffuse resources and `this =` overrides but no buffers. Only
        // the mesh layout needs a buffer, never the colours.
        textures.extend(found.textures);

        if !found.buffers.is_empty() {
            buffers.extend(found.buffers);
        }
    }

    // Prepare every INI together once so cross-INI `run = CommandList…` calls
    // and cross-INI compute shaders resolve cleanly, and reuse this prepared
    // source during toggle probing without re-parsing.
    let prepared_source = variants::prepare_many(&line_slices);
    let mut harvest = variants::harvest_with(&prepared_source, &toggle_state);
    harvest.share_hash_colours();

    if buffers.is_empty() {
        warnings.push(
            "No [Resource*] buffers were found in the INI; scanning the mod folder for .buf files."
                .to_string(),
        );

        let fallback = resources::scan_folder(&root);
        if fallback.buffers.is_empty() {
            return Err(AppError::Preview(
                "No .buf mesh buffers were found in this mod. Texture-only mods have no mesh to preview."
                    .to_string(),
            ));
        }

        buffers = fallback.buffers;
        textures = fallback.textures;
    }

    // Shader-dump mods keep their `.dds` files beside the buffers without
    // declaring a `[Resource…]` for each one (Miyabi), and some only declare
    // the hair maps (Nekomata). Index the folder too; cache canonical paths in
    // a HashSet so dedupe stays O(T) instead of O(T²) Windows canonicalize calls.
    let mut seen_texture_paths: HashSet<PathBuf> = HashSet::new();
    let mut seen_texture_keys: HashSet<(String, Option<PathBuf>)> = HashSet::new();
    for existing in &textures {
        if let Some(resolved) = resolve_file(&root, existing) {
            seen_texture_paths.insert(resolved);
        } else {
            seen_texture_keys.insert((
                existing
                    .filename
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                existing.scope_dir().map(Path::to_path_buf),
            ));
        }
    }
    for texture in resources::scan_folder(&root).textures {
        let duplicate = match resolve_file(&root, &texture) {
            Some(found) => !seen_texture_paths.insert(found),
            None => !seen_texture_keys.insert((
                texture
                    .filename
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                texture.scope_dir().map(Path::to_path_buf),
            )),
        };
        if !duplicate {
            textures.push(texture);
        }
    }

    // Several INIs (a merged root file plus per-part files) can declare the
    // same buffer. Keeping one copy per resolved path prevents rendering the
    // same geometry twice.
    dedupe_resources_by_path(&root, &mut buffers);

    // Known file-backed mesh/texture resources (used to keep toggle probing
    // focused strictly on resources that affect the rendered 3D model, never
    // 2D `.png` overlay images or nonexistent placeholders).
    let known_resources: HashSet<String> = buffers
        .iter()
        .chain(textures.iter())
        .map(|resource| resource.section.to_ascii_lowercase())
        .collect();

    // When two resource sections point to the same physical file (e.g.
    // `Resourcec0975bbfPosition` with `stride = 40` and
    // `ResourceZZMS_SkinPosition_c0975bbf` with `type = ByteAddressBuffer` and
    // no stride), propagate known `stride` and `format` across aliases so the
    // winning section never loses its layout metadata.
    propagate_file_layout_hints(&root, &mut buffers);

    // When a file-backed compute-shader input declares a raw structured element
    // stride (`R32_UINT stride = 4`, e.g. Lindverne's `b007.buf`) while the
    // posed `RWBuffer` output it fills declares the true vertex stride (`40`),
    // adopt the output's vertex stride if the file divides evenly by it.
    for buffer in &mut buffers {
        if buffer.stride.is_some_and(|s| s >= 12) {
            continue;
        }
        let Some(&inferred_stride) = harvest
            .compute_strides
            .get(&buffer.section.to_ascii_lowercase())
        else {
            continue;
        };
        let fits = resolve_file(&root, buffer)
            .and_then(|path| std::fs::metadata(path).ok())
            .is_some_and(|meta| {
                let len = meta.len() as usize;
                len >= inferred_stride && len % inferred_stride == 0
            });
        if fits {
            buffer.stride = Some(inferred_stride);
        }
    }

    // A buffer the INI binds as the vertex position counts even when its file
    // name does not spell "position": dumps and hand-edited mods ship
    // `LindBunnyPosed.buf` or `BodyPos.buf` beside a `vb0 =` line.
    // A buffer the mod binds as `ib` is never a position, however the
    // harvest classified it. Exact-name only: `binds_like` sibling matching
    // would also exclude a genuine position sharing the IB's component.
    // (A declared UINT format proves nothing - pose shaders read position
    // files through structured-buffer element formats like `R32_UINT`.)
    let position_buffers: Vec<IniResource> = buffers
        .iter()
        .filter(|buffer| {
            (buffer.is_position() || harvest.binds_as_position(&buffer.section))
                && !harvest
                    .bound_indices
                    .iter()
                    .any(|bound| bound.eq_ignore_ascii_case(&buffer.section))
        })
        .cloned()
        .collect();

    if position_buffers.is_empty() {
        return Err(AppError::Preview(
            "The INI resources contain no position buffer for this mod.".to_string(),
        ));
    }

    let mut parts = Vec::new();
    // Per part, the vertex buffer it was drawn with and the median triangle size
    // of its own indices: two parts of one buffer describe the same mesh, so a
    // part whose triangles are an order of magnitude larger is a mismatched
    // index/vertex pairing, not geometry.
    let mut part_scales: Vec<(String, Option<TriangleEdgeStats>)> = Vec::new();
    // Per part (same order as `parts`): the bytes its streams held before
    // meshoptimizer's pass and after it, so the preview log can report what the
    // pass saved on the parts that actually ship.
    let mut part_stream_bytes: Vec<(usize, usize)> = Vec::new();
    let mut hidden_parts = 0usize;
    let mut orphan_parts = 0usize;
    let mut culled_tris = 0usize;
    // Only warn about a missing colour map when the mod actually ships one for
    // something else; a prop-only mod legitimately has no diffuse at all.
    let ships_diffuse = textures
        .iter()
        .any(|texture| is_diffuse(&texture.lower_stem()));
    let declared_positions = position_buffers.len();

    // Colour maps shipped by other installed mods, used only as a last resort
    // for parts this mod leaves to the game's original texture. Built lazily on
    // the first untextured part so mods that ship their own textures never walk
    // the rest of the library.
    let mut library: Option<TextureLibrary> = None;
    let scan_done = started.elapsed();
    // One preparation per texture file for the whole preview, however many parts bind it.
    let mut texture_cache = TextureCache::new(gpu_formats.cloned());

    // The normal, light, and material maps this mod ships, by lower-cased stem
    // (catching *NormalMap/*_NRM, *LightMap/*_LM, *MaterialMap/*_ORM across all
    // XXMI games).
    let normal_maps: Vec<(String, PathBuf)> = textures
        .iter()
        .filter(|texture| roles::is_normal_name(&texture.lower_stem()))
        .filter_map(|texture| {
            let path = resolve_file(&root, texture)?;
            Some((texture.lower_stem(), path))
        })
        .collect();
    let light_maps: Vec<(String, PathBuf)> = textures
        .iter()
        .filter(|texture| roles::is_lightmap_name(&texture.lower_stem()))
        .filter_map(|texture| {
            let path = resolve_file(&root, texture)?;
            Some((texture.lower_stem(), path))
        })
        .collect();
    let material_maps: Vec<(String, PathBuf)> = textures
        .iter()
        .filter(|texture| roles::is_materialmap_name(&texture.lower_stem()))
        .filter_map(|texture| {
            let path = resolve_file(&root, texture)?;
            Some((texture.lower_stem(), path))
        })
        .collect();

    // Variant copies (e.g. `AriaKFCTopPositionFlat` beside `AriaKFCTopPosition`)
    // decode the same component; drawing both stacks identical geometry. Keep
    // one position per component key, ranked by what the toggle state draws:
    // the variant the game binds, then one from the mod's root INI, then any
    // unbound copy. A variant the saved state excludes ranks last so a flat or
    // alternate copy never wins over the real part.
    let rank = |resource: &IniResource| {
        let key = resource.section.to_ascii_lowercase();
        let tier = if harvest.active.contains(&key) {
            0
        } else if harvest.excluded.contains(&key) {
            3
        } else if harvest.inactive.contains(&key) {
            2
        } else {
            1
        };
        // A resource declared by the INI at the mod root, or found by the
        // folder scan there, breaks a tie between two same-named copies.
        let in_root = resource.scope_dir() == Some(root.as_path());
        (tier, !in_root)
    };

    let mut positions: Vec<IniResource> = Vec::new();
    for position in position_buffers {
        // A part whose buffers only sit inside an `if` branch that the toggle
        // state (INI defaults plus the saved `d3dx_user.ini` values) turns off
        // is a variant the game is not drawing: drop it before it can displace
        // the active variant.
        if harvest.hides(&position.section) {
            hidden_parts += 1;
            continue;
        }

        // A position that is only declared as a resource but never bound as
        // `vb0` is a disabled/commented-out part (Pulchra Body2). Only prune
        // when the mod has a binding table and another position exists, so a
        // single alias-named buffer is never lost.
        if declared_positions > 1
            && harvest.has_position_bindings()
            && !harvest.binds_position(&position.section)
        {
            orphan_parts += 1;
            continue;
        }

        let key = position.part_key();
        if key.is_empty() {
            positions.push(position);
            continue;
        }
        match positions.iter().position(|kept| kept.part_key() == key) {
            Some(existing) => {
                let kept = &positions[existing];
                // The binding the toggle state actually takes wins over the
                // one 3DMigoto would only reach after a variant key press:
                // merged mods give every variant the same buffer names, and
                // file order would otherwise decide.
                let better = match (
                    harvest.actively_binds_position(&position.section),
                    harvest.actively_binds_position(&kept.section),
                ) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => rank(&position) < rank(kept),
                };
                if better {
                    positions[existing] = position;
                }
            }
            None => positions.push(position),
        }
    }

    // Read each index buffer at most once per preview: both `tight_fit` metrics
    // and the piece builder read from this cache instead of hitting disk twice.
    let mut index_metrics: HashMap<String, IndexMetrics> = HashMap::new();
    let mut index_bytes_cache: HashMap<PathBuf, Vec<u8>> = HashMap::new();
    for buffer in buffers.iter().filter(|buffer| buffer.is_index()) {
        if let Some(metric) = read_index_metrics_cached(&root, buffer, &mut index_bytes_cache) {
            index_metrics.insert(buffer.section.to_ascii_lowercase(), metric);
        }
    }

    let position_vertices = |resource: &IniResource| -> Option<usize> {
        let path = resolve_file(&root, resource)?;
        let bytes = std::fs::metadata(path).ok()?.len() as usize;
        let stride = resource
            .stride
            .filter(|stride| *stride >= 12)
            .or_else(|| {
                resource
                    .stride
                    .filter(|stride| *stride > 0)
            })?;
        Some(bytes / stride)
    };

    let mut tight_fit: HashMap<String, String> = HashMap::new();
    for (section, metric) in &index_metrics {
        if harvest.position_for_index(section).is_some() {
            continue;
        }
        let owner = positions
            .iter()
            .filter_map(|position| {
                position_vertices(position).map(|count| (position.section.clone(), count))
            })
            .filter(|(_, count)| *count > metric.max_index as usize)
            .min_by_key(|(_, count)| *count);
        if let Some((owner, _)) = owner {
            tight_fit.insert(section.clone(), owner);
        }
    }

    let mut all_foreign_hashes: HashSet<String> = HashSet::new();

    for position in positions.iter().take(MAX_PARTS) {
        let key = position.part_key();
        let label = part_label(position);

        let Some(path) = resolve_file(&root, position) else {
            warnings.push(format!(
                "{label}: {} was not found on disk.",
                position.filename.clone().unwrap_or_default()
            ));
            continue;
        };

        let bytes = match read_limited(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                warnings.push(format!("{label}: {error}"));
                continue;
            }
        };

        let mut layout_warnings = Vec::new();
        let Some((mut stride, mut vertex_count, mut position_format)) = decode::position_layout_for(
            &bytes,
            position.stride,
            position.format.as_deref(),
            &mut layout_warnings,
        ) else {
            warnings.push(format!(
                "{label}: no vertex stride fits {} bytes; skipped.",
                bytes.len()
            ));
            continue;
        };

        let mut vertices = decode::read_positions_as(&bytes, stride, vertex_count, position_format);
        // Extract authored normals from stride >= 24 position streams when
        // valid; verified against each piece's triangle planes before use.
        let mut authored_normals =
            decode::read_authored_normals(&bytes, stride, vertex_count, position_format);

        // A component can be split over several index buffers. Sections that
        // share a `match_first_index` are alternative resolutions of the same
        // slice; distinct values are consecutive slices (lower body, upper
        // body, accessories) and every active slice belongs in the preview.
        // Computed before UV resolution so the chosen stride can be
        // validated against the paired index buffer below.
        let mut plans = select_index_plan(
            &root,
            &buffers,
            &key,
            &position.section,
            vertex_count,
            &harvest,
            &index_metrics,
            &tight_fit,
        );

        // Stride validation: when the buffer-local layout pick pairs badly
        // with its own index buffer (the same far-edge metric the piece loop
        // warns about), re-score every plausible layout against those
        // indices and keep the one whose triangles are actually local.
        // Lindverne's posed buffer (declared stride 4, true stride 40)
        // picked stride 24 from span width alone and smeared 79% of its
        // triangles; stride 40 pairs at 0%.
        let mut stride_corrected = false;
        if let Some(plan) = plans.first() {
            let paired = resolve_file(&root, &plan.resource).and_then(|index_path| {
                let index_bytes = match index_bytes_cache.get(&index_path) {
                    Some(cached) => cached.clone(),
                    None => match read_limited(&index_path) {
                        Ok(loaded) => {
                            index_bytes_cache.insert(index_path.clone(), loaded.clone());
                            loaded
                        }
                        Err(_) => return None,
                    },
                };
                let mut sink = Vec::new();
                decode::decode_indices(
                    &index_bytes,
                    vertex_count,
                    plan.resource.format.as_deref(),
                    &mut sink,
                )
            });
            if let Some(indices0) = paired.filter(|indices| indices.len() >= 900) {
                let current_share = decode::far_edge_share(&vertices, &indices0);
                if current_share >= 0.15 {
                    let mut best = (current_share, stride, vertex_count, position_format);
                    for (cand_stride, cand_count, cand_format) in
                        decode::position_layout_candidates(
                            &bytes,
                            position.stride,
                            position.format.as_deref(),
                        )
                    {
                        if cand_stride == stride && cand_format == position_format {
                            continue;
                        }
                        let cand_vertices =
                            decode::read_positions_as(&bytes, cand_stride, cand_count, cand_format);
                        let share = decode::far_edge_share(&cand_vertices, &indices0);
                        if share < best.0 {
                            best = (share, cand_stride, cand_count, cand_format);
                        }
                    }
                    if (best.1 != stride || best.3 != position_format)
                        && (best.0 < 0.15 || best.0 * 2.0 < current_share)
                    {
                        warnings.push(format!(
                            "{label}: stride {stride} does not pair with its index buffer ({:.0}% of triangles span the part); assumed stride {} ({:.0}%).",
                            current_share * 100.0,
                            best.1,
                            best.0 * 100.0
                        ));
                        stride_corrected = true;
                        stride = best.1;
                        vertex_count = best.2;
                        position_format = best.3;
                        vertices =
                            decode::read_positions_as(&bytes, stride, vertex_count, position_format);
                        authored_normals =
                            decode::read_authored_normals(&bytes, stride, vertex_count, position_format);
                        plans = select_index_plan(
                            &root,
                            &buffers,
                            &key,
                            &position.section,
                            vertex_count,
                            &harvest,
                            &index_metrics,
                            &tight_fit,
                        );
                    }
                }
            }
        }

        // The layout pick's own "assumed stride" note only reaches the
        // warnings list when the paired-index validation kept it.
        if !stride_corrected {
            warnings.append(&mut layout_warnings);
        }

        // Apply compute-shader vertex morph deltas (e.g. Lindverne Silver
        // Tide's bra/bikini/body-size morphs) after finalizing the vertex stride.
        apply_compute_morphs(
            &root,
            &buffers,
            position,
            &mut vertices,
            &harvest,
            &toggle_state,
        );

        // UVs are only accepted when they line up with the position count.
        let mut uvs: Option<Vec<[f32; 2]>> = None;

        // The texcoord a mod pairs with this position, best evidence first: the
        // sibling whose name names the same component, the texcoord VB a draw
        // bound beside it (`vb4` in WWMI, `vb1` in ZZMI/GIMI/SRMI), a buffer
        // that matches it by size, and finally interleaved UVs inside `vb0`.
        let mut candidates: Vec<IniResource> = Vec::new();
        if let Some(named) = find_sibling(&buffers, &key, IniResource::is_texcoord, &harvest) {
            candidates.push(named);
        }
        if let Some(bound) = texcoord_from_draw(&buffers, &position.section, &harvest) {
            if !candidates
                .iter()
                .any(|kept| kept.section.eq_ignore_ascii_case(&bound.section))
            {
                candidates.push(bound);
            }
        }
        for candidate in same_size_texcoords(&root, &buffers, position, vertex_count) {
            if !candidates
                .iter()
                .any(|kept| kept.section.eq_ignore_ascii_case(&candidate.section))
            {
                candidates.push(candidate);
            }
        }

        for candidate in &candidates {
            let Some(uv_path) = resolve_file(&root, candidate) else {
                continue;
            };
            let Ok(uv_bytes) = read_limited(&uv_path) else {
                continue;
            };
            if let Some((_, decoded)) = decode::read_uvs_with_format(
                &uv_bytes,
                candidate.stride,
                candidate.format.as_deref(),
                vertex_count,
            ) {
                uvs = Some(decoded);
                break;
            }
        }
        if uvs.is_none() {
            uvs = decode::read_interleaved_uvs(&bytes, stride, vertex_count);
        }

        if uvs.is_none() && !candidates.is_empty() {
            warnings.push(format!(
                "{label}: texcoord buffer does not match the vertex count; rendering without UVs."
            ));
        }

        let mut pieces: Vec<RenderPiece> = Vec::new();

        if plans.is_empty() {
            let (indices, index_resource) = resolve_indices(
                &root,
                &buffers,
                &key,
                vertex_count,
                &harvest,
                &mut warnings,
                &label,
            );
            if let Some(indices) = indices {
                pieces.push(RenderPiece {
                    label: label.clone(),
                    indices,
                    index_resource,
                    texture: None,
                    normal: None,
                    light_map: None,
                    material_map: None,
                    recolor: None,
                    opacity: None,
                    texture_authoritative: false,
                });
            }
        } else {
            let plan_count = plans.len();
            // Decode every plan's index buffer once up front so its ranges can
            // be validated against the vertex buffer they actually index.
            let mut decoded_plans: Vec<Option<Vec<u32>>> = Vec::with_capacity(plans.len());
            for plan in &plans {
                // The mod comments out this buffer's `drawindexed`, its hash
                // group sets `handling = skip`, and nothing replaces the draw:
                // in game nothing is drawn here. S11's bag (BodyB) and
                // Soukaku's mask are removed exactly this way. A commented draw
                // in a hash that is not skipped, or whose group carries
                // `drawindexed = auto`, keeps the whole-buffer fallback because
                // the game still draws it.
                if plan.ranges.is_none() && harvest.omits_index_draw(&plan.resource.section) {
                    decoded_plans.push(None);
                    continue;
                }
                let Some(index_path) = resolve_file(&root, &plan.resource) else {
                    warnings.push(format!(
                        "{label}: index buffer {} was not found on disk.",
                        plan.resource.filename.clone().unwrap_or_default()
                    ));
                    decoded_plans.push(None);
                    continue;
                };
                let index_bytes = match index_bytes_cache.get(&index_path) {
                    Some(cached) => cached.as_slice(),
                    None => match read_limited(&index_path) {
                        Ok(loaded) => {
                            index_bytes_cache.insert(index_path.clone(), loaded);
                            index_bytes_cache.get(&index_path).unwrap().as_slice()
                        }
                        Err(_) => {
                            warnings.push(format!(
                                "{label}: could not read the index buffer {}.",
                                plan.resource.filename.clone().unwrap_or_default()
                            ));
                            decoded_plans.push(None);
                            continue;
                        }
                    },
                };
                let Some(indices) = decode::decode_indices(
                    index_bytes,
                    vertex_count,
                    plan.resource.format.as_deref(),
                    &mut warnings,
                ) else {
                    warnings.push(format!(
                        "{label}: index buffer {} does not fit the mesh; skipped.",
                        plan.resource.filename.clone().unwrap_or_default()
                    ));
                    decoded_plans.push(None);
                    continue;
                };
                decoded_plans.push(Some(indices));
            }

            // Index buffers sharing a position buffer can hold ranges for more
            // than one game hash (for example, a body mod whose IB also holds
            // untextured ranges for a separate game-VB hash such as face/wings).
            // Aggregate vertex sets across *all* plans of this vertex buffer so
            // an untextured foreign hash in one IB (`b002`) is detected even
            // when the mod's main textured mesh lives in a sibling IB (`b001`).
            let mut foreign_hashes: HashSet<String> = HashSet::new();
            let mut group_vertices: HashMap<String, HashSet<u32>> = HashMap::new();
            let mut group_untextured: HashMap<String, bool> = HashMap::new();
            for (plan, decoded) in plans.iter().zip(decoded_plans.iter()) {
                let (Some(ranges), Some(indices)) = (&plan.ranges, decoded) else {
                    continue;
                };
                for range in ranges {
                    let Some(hash) = range.source_hash.as_deref() else {
                        continue;
                    };
                    let from = (range.start as usize).min(indices.len());
                    let to = (from + range.count as usize).min(indices.len());
                    let vertices = group_vertices.entry(hash.to_string()).or_default();
                    for &vertex in &indices[from..to] {
                        vertices.insert(vertex);
                    }
                    let untextured = group_untextured.entry(hash.to_string()).or_insert(true);
                    if range.texture.is_some() {
                        *untextured = false;
                    }
                }
            }
            for (hash, vertices) in &group_vertices {
                if vertices.len() < 8
                    || !group_untextured.get(hash).copied().unwrap_or(false)
                {
                    continue;
                }
                let contained = group_vertices.iter().any(|(other_hash, other)| {
                    other_hash != hash
                        && group_untextured.get(other_hash).copied() == Some(false)
                        && other.len() > vertices.len()
                        && vertices
                            .iter()
                            .filter(|vertex| other.contains(vertex))
                            .count()
                            * 100
                            >= vertices.len() * 60
                });
                if contained {
                    foreign_hashes.insert(hash.clone());
                }
            }
            all_foreign_hashes.extend(foreign_hashes.iter().cloned());

            for (plan_index, plan) in plans.into_iter().enumerate() {
                let Some(indices) = decoded_plans[plan_index].take() else {
                    continue;
                };
                let base_label = if plan_count > 1 {
                    part_label(&plan.resource)
                } else {
                    label.clone()
                };

                if let Some(raw_ranges) = &plan.ranges {
                    let ranges: Vec<&variants::DrawRange> = raw_ranges
                        .iter()
                        .filter(|range| {
                            range
                                .source_hash
                                .as_deref()
                                .is_none_or(|hash| !foreign_hashes.contains(hash))
                        })
                        .collect();
                    let dropped_indices: usize = raw_ranges
                        .iter()
                        .filter(|range| {
                            range
                                .source_hash
                                .as_deref()
                                .is_some_and(|hash| foreign_hashes.contains(hash))
                        })
                        .map(|range| range.count as usize)
                        .sum();
                    if dropped_indices > 0 {
                        warnings.push(format!(
                            "Skipped {} triangle(s) from {base_label}: its index range belongs to the game's original mesh, not this vertex buffer.",
                            dropped_indices / 3
                        ));
                    }
                    if ranges.is_empty() {
                        continue;
                    }
                    let total: usize = ranges.iter().map(|range| range.count as usize).sum();
                    if total == 0 {
                        continue;
                    }

                    let fits = ranges.iter().all(|range| {
                        (range.start as usize).saturating_add(range.count as usize) <= indices.len()
                    });
                    if !fits {
                        warnings.push(format!(
                            "{label}: draw ranges ask for {total} indices but the index buffer holds {}; rendered the {} that fit.",
                            indices.len(),
                            total.min(indices.len())
                        ));
                    }

                    // Group sub-draws by `(colour, normal, light, material,
                    // recolour, opacity)` so ranges sharing a material stay one
                    // draw call while material swaps and translucent passes
                    // split cleanly.
                    #[allow(clippy::type_complexity)]
                    let mut groups: Vec<(
                        Option<String>,
                        Option<String>,
                        Option<String>,
                        Option<String>,
                        Option<RecolorSpec>,
                        Option<f32>,
                        bool,
                        Vec<u32>,
                    )> = Vec::new();
                    let mut kept = 0usize;
                    for range in ranges {
                        let from = (range.start as usize).min(indices.len());
                        let to = (from + range.count as usize).min(indices.len());
                        kept += to - from;
                        let raw_slice = &indices[from..to];
                        // Apply D3D11 `BaseVertexLocation` when non-zero and valid
                        // against `vertex_count` (WWMI, EFMI, SRMI, merged VBs).
                        let shifted: Vec<u32>;
                        let slice: &[u32] = if range.base_vertex != 0 {
                            let bv = range.base_vertex as i64;
                            let all_fit = raw_slice.iter().all(|&idx| {
                                let target = idx as i64 + bv;
                                target >= 0 && (target as usize) < vertex_count
                            });
                            if all_fit {
                                shifted = raw_slice
                                    .iter()
                                    .map(|&idx| (idx as i64 + bv) as u32)
                                    .collect();
                                &shifted
                            } else {
                                raw_slice
                            }
                        } else {
                            raw_slice
                        };
                        let recolor = range
                            .recolor
                            .as_deref()
                            .and_then(|id| recolor_spec(&toggle_state, id));
                        let explicit_untex = range.texture.is_none() && range.explicit_untextured;
                        match groups.iter_mut().find(
                            |(
                                texture,
                                normal,
                                light_map,
                                material_map,
                                spec,
                                opacity,
                                explicit_untextured,
                                _,
                            )| {
                                texture == &range.texture
                                    && normal == &range.normal
                                    && light_map == &range.light_map
                                    && material_map == &range.material_map
                                    && spec == &recolor
                                    && *opacity == range.opacity
                                    && *explicit_untextured == explicit_untex
                            },
                        ) {
                            Some((_, _, _, _, _, _, _, buffer)) => buffer.extend_from_slice(slice),
                            None => groups.push((
                                range.texture.clone(),
                                range.normal.clone(),
                                range.light_map.clone(),
                                range.material_map.clone(),
                                recolor,
                                range.opacity,
                                explicit_untex,
                                slice.to_vec(),
                            )),
                        }
                    }
                    let own_indices = indices.len().saturating_sub(dropped_indices);
                    if kept < own_indices {
                        culled_tris += (own_indices - kept) / 3;
                    }

                    let multiple = groups.len() > 1;
                    for (
                        texture,
                        normal,
                        light_map,
                        material_map,
                        recolor,
                        opacity,
                        explicit_untex,
                        group_indices,
                    ) in groups
                    {
                        if group_indices.is_empty() {
                            continue;
                        }
                        let piece_label = if multiple {
                            let tag = match texture.as_deref() {
                                Some(resource) => short_texture_tag(resource),
                                None => "original".to_string(),
                            };
                            let tag = match opacity {
                                Some(alpha) => format!("{tag} @{alpha:.2}"),
                                None => tag,
                            };
                            format!("{base_label} [{tag}]")
                        } else {
                            base_label.clone()
                        };
                        pieces.push(RenderPiece {
                            label: piece_label,
                            indices: group_indices,
                            index_resource: Some(plan.resource.clone()),
                            texture_authoritative: texture.is_some() || explicit_untex,
                            texture,
                            normal,
                            light_map,
                            material_map,
                            recolor,
                            opacity,
                        });
                    }
                    continue;
                }

                pieces.push(RenderPiece {
                    label: base_label,
                    indices,
                    index_resource: Some(plan.resource),
                    texture: None,
                    normal: None,
                    light_map: None,
                    material_map: None,
                    recolor: None,
                    opacity: None,
                    texture_authoritative: false,
                });
            }
        }

        // A slow preview is almost always one part's buffers, so say how many
        // pieces the INI described over how many vertices before building them.
        log::info!(
            "{folder_name}: building {} pieces over {} vertices",
            pieces.len(),
            vertices.len()
        );

        for piece in pieces {
            if parts.len() >= MAX_PARTS {
                break;
            }

            let piece_started = std::time::Instant::now();
            let untextured_authoritative =
                piece.texture_authoritative && piece.texture.is_none();
            let indices = piece.indices;
            let indices_len = indices.len();

            // Slice only this piece's referenced vertices before computing
            // normals and packing with meshoptimizer: on a 215k-vertex merged
            // body split into many pieces this cuts normal/remap work by ~10x.
            let (piece_vertices, piece_authored, piece_uvs, piece_indices) =
                decode::slice_piece_mesh(
                    &vertices,
                    authored_normals.as_deref(),
                    uvs.as_deref(),
                    &indices,
                );
            if piece_indices.is_empty() || piece_vertices.is_empty() {
                continue;
            }

            let normals = match piece_authored {
                Some(authored)
                    if decode::authored_normals_match_geometry(
                        &piece_vertices,
                        &authored,
                        &piece_indices,
                    ) =>
                {
                    authored
                }
                _ => decode::compute_normals(&piece_vertices, &piece_indices),
            };

            // A genuine pairing sits near zero on this metric; an index buffer
            // from another variant reads as tens of percent. Only large meshes
            // are judged: a 22-triangle prop spreads across its own box by
            // nature, and a small knife can reach a few percent legitimately.
            if piece_indices.len() / 3 >= 300 {
                let share = decode::far_edge_share(&piece_vertices, &piece_indices);
                let (spike_share, diag) =
                    decode::spike_triangle_share(&piece_vertices, &piece_indices, 0.35);
                let explicitly_paired = piece
                    .index_resource
                    .as_ref()
                    .is_some_and(|ib| harvest.position_for_index(&ib.section).is_some());
                // An unbound IB matched by vertex-count fit alone (e.g. a
                // separate game-VB hash whose IB was overridden without its
                // VB) can hit disconnected clusters of this VB and shoot
                // spikes across the character even when its median edge stays
                // small. Drop the guessed pairing instead of rendering spikes.
                if !explicitly_paired
                    && (share >= 0.15 || (diag >= 0.30 && spike_share >= 0.02))
                {
                    warnings.push(format!(
                        "Skipped {}: its index buffer does not match this vertex buffer.",
                        piece.label
                    ));
                    continue;
                }
                if share >= 0.15 {
                    warnings.push(format!(
                        "mesh pairing: {}: {:.0}% of the triangles span the whole part; its index buffer does not match this vertex buffer.",
                        piece.label,
                        share * 100.0
                    ));
                }
            }

            let piece_scope = piece
                .index_resource
                .as_ref()
                .and_then(|resource| resource.scope_dir());

            let mut texture_match = if untextured_authoritative {
                // The range was submitted without a mod-bound diffuse: in game
                // it uses the original texture, which is not shipped, so keep
                // the neutral material instead of borrowing a sibling atlas.
                TextureMatch::default()
            } else if let Some(name) = piece.texture.as_deref() {
                // This sub-draw's own binding is authoritative: it says exactly
                // which colour map the game paints this range with, even when a
                // sibling range in the same IB uses a different one.
                load_bound_texture(
                    &root,
                    &textures,
                    name,
                    piece_scope,
                    &mut warnings,
                    &piece.label,
                    &mut texture_cache,
                )
            } else {
                let preferred = piece
                    .index_resource
                    .as_ref()
                    .and_then(|resource| harvest.texture_for_index(&resource.section))
                    .or_else(|| harvest.texture_for(&position.section));
                load_texture(
                    &root,
                    &textures,
                    &key,
                    preferred,
                    piece.index_resource.as_ref(),
                    Some(&harvest),
                    &mut warnings,
                    &mut texture_cache,
                )
            };

            // A part with no colour map in its own mod can still be painted when
            // another installed mod ships the same character's atlas (a skin mod
            // that leaves the body to the game, while a sibling mod provides it).
            if texture_match.key.is_none()
                && texture_match.error.is_none()
                && !untextured_authoritative
            {
                let mut characters: Vec<String> = Vec::new();
                for candidate in [&key, &mod_name] {
                    if let Some(character) = character_token(candidate) {
                        if !characters.contains(&character) {
                            characters.push(character);
                        }
                    }
                }
                if !characters.is_empty() {
                    let lib = library.get_or_insert_with(|| TextureLibrary::build(mods, &root));
                    for character in characters {
                        if let Some(path) = lib.find(&key, &character, &root) {
                            let source = path
                                .file_name()
                                .map(|name| name.to_string_lossy().to_string())
                                .unwrap_or_default();
                            warnings.push(format!(
                                "{}: no diffuse is shipped in this mod; using {source} from the mod library for this character.",
                                piece.label
                            ));
                            texture_match = finish_texture_path(&path, &mut warnings, &mut texture_cache);
                            break;
                        }
                    }
                }
            }

            // A component with UVs and no colour map at all is usually a mod
            // that expects the game's original texture. Say so explicitly
            // instead of silently painting it with the neutral clay colour.
            if texture_match.key.is_none()
                && texture_match.error.is_none()
                && piece.texture.is_none()
                && ships_diffuse
                && piece_uvs.is_some()
            {
                warnings.push(format!(
                    "{label}: no diffuse texture is shipped for this part; rendered with the neutral material."
                ));
            }

            let scale = triangle_edge_stats(&piece_vertices, &piece_indices);
            part_scales.push((position.section.to_ascii_lowercase(), scale));

            let label = piece.label.clone();
            let resolve_explicit_map = |bound_name: Option<&str>| -> Option<PathBuf> {
                let name = bound_name?;
                let found = textures
                    .iter()
                    .find(|t| {
                        t.section.eq_ignore_ascii_case(name)
                            && (piece_scope.is_none() || t.scope_dir() == piece_scope)
                    })
                    .or_else(|| textures.iter().find(|t| t.section.eq_ignore_ascii_case(name)));
                found.and_then(|t| resolve_file(&root, t))
            };
            // Resolve normal, light, and material maps: explicit INI binding
            // first (`Resource\*\NormalMap|LightMap|MaterialMap` or ORFix
            // `ps-t0 = Resource*NormalMap`), then filename prefix match.
            let bound_normal_name = piece.normal.as_deref().or_else(|| {
                piece
                    .index_resource
                    .as_ref()
                    .and_then(|res| harvest.normal_for_index(&res.section))
            });
            let bound_lightmap_name = piece.light_map.as_deref().or_else(|| {
                piece
                    .index_resource
                    .as_ref()
                    .and_then(|res| harvest.lightmap_for_index(&res.section))
            });
            let bound_materialmap_name = piece.material_map.as_deref().or_else(|| {
                piece
                    .index_resource
                    .as_ref()
                    .and_then(|res| harvest.materialmap_for_index(&res.section))
            });
            let explicit_normal_path = resolve_explicit_map(bound_normal_name);
            let explicit_lightmap_path = resolve_explicit_map(bound_lightmap_name);
            let explicit_materialmap_path = resolve_explicit_map(bound_materialmap_name);
            let sibling_names = [
                piece.texture.as_deref().unwrap_or_default(),
                &piece.label,
                &key,
            ];
            let (normal, light_map, material_map) = if untextured_authoritative {
                (None, None, None)
            } else {
                let normal = explicit_normal_path
                    .map(|p| p.to_string_lossy().to_string())
                    .or_else(|| pick_normal_map(&normal_maps, &sibling_names))
                    .and_then(|path| texture_cache.load(Path::new(&path), false).ok())
                    .map(|texture| texture.key.clone());
                let light_map = explicit_lightmap_path
                    .map(|p| p.to_string_lossy().to_string())
                    .or_else(|| pick_sibling_map(&light_maps, &sibling_names, false))
                    .and_then(|path| texture_cache.load(Path::new(&path), false).ok())
                    .map(|texture| texture.key.clone());
                let material_map = explicit_materialmap_path
                    .map(|p| p.to_string_lossy().to_string())
                    .or_else(|| pick_sibling_map(&material_maps, &sibling_names, false))
                    .and_then(|path| texture_cache.load(Path::new(&path), false).ok())
                    .map(|texture| texture.key.clone());
                (normal, light_map, material_map)
            };

            // meshoptimizer's pass: unused and duplicate vertices go, what
            // remains is ordered for the GPU, and the streams travel encoded.
            let packed = optimize::pack_part(
                &piece_vertices,
                &normals,
                piece_uvs.as_deref(),
                &piece_indices,
            )?;
            part_stream_bytes.push((packed.raw_bytes, packed.encoded_bytes));

            parts.push(MeshPart {
                name: piece.label,
                vertex_count: packed.vertex_count,
                triangle_count: packed.triangle_count,
                positions: packed.positions,
                normals: packed.normals,
                uvs: packed.uvs,
                indices: packed.indices,
                index_format: packed.index_format,
                texture: texture_match.key,
                normal,
                light_map,
                material_map,
                recolor: piece.recolor,
                opacity: piece.opacity,
            });

            let piece_ms = piece_started.elapsed().as_millis();
            if piece_ms > 150 {
                log::info!(
                    "{folder_name}: piece {label} took {piece_ms}ms ({} verts, {} tris, {} indices)",
                    piece_vertices.len(),
                    indices_len / 3,
                    indices_len
                );
            }
        }
    }

    // Part names label the viewer's chips and key its per-part visibility, so
    // two chunks of one mesh that happen to share a component and colour map
    // must not share a name: clicking one chip would hide both.
    let mut seen_names: HashMap<String, usize> = HashMap::new();
    for part in &mut parts {
        let count = seen_names.entry(part.name.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            part.name = format!("{} #{}", part.name, *count);
        }
    }

    // A dump can ship the game's captured index buffer and draw it with its own
    // vertex buffer: the indices pair unrelated vertices and the part renders as
    // spikes across the model. Its triangles are far larger than the ones the
    // buffer's real parts are made of, so it is dropped with a warning rather
    // than drawn.
    if parts.len() > 1 {
        let mut owners: Vec<String> = part_scales
            .iter()
            .map(|(owner, _)| owner.clone())
            .collect();
        owners.sort();
        owners.dedup();

        let mut keep = vec![true; parts.len()];
        let mut dropped = 0usize;
        for owner in owners {
            let group: Vec<usize> = part_scales
                .iter()
                .enumerate()
                .filter(|(_, (part_owner, scale))| part_owner == &owner && scale.is_some())
                .map(|(index, _)| index)
                .collect();
            if group.len() < 2 {
                continue;
            }

            // The middle triangle scale of the group is the mesh's own; a part
            // six times larger than that does not belong to the buffer. The
            // median (not the smallest) keeps one already-suspect part from
            // lowering the bar for the whole group.
            let mut medians: Vec<f32> = group
                .iter()
                .filter_map(|index| part_scales[*index].1.map(|stats| stats.p50))
                .collect();
            medians.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let reference = medians[medians.len() / 2];
            for index in group {
                if part_scales[index].1.is_some_and(|stats| {
                    stats.p50 > reference * 6.0
                        || (stats.p95 > reference * 20.0 && stats.p95 > stats.diag * 0.25)
                }) {
                    keep[index] = false;
                    dropped += 1;
                }
            }
        }

        if dropped > 0 {
            let mut retained = Vec::with_capacity(parts.len() - dropped);
            for (index, part) in parts.into_iter().enumerate() {
                if keep[index] {
                    retained.push(part);
                }
            }
            parts = retained;
            // The per-part byte counts are indexed the same way as the parts.
            part_stream_bytes = part_stream_bytes
                .into_iter()
                .enumerate()
                .filter(|(index, _)| keep[*index])
                .map(|(_, bytes)| bytes)
                .collect();
            part_scales.clear();
            warnings.push(format!(
                "{dropped} part(s) dropped: their index buffers pair vertices that are far apart, so they are not this mesh."
            ));
        }
    }

    if hidden_parts > 0 {
        warnings.push(format!(
            "{hidden_parts} alternative part(s) hidden to match the in-game toggle state."
        ));
    }

    if orphan_parts > 0 {
        warnings.push(format!(
            "{orphan_parts} part(s) declared in the INI are never bound by a draw; skipped."
        ));
    }

    if culled_tris > 0 {
        warnings.push(format!(
            "Skipped {culled_tris} triangles from variants the saved toggle state does not draw."
        ));
    }

    if parts.is_empty() {
        warnings.push("No part could be decoded from the available buffers.".to_string());
        return Err(AppError::Preview(if warnings.is_empty() {
            "No renderable mesh was found in this mod.".to_string()
        } else {
            warnings.join(" ")
        }));
    }

    let decode_done = started.elapsed();
    // The control list walks every INI once per candidate value and can cost
    // more than the mesh: the panel asks for it separately when it wants it.
    let toggles = if want_toggles {
        let controls = supported_toggles_with_source(
            &parsed,
            &prepared_source,
            &base_toggle_state,
            &toggle_state,
            &overrides,
            &harvest,
            Some(&known_resources),
            (!all_foreign_hashes.is_empty()).then_some(&all_foreign_hashes),
        );
        remember_context(PreviewContext {
            folder: folder_name.to_string(),
            overrides: overrides.clone(),
            parsed: parsed.clone(),
            source: prepared_source,
            known_resources,
            foreign_hashes: all_foreign_hashes,
            base_state: base_toggle_state,
            state: toggle_state.clone(),
            harvest: harvest.clone(),
        });
        controls
    } else {
        remember_context(PreviewContext {
            folder: folder_name.to_string(),
            overrides: overrides.clone(),
            parsed,
            source: prepared_source,
            known_resources,
            foreign_hashes: all_foreign_hashes,
            base_state: base_toggle_state,
            state: toggle_state,
            harvest,
        });
        Vec::new()
    };
    let toggles_done = started.elapsed();
    let preview = MeshPreview {
        mod_folder: folder_name.to_string(),
        importer,
        parts,
        textures: texture_cache.used.clone(),
        warnings,
        toggles_applied: hidden_parts > 0
            || culled_tris > 0
            || saved.from_user_config
            || from_stored_toggles,
        toggles,
    };
    // What the geometry costs: the base64 the IPC bridge carries, the encoded
    // bytes inside it, and the raw buffers those were packed from - the three
    // numbers that say what meshoptimizer's pass did on this mod.
    let mesh_bytes: usize = preview
        .parts
        .iter()
        .map(|part| part.positions.len() + part.normals.len() + part.uvs.len() + part.indices.len())
        .sum();
    let (buffer_bytes, packed_bytes) = part_stream_bytes
        .iter()
        .fold((0usize, 0usize), |(raw, packed), (part_raw, part_packed)| {
            (raw + part_raw, packed + part_packed)
        });
    let texture_bytes: usize = preview
        .textures
        .values()
        .map(|texture| {
            if texture.mip_levels.is_empty() {
                texture.width as usize * texture.height as usize * 4
            } else {
                texture
                    .mip_levels
                    .iter()
                    .map(|mip| mip.byte_length as usize)
                    .sum()
            }
        })
        .sum();
    // One line per request: the preview is the slowest thing the app does, and
    // these numbers say which stage to look at without a profiler.
    log::info!(
        "{folder_name}: preview in {}ms (ini {}ms, scan {}ms, decode {}ms, toggles {}ms, mesh {:.2} MB binary ({:.2} MB packed from {:.2} MB of buffers), textures {:.1} MB in {} maps, parts {})",
        started.elapsed().as_millis(),
        ini_done.as_millis(),
        scan_done.saturating_sub(ini_done).as_millis(),
        decode_done.saturating_sub(scan_done).as_millis(),
        toggles_done.saturating_sub(decode_done).as_millis(),
        mesh_bytes as f64 / (1024.0 * 1024.0),
        packed_bytes as f64 / (1024.0 * 1024.0),
        buffer_bytes as f64 / (1024.0 * 1024.0),
        texture_bytes as f64 / (1024.0 * 1024.0),
        preview.textures.len(),
        preview.parts.len(),
    );

    Ok(preview)
}

