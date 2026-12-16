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
) -> AppResult<MeshPreview> {
    let mods = mods_dir(&state)?;

    let preview =
        tauri::async_runtime::spawn_blocking(move || build_preview(&mods, &folder_name, toggles, false))
            .await
            .map_err(|error| AppError::Task(error.to_string()))??;


    Ok(preview)
}

/// The prepared pixels for one texture key, as raw bytes.
///
/// The viewer uploads these straight to the GPU: nothing is encoded here, the
/// bytes are the decode's own output, and the key is the one the preview payload
/// carried so the viewer never has to name a file path.
#[tauri::command]
pub async fn load_preview_texture_bytes(key: String) -> AppResult<tauri::ipc::Response> {
    let texture = texture::prepared_texture(&key)
        .ok_or_else(|| AppError::Texture(format!("texture {key} is no longer decoded")))?;

    Ok(tauri::ipc::Response::new(texture.rgba.as_ref().clone()))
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
                &context.state,
                &context.harvest,
                Some(&context.known_resources),
            ));
        }

        // The panel asked about a mod that is no longer the one on screen: build
        // its preview again rather than answering with another mod's switches.
        let preview = build_preview(&mods, &folder_name, toggles, true)?;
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
    let parsed = parse_mod_inis(&root);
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
        entries.push((relative, value.name.clone(), number));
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

fn build_preview(
    mods: &Path,
    folder_name: &str,
    overrides: Option<Vec<PreviewToggleValue>>,
    want_toggles: bool,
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

    let namespaces: Vec<String> = parsed
        .iter()
        .filter_map(|(_, _, lines)| variants::namespace_of(lines))
        .collect();
    let saved = variants::read_toggle_state(&toggle_dirs, &base_name, &namespaces);
    toggle_state.absorb(&saved);

    // System values 3DMigoto supplies at runtime. `DRAW_TYPE == 1` is the
    // normal colour pass; `$active` and `$active0`/`$active1`/… mark the
    // equipped mod; a value saved by the user still wins because it was
    // absorbed above.
    toggle_state.set_if_absent("draw_type", "1");
    toggle_state.set_if_absent("active", "1");
    for (_, _, lines) in &parsed {
        for flag in variants::collect_active_flags(lines) {
            toggle_state.set_if_absent(&flag, "1");
        }
    }

    // The viewer's explicit toggle choices. Only variables the mod actually
    // gates a binding on are accepted, so a stale control cannot perturb the
    // preview. Applied once before `[Present]` (so a selector override
    // propagates to its derived guards) and again after it (so an override of a
    // derived guard itself wins).
    let gate_variables: BTreeSet<String> = parsed
        .iter()
        .flat_map(|(_, _, lines)| variants::condition_variables(lines))
        .collect();
    let overrides = overrides.unwrap_or_default();
    apply_overrides(&mut toggle_state, &overrides, &gate_variables);

    // `[Present]` derives the draw toggles from the user's menu selection each
    // frame; replay it so the preview draws the outfit the game would.
    for (_, _, lines) in &parsed {
        variants::apply_present_assignments(lines, &mut toggle_state);
    }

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
    let line_slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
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

    // A buffer the INI binds as the vertex position counts even when its file
    // name does not spell "position": dumps and hand-edited mods ship
    // `LindBunnyPosed.buf` or `BodyPos.buf` beside a `vb0 =` line.
    let position_buffers: Vec<IniResource> = buffers
        .iter()
        .filter(|buffer| buffer.is_position() || harvest.binds_as_position(&buffer.section))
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
    let mut part_scales: Vec<(String, Option<f32>)> = Vec::new();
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
    // One decode per colour map for the whole preview, however many parts bind it.
    let mut texture_cache = TextureCache::default();

    // The normal maps this mod ships, by lower-cased stem (catching *NormalMap,
    // *Normal, *_NRM, *_Norm, *_NM across all XXMI games).
    let normal_maps: Vec<(String, PathBuf)> = textures
        .iter()
        .filter(|texture| roles::is_normal_name(&texture.lower_stem()))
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
        let stride = resource.stride.filter(|stride| *stride > 0)? as usize;
        let path = resolve_file(&root, resource)?;
        let bytes = std::fs::metadata(path).ok()?.len() as usize;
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

        let Some((stride, vertex_count, position_format)) = decode::position_layout_for(
            &bytes,
            position.stride,
            position.format.as_deref(),
            &mut warnings,
        ) else {
            warnings.push(format!(
                "{label}: no vertex stride fits {} bytes; skipped.",
                bytes.len()
            ));
            continue;
        };

        let vertices = decode::read_positions_as(&bytes, stride, vertex_count, position_format);
        // Extract authored normals from stride >= 24 position streams when
        // valid; verified against each piece's triangle planes before use.
        let authored_normals =
            decode::read_authored_normals(&bytes, stride, vertex_count, position_format);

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

        // A component can be split over several index buffers. Sections that
        // share a `match_first_index` are alternative resolutions of the same
        // slice; distinct values are consecutive slices (lower body, upper
        // body, accessories) and every active slice belongs in the preview.
        let plans = select_index_plan(
            &root,
            &buffers,
            &key,
            &position.section,
            vertex_count,
            &harvest,
            &index_metrics,
            &tight_fit,
        );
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
                    recolor: None,
                });
            }
        } else {
            let plan_count = plans.len();
            for plan in plans {
                // The mod comments out this buffer's `drawindexed`, its hash
                // group sets `handling = skip`, and nothing replaces the draw:
                // in game nothing is drawn here. S11's bag (BodyB) and
                // Soukaku's mask are removed exactly this way. A commented draw
                // in a hash that is not skipped, or whose group carries
                // `drawindexed = auto`, keeps the whole-buffer fallback because
                // the game still draws it.
                if plan.ranges.is_none() && harvest.omits_index_draw(&plan.resource.section) {
                    continue;
                }
                let Some(index_path) = resolve_file(&root, &plan.resource) else {
                    warnings.push(format!(
                        "{label}: index buffer {} was not found on disk.",
                        plan.resource.filename.clone().unwrap_or_default()
                    ));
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
                    continue;
                };

                let base_label = if plan_count > 1 {
                    part_label(&plan.resource)
                } else {
                    label.clone()
                };

                if let Some(ranges) = &plan.ranges {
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

                    // Group sub-draws by `(colour map, normal map, recolour spec)`
                    // so ranges that share a material stay one draw call while
                    // material swaps (e.g. Lindverne stockings NormalMap vs
                    // NormalMap1) split cleanly.
                    let mut groups: Vec<(
                        Option<String>,
                        Option<String>,
                        Option<RecolorSpec>,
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
                        match groups.iter_mut().find(|(texture, normal, spec, _)| {
                            texture == &range.texture
                                && normal == &range.normal
                                && spec == &recolor
                        }) {
                            Some((_, _, _, buffer)) => buffer.extend_from_slice(slice),
                            None => groups.push((
                                range.texture.clone(),
                                range.normal.clone(),
                                recolor,
                                slice.to_vec(),
                            )),
                        }
                    }
                    if kept < indices.len() {
                        culled_tris += (indices.len() - kept) / 3;
                    }

                    let multiple = groups.len() > 1;
                    for (texture, normal, recolor, group_indices) in groups {
                        if group_indices.is_empty() {
                            continue;
                        }
                        let piece_label = if multiple {
                            let tag = match texture.as_deref() {
                                Some(resource) => short_texture_tag(resource),
                                None => "original".to_string(),
                            };
                            format!("{base_label} [{tag}]")
                        } else {
                            base_label.clone()
                        };
                        pieces.push(RenderPiece {
                            label: piece_label,
                            indices: group_indices,
                            index_resource: Some(plan.resource.clone()),
                            texture,
                            normal,
                            recolor,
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
                    recolor: None,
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

            let mut texture_match = if let Some(name) = piece.texture.as_deref() {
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
            if texture_match.key.is_none() && texture_match.error.is_none() {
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

            let scale = median_triangle_edge(&piece_vertices, &piece_indices);
            part_scales.push((position.section.to_ascii_lowercase(), scale));

            let label = piece.label.clone();
            // Resolve normal map: explicit INI binding first (`Resource\*\NormalMap`
            // or ORFix `ps-t0 = Resource*NormalMap`), then filename prefix match.
            let bound_normal_name = piece.normal.as_deref().or_else(|| {
                piece
                    .index_resource
                    .as_ref()
                    .and_then(|res| harvest.normal_for_index(&res.section))
            });
            let explicit_normal_path = bound_normal_name.and_then(|name| {
                let found = textures
                    .iter()
                    .find(|t| {
                        t.section.eq_ignore_ascii_case(name)
                            && (piece_scope.is_none() || t.scope_dir() == piece_scope)
                    })
                    .or_else(|| textures.iter().find(|t| t.section.eq_ignore_ascii_case(name)));
                found.and_then(|t| resolve_file(&root, t))
            });
            let normal = explicit_normal_path
                .map(|p| p.to_string_lossy().to_string())
                .or_else(|| {
                    pick_normal_map(
                        &normal_maps,
                        &[
                            piece.texture.as_deref().unwrap_or_default(),
                            &piece.label,
                            &key,
                        ],
                    )
                })
                .and_then(|path| texture_cache.load(Path::new(&path), false).ok())
                .map(|texture| texture.key.clone());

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
                recolor: piece.recolor,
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
                .filter_map(|index| part_scales[*index].1)
                .collect();
            medians.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let reference = medians[medians.len() / 2];
            for index in group {
                if part_scales[index]
                    .1
                    .is_some_and(|scale| scale > reference * 6.0)
                {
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
            &toggle_state,
            &harvest,
            Some(&known_resources),
        );
        remember_context(PreviewContext {
            folder: folder_name.to_string(),
            overrides: overrides.clone(),
            parsed: parsed.clone(),
            source: prepared_source,
            known_resources,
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
        toggles_applied: hidden_parts > 0 || culled_tris > 0 || saved.from_user_config,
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
        .map(|texture| texture.width as usize * texture.height as usize * 4)
        .sum();
    // One line per request: the preview is the slowest thing the app does, and
    // these numbers say which stage to look at without a profiler.
    log::info!(
        "{folder_name}: preview in {}ms (ini {}ms, scan {}ms, decode {}ms, toggles {}ms, mesh {:.2} MB on the wire ({:.2} MB packed from {:.2} MB of buffers), textures {:.1} MB in {} maps, parts {})",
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

/// Apply the viewer's toggle overrides.
///
/// Two filters keep a stale or malformed control from perturbing the preview:
/// the name must be a variable the mod actually gates a binding on, and the
/// value must be a numeric literal (the viewer only offers numeric options).
fn apply_overrides(
    state: &mut ToggleState,
    overrides: &[PreviewToggleValue],
    allowed: &BTreeSet<String>,
) {
    for entry in overrides {
        let name = entry
            .name
            .trim()
            .trim_start_matches('$')
            .to_ascii_lowercase();
        if name.is_empty() || !allowed.contains(&name) {
            continue;
        }
        // Normalize (`1.0` → `1`) so an override compares equal to the values
        // the INI declares.
        let Some(value) = variants::numeric_literal(&entry.value) else {
            continue;
        };
        state.set(&name, &value);
    }
}

/// Candidate toggle variables and the numeric values the INI gives them,
/// merged across every INI of the mod.
///
/// A variable is a candidate when the mod's own controls can change it: a
/// `[Key*]` section binds it (the key editor's notion of a user toggle), or the
/// mod assigns it from itself (`$jacket = 1 - $jacket`, `$page = $page + 1`),
/// which is how the in-game slot menu drives its item flags — Sunna's and
/// Yuzuha's mods have no `[Key*]` binding for those at all. Internal flags (a
/// `[Constants]` default nobody assigns, a `[Present]`-derived guard, a
/// condition-only knob) can change the mesh too, but the user has no in-game
/// control for them, so they must never appear as a preview control. Values
/// still come from every assignment and comparison in the mod, so a control's
/// option list can live apart from the `[Constants]` default it overrides.
fn toggle_candidates(
    parsed: &[ParsedIni],
    state: &ToggleState,
) -> BTreeMap<String, BTreeSet<String>> {
    let slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    let mut declared: BTreeSet<String> = variants::key_run_variables_many(&slices);
    for (_, _, lines) in parsed {
        declared.extend(variants::key_toggle_variables(lines));
        declared.extend(variants::self_toggled_variables(lines));
    }

    let mut candidates: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in parsed
        .iter()
        .flat_map(|(_, _, lines)| variants::condition_variables(lines))
        .filter(|name| declared.contains(name))
    {
        let values = candidates.entry(name.clone()).or_default();
        for (_, _, lines) in parsed {
            values.extend(variants::candidate_values(lines, &name));
        }
    }
    for (name, values) in &mut candidates {
        if let Some(current) = state.value(name).and_then(variants::numeric_literal) {
            values.insert(current);
        }
        // 3DMigoto's boolean idiom writes only one branch (`if $x == 0 ... else
        // ...`), so a lone `0` or `1` is completed to the pair. A selector that
        // already lists several values keeps exactly its declared domain.
        if values.len() == 1 {
            if values.contains("0") {
                values.insert("1".to_string());
            } else if values.contains("1") {
                values.insert("0".to_string());
            }
        }
    }
    candidates
}

/// Harvest every file without preparing them first. Test-only: the preview path
/// prepares the files once and reuses them across its probes.
#[cfg(test)]
fn harvest_all(parsed: &[ParsedIni], state: &ToggleState) -> Harvest {
    let slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    let source = variants::prepare_many(&slices);
    let mut harvest = variants::harvest_with(&source, state);
    harvest.share_hash_colours();
    harvest
}

fn harvest_source_merged(source: &variants::HarvestSource, state: &ToggleState) -> Harvest {
    let mut harvest = variants::harvest_with(source, state);
    harvest.share_hash_colours();
    harvest
}

/// A copy of the state as `build_preview` leaves it after applying one toggle
/// override: the override goes on before `[Present]` replay (so a selector
/// propagates to its derived guards) and again after it (so a direct override
/// of a derived guard wins). Probing without this replay would miss every
/// selector whose visible effect is mediated by `[Present]` and hide its
/// control.
fn probe_state(
    state: &ToggleState,
    parsed: &[ParsedIni],
    name: &str,
    value: &str,
) -> ToggleState {
    let mut probe = state.clone();
    probe.set(name, value);
    for (_, _, lines) in parsed {
        variants::apply_present_assignments(lines, &mut probe);
    }
    probe.set(name, value);
    probe
}

/// Variables whose value actually changes what the preview draws.
///
/// A candidate is a `$variable` used in an `if` / `elif` / `else if` condition
/// with at least two known numeric values *and* changeable from the mod's own
/// controls: a `$name = ...` assignment inside a `[Key*]` section, or an
/// assignment that reads the variable it writes (the slot menu's item toggles).
/// Internal/derived flags (a `[Constants]` default, `[Present]` guards,
/// condition-only knobs) change the mesh too but are not in-game controls, so
/// they are never offered. Beyond that gate, a candidate is exposed only when at
/// least one alternative value produces a different harvest fingerprint than the
/// state the model is rendered with, so a control appears exactly when it changes
/// the mesh, its parts, the colour map resolved for a part/index buffer, or the
/// draw ranges the game submits. Data maps (normal/light/glow/...) and null
/// placeholders are not part of the fingerprint, so a toggle that only rebinds
/// one of those earns no control. Variables that gate nothing on screen are
/// never returned.
#[cfg(test)]
fn supported_toggles(
    parsed: &[ParsedIni],
    state: &ToggleState,
    harvest: &Harvest,
) -> Vec<PreviewToggle> {
    let slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    let source = variants::prepare_many(&slices);
    supported_toggles_with_source(parsed, &source, state, harvest, None)
}

fn supported_toggles_with_source(
    parsed: &[ParsedIni],
    source: &variants::HarvestSource,
    state: &ToggleState,
    harvest: &Harvest,
    known_resources: Option<&HashSet<String>>,
) -> Vec<PreviewToggle> {
    let baseline = variants::harvest_signature_for_resources(harvest, known_resources);

    // Only a variable currently in a numeric state can be shown as a discrete
    // control, and a variable with fewer than two values has nothing to choose.
    let candidates: Vec<(String, String, Vec<String>)> = toggle_candidates(parsed, state)
        .into_iter()
        .filter(|(_, options)| options.len() >= 2)
        .filter_map(|(name, options)| {
            let current = state
                .value(&name)
                .and_then(variants::numeric_literal)
                .or_else(|| options.contains("0").then(|| "0".to_string()))?;
            Some((name, current, sorted_options(options)))
        })
        .collect();

    log::info!(
        "toggles: {} candidates over {} INIs / {} lines",
        candidates.len(),
        parsed.len(),
        parsed.iter().map(|(_, _, lines)| lines.len()).sum::<usize>()
    );

    // Parallelize across candidates, stopping as soon as ANY alternative option
    // proves a candidate alters the rendered 3D model (early exit).
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let chunk = candidates.len().div_ceil(cores).max(1);
    let mut hits = vec![false; candidates.len()];

    let candidates_ref = &candidates;
    let baseline_ref = &baseline;

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (chunk_idx, slice) in candidates_ref.chunks(chunk).enumerate() {
            handles.push(scope.spawn(move || {
                slice
                    .iter()
                    .enumerate()
                    .map(|(offset, (name, current, options))| {
                        let changed = options.iter().any(|opt| {
                            if opt == current {
                                return false;
                            }
                            let probe = probe_state(state, parsed, name, opt);
                            let sig = variants::harvest_signature_for_resources(
                                &harvest_source_merged(source, &probe),
                                known_resources,
                            );
                            sig != *baseline_ref
                        });
                        (chunk_idx * chunk + offset, changed)
                    })
                    .collect::<Vec<(usize, bool)>>()
            }));
        }

        for handle in handles {
            let Ok(out) = handle.join() else {
                continue;
            };
            for (slot, hit) in out {
                if let Some(entry) = hits.get_mut(slot) {
                    *entry = hit;
                }
            }
        }
    });

    let ms_labels = ms_toggle_labels(parsed);
    let mut comment_labels: HashMap<String, String> = HashMap::new();
    for (_, _, lines) in parsed {
        for (k, v) in variants::comment_toggle_labels(lines) {
            comment_labels.entry(k).or_insert(v);
        }
    }

    candidates
        .into_iter()
        .zip(hits)
        .filter_map(|((name, current, options), hit)| {
            if !hit {
                return None;
            }
            let label = ms_labels
                .get(&name)
                .or_else(|| comment_labels.get(&name))
                .cloned()
                .unwrap_or_else(|| toggle_label(&name));
            Some(PreviewToggle {
                label,
                name,
                value: current,
                options,
            })
        })
        .collect()
}

/// Human-readable names embedded by Modding Studio (`; Modding Studio toggle data: <base64>`),
/// keyed by `ms_toggle_<id>`. Unparseable or oversized comments are ignored so
/// an edited INI still shows the fallback `toggle_label`.
fn ms_toggle_labels(parsed: &[ParsedIni]) -> HashMap<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    const PREFIX: &str = "; Modding Studio toggle data:";
    const MAX_ENCODED_BYTES: usize = 256 * 1024;

    let mut labels = HashMap::new();
    for (_, _, lines) in parsed {
        for line in lines {
            let trimmed = line.text.trim();
            let Some(rest) = trimmed.strip_prefix(PREFIX) else {
                continue;
            };
            let encoded = rest.trim();
            if encoded.is_empty() || encoded.len() > MAX_ENCODED_BYTES {
                continue;
            }
            let Ok(bytes) = STANDARD.decode(encoded) else {
                continue;
            };
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                continue;
            };
            let Some(toggles) = value.get("toggles").and_then(|entry| entry.as_object()) else {
                continue;
            };
            for (id, meta) in toggles {
                let Some(name) = meta
                    .get("name")
                    .and_then(|entry| entry.as_str())
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                labels.insert(
                    format!("ms_toggle_{}", id.trim().to_ascii_lowercase()),
                    name.to_string(),
                );
            }
        }
    }
    labels
}

/// Numeric values in value order (`2` before `10`), falling back to text order
/// for any non-numeric option.
fn sorted_options(options: BTreeSet<String>) -> Vec<String> {
    let mut values: Vec<String> = options.into_iter().collect();
    values.sort_by(|a, b| match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(a), Ok(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.cmp(b),
    });
    values
}

/// `show_hat` → `Show hat`, `swapkey` → `Swapkey`.
fn toggle_label(name: &str) -> String {
    let cleaned = name.trim_start_matches('$').replace('_', " ");
    let mut chars = cleaned.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn part_label(resource: &IniResource) -> String {
    let stem = resource.file_stem();
    let lower = stem.to_ascii_lowercase();

    for marker in [
        "position", "texcoord", "blend", "vertex", "indices", "index",
    ] {
        if let Some(found) = lower.find(marker) {
            let trimmed = stem[..found]
                .trim_matches(|character| character == '_' || character == '-' || character == '.');
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }

    if stem.is_empty() {
        "Mesh".to_string()
    } else {
        stem
    }
}

/// Find a matching buffer by shared component key. Falls back to a loose
/// component-core match (`AriaKFCTopA` ← `AriaKFCTop`), then to the only
/// candidate, then to unnamed buffers.
fn find_sibling(
    buffers: &[IniResource],
    key: &str,
    matcher: fn(&IniResource) -> bool,
    harvest: &Harvest,
) -> Option<IniResource> {
    let mut candidates: Vec<&IniResource> =
        buffers.iter().filter(|buffer| matcher(buffer)).collect();

    // When several buffers share the component (`BodyAIB` / `BodyBIB`, a flat
    // copy beside the real mesh), the variant the toggle state draws must win
    // over whichever one happened to appear first in the INI.
    candidates.sort_by_key(|buffer| {
        !harvest
            .active
            .contains(&buffer.section.to_ascii_lowercase())
    });

    if !key.is_empty() {
        if let Some(found) = candidates.iter().find(|buffer| buffer.part_key() == key) {
            return Some((*found).clone());
        }

        // Index buffers usually carry a short qualifier the position buffer
        // lacks (`AriaKFCTopA.ib` for `AriaKFCTopPosition.buf`).
        let key_core = resources::component_core(key);
        let loose: Vec<(&IniResource, String)> = candidates
            .iter()
            .map(|buffer| (*buffer, resources::component_core(&buffer.part_key())))
            .filter(|(_, core)| resources::cores_match(core, &key_core))
            .collect();
        if let Some((best, _)) = loose
            .iter()
            .min_by_key(|(_, core)| core.len().abs_diff(key_core.len()))
        {
            let found = (**best).clone();
            return Some(found);
        }
    }

    if candidates.len() == 1 {
        return Some(candidates[0].clone());
    }

    candidates
        .iter()
        .find(|buffer| buffer.part_key().is_empty())
        .map(|buffer| (*buffer).clone())
}

struct RenderPiece {
    label: String,
    indices: Vec<u32>,
    index_resource: Option<IniResource>,
    /// Colour-map resource bound for this specific sub-draw range. `None` keeps
    /// the section-level matching for pieces that were not split by texture.
    texture: Option<String>,
    /// Normal-map resource bound for this specific sub-draw range, if any.
    normal: Option<String>,
    /// The Modding Studio recolour the range's colour map goes through, already
    /// resolved from the mod's constants. Two ranges with the same colour map
    /// and the same transform are one material.
    recolor: Option<RecolorSpec>,
}

struct IndexPlan {
    resource: IniResource,
    ranges: Option<Vec<variants::DrawRange>>,
}

/// Size and highest index of one index buffer, read once per preview. A dump
/// binds its index buffers in sections that carry no `vb0` at all (the section
/// only skips the game's draw and runs command lists), so the data is the only
/// evidence of which mesh a buffer draws.
#[derive(Debug, Clone, Copy)]
struct IndexMetrics {
    /// How many indices the file holds.
    entries: u32,
    /// The highest index in it: the position must have more vertices than this.
    max_index: u32,
}

/// Read an index buffer's size and highest index, caching the raw bytes so the
/// piece builder never hits disk a second time for the same file.
fn read_index_metrics_cached(
    root: &Path,
    buffer: &IniResource,
    cache: &mut HashMap<PathBuf, Vec<u8>>,
) -> Option<IndexMetrics> {
    let layout = decode::IndexLayout::from_format(buffer.format.as_deref())?;
    let path = resolve_file(root, buffer)?;
    let bytes = match cache.get(&path) {
        Some(cached) => cached.as_slice(),
        None => {
            let loaded = read_limited(&path).ok()?;
            cache.insert(path.clone(), loaded);
            cache.get(&path)?.as_slice()
        }
    };

    let mut entries = 0u32;
    let mut max_index = 0u32;
    match layout {
        decode::IndexLayout::U16 => {
            for chunk in bytes.chunks_exact(2) {
                let value = u16::from_le_bytes([chunk[0], chunk[1]]) as u32;
                entries += 1;
                max_index = max_index.max(value);
            }
        }
        decode::IndexLayout::U32 => {
            for chunk in bytes.chunks_exact(4) {
                let value = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                entries += 1;
                max_index = max_index.max(value);
            }
        }
    }

    (entries > 0).then_some(IndexMetrics { entries, max_index })
}

/// The normal map for one part: the candidate whose file name shares the longest
/// prefix with the names the part is known by (stripping any leading `Resource`
/// section prefix and punctuation so `Resource-c0975bbf-64986-0-DiffuseMap`
/// matches `c0975bbf-64986-0-NormalMap`).
fn pick_normal_map(candidates: &[(String, PathBuf)], names: &[&str]) -> Option<String> {
    let normalize = |raw: &str| {
        let lower = raw.to_ascii_lowercase();
        let stripped = lower
            .strip_prefix("resource")
            .unwrap_or(&lower)
            .trim_start_matches(['_', '-', '.']);
        stripped.to_string()
    };
    let mut best: Option<(usize, String)> = None;

    for name in names {
        let lower = normalize(name);
        if lower.is_empty() {
            continue;
        }

        for (stem, path) in candidates {
            let clean_stem = stem.trim_start_matches(['_', '-', '.']);
            let shared = lower
                .bytes()
                .zip(clean_stem.bytes())
                .take_while(|(left, right)| left == right)
                .count();
            if shared < 4 {
                continue;
            }
            if best.as_ref().is_none_or(|(best_shared, _)| shared > *best_shared) {
                best = Some((shared, path.to_string_lossy().to_string()));
            }
        }
    }

    if best.is_none() && candidates.len() == 1 {
        return Some(candidates[0].1.to_string_lossy().to_string());
    }

    best.map(|(_, path)| path)
}

fn median_triangle_edge(vertices: &[[f32; 3]], indices: &[u32]) -> Option<f32> {
    const EDGE_SAMPLE: usize = 20_000;

    let triangles = indices.len() / 3;
    if triangles == 0 || vertices.is_empty() {
        return None;
    }

    let step = (triangles / EDGE_SAMPLE).max(1);
    let mut edges: Vec<f32> = Vec::with_capacity(triangles / step + 1);
    for (index, triangle) in indices.chunks_exact(3).enumerate() {
        if index % step != 0 {
            continue;
        }
        let Some(a) = triangle.first().and_then(|vertex| vertices.get(*vertex as usize)) else {
            continue;
        };
        let Some(b) = triangle.get(1).and_then(|vertex| vertices.get(*vertex as usize)) else {
            continue;
        };
        let Some(c) = triangle.get(2).and_then(|vertex| vertices.get(*vertex as usize)) else {
            continue;
        };

        let longest = vertex_distance(a, b)
            .max(vertex_distance(b, c))
            .max(vertex_distance(c, a));
        if longest.is_finite() {
            edges.push(longest);
        }
    }

    if edges.is_empty() {
        return None;
    }

    edges.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(edges[edges.len() / 2])
}

fn vertex_distance(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Buffers that match this position by size and could carry its UVs, most
/// likely first. A dump ships one buffer per attribute (`b004` position, `b002`
/// blend, `b005` texcoord) declared in that order, and the equal vertex count is
/// what identifies the texcoord among them; `decode::read_uvs` still has to
/// accept the layout before the part is drawn with it.
fn same_size_texcoords(
    root: &Path,
    buffers: &[IniResource],
    position: &IniResource,
    vertex_count: usize,
) -> Vec<IniResource> {
    /// Byte strides a texcoord is written with across ZZMI/GIMI/SRMI/WWMI/EFMI/HIMI.
    const UV_STRIDES: &[usize] = &[20, 8, 24, 12, 16, 28, 36, 32, 48, 44, 4, 40, 52, 56, 64];

    let position_stride = position.stride.unwrap_or_default();
    let mut found: Vec<(usize, IniResource)> = Vec::new();

    for buffer in buffers {
        if buffer.section.eq_ignore_ascii_case(&position.section) || buffer.is_index() {
            continue;
        }
        let Some(stride) = buffer.stride.filter(|stride| *stride > 0) else {
            continue;
        };
        if stride == position_stride {
            continue;
        }
        let Some(rank) = UV_STRIDES.iter().position(|likely| *likely == stride) else {
            continue;
        };
        let Some(path) = resolve_file(root, buffer) else {
            continue;
        };
        let Ok(bytes) = std::fs::metadata(&path) else {
            continue;
        };
        if bytes.len() as usize / stride != vertex_count {
            continue;
        }

        found.push((rank, buffer.clone()));
    }

    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.section.cmp(&b.1.section)));
    found.into_iter().map(|(_, buffer)| buffer).collect()
}

/// The texcoord a draw bound beside this position. Prefers any bound vertex
/// buffer explicitly named as a texcoord (critical for WWMI where `vb4` is
/// Texcoord and `vb1` is Normal/Tangent), then falls back to `vb1` for
/// anonymous shader dumps (`b004`/`b005`).
fn texcoord_from_draw(
    buffers: &[IniResource],
    position_section: &str,
    harvest: &Harvest,
) -> Option<IniResource> {
    let bindings = harvest.vertices_for_position(position_section);
    let resolve = |slot: Option<&str>| -> Option<IniResource> {
        bindings
            .iter()
            .find(|(bound, _)| slot.is_none_or(|wanted| bound == wanted))
            .and_then(|(_, resource)| {
                buffers
                    .iter()
                    .find(|buffer| buffer.section.eq_ignore_ascii_case(resource))
            })
            .cloned()
    };

    bindings
        .iter()
        .filter_map(|(_, resource)| {
            buffers
                .iter()
                .find(|buffer| buffer.section.eq_ignore_ascii_case(resource))
        })
        .find(|buffer| buffer.is_texcoord())
        .cloned()
        .or_else(|| resolve(Some("vb1")))
        .or_else(|| resolve(Some("vb4")))
        .or_else(|| resolve(Some("vb2")))
}

/// True when this index buffer may be drawn with this position: its highest
/// index has to fit the vertex buffer, and a buffer the INI never pairs with a
/// position belongs to the smallest position that can hold it. A buffer whose
/// active draws reach past the file is the game's captured mesh, not the file
/// shipped here, so it is left out.
fn index_fits_position(
    buffer: &IniResource,
    position_section: &str,
    position_vertices: usize,
    harvest: &Harvest,
    metrics: &HashMap<String, IndexMetrics>,
    tight_fit: &HashMap<String, String>,
) -> bool {
    let lower = buffer.section.to_ascii_lowercase();
    let Some(metric) = metrics.get(&lower) else {
        return true;
    };
    if metric.max_index as usize >= position_vertices {
        return false;
    }

    // The INI paired it itself (a draw binds this position and this buffer).
    if harvest.position_for_index(&buffer.section).is_some() {
        return true;
    }

    // A buffer whose own name matches this position draws this mesh whatever its
    // size suggests: `gourd3AIB` holds 24 vertices, which the smaller `gourd1`
    // would fit exactly, and its name is the only thing that says otherwise.
    let index_core = resources::component_core(&buffer.part_key());
    let position_core = resources::component_core(position_section);
    if !index_core.is_empty()
        && !position_core.is_empty()
        && resources::cores_match(&index_core, &position_core)
    {
        return true;
    }

    // A draw that *begins* past the end of the file is drawing some other
    // buffer: a dump re-draws the game's captured mesh through command lists
    // that name the captured index buffer, not the one shipped here. A draw
    // that only asks for more indices than the file holds is the same mesh
    // (S11 asks for 70221 of a 69273-index buffer) and stays.
    if let Some(ranges) = harvest.draws_for(&buffer.section) {
        if ranges
            .iter()
            .any(|range| range.start as u64 > metric.entries as u64)
        {
            return false;
        }
    }

    tight_fit
        .get(&lower)
        .is_some_and(|owner| owner.eq_ignore_ascii_case(position_section))
}



/// Index buffers that belong to one position. Consecutive slices of a split
/// mesh have different `match_first_index` values and are all kept; buffers
/// with the same value are alternative resolutions of one draw, so only the
/// best-ranked one survives.
fn select_index_plan(
    root: &Path,
    buffers: &[IniResource],
    key: &str,
    position_section: &str,
    position_vertices: usize,
    harvest: &Harvest,
    metrics: &HashMap<String, IndexMetrics>,
    tight_fit: &HashMap<String, String>,
) -> Vec<IndexPlan> {
    let position = buffers
        .iter()
        .find(|buffer| buffer.section.eq_ignore_ascii_case(position_section));
    // A merged mod keeps one folder per variant (`assets/variant_01`, `…/02`)
    // and gives all of them the same `003_…A.ib` name, so the *file path* is
    // what tells two candidates apart: an index buffer of another variant fits
    // this vertex buffer by count but indexes a different vertex layout, which
    // draws a mesh exploded across the stage. Every candidate list, fallbacks
    // included, stays inside the position's own folder.
    let position_core = resources::component_core(position_section);
    let fits = |buffer: &IniResource| {
        index_fits_position(
            buffer,
            position_section,
            position_vertices,
            harvest,
            metrics,
            tight_fit,
        )
    };

    let mut candidates: Vec<IniResource> = buffers
        .iter()
        .filter(|buffer| buffer.is_index())
        .filter(|buffer| !harvest.hides(&buffer.section))
        .filter(|buffer| !harvest.has_index_bindings() || harvest.binds_index(&buffer.section))
        .filter(|buffer| index_belongs(buffer, key, &position_core, position_section, harvest))
        .filter(|buffer| position.is_none_or(|own| same_variant(own, buffer)))
        .filter(|buffer| fits(buffer))
        .cloned()
        .collect();

    if candidates.is_empty() {
        // Nothing is named after this component, yet the mod binds index buffers
        // that 3DMigoto draws with this vertex buffer — a body VB beside pieces
        // named after themselves (`SunbringerUpperIB`, `SunbringerLowerIB`,
        // `…HeadEarsIB`). Take the index buffers this very position is drawn
        // with, so such a mod renders instead of reporting an empty mesh. An
        // index buffer another position owns stays there: a body VB must not
        // swallow the horns' IB just because its own name does not match.
        candidates = buffers
            .iter()
            .filter(|buffer| buffer.is_index())
            .filter(|buffer| !harvest.hides(&buffer.section))
            .filter(|buffer| !harvest.has_index_bindings() || harvest.binds_index(&buffer.section))
            .filter(|buffer| {
                harvest
                    .position_for_index(&buffer.section)
                    .is_none_or(|bound| harvest.is_position_alias(bound, position_section))
            })
            .filter(|buffer| position.is_none_or(|own| same_variant(own, buffer)))
            .filter(|buffer| fits(buffer))
            .cloned()
            .collect();
    }

    if candidates.is_empty() {
        // Fail open: a mod whose draws bind no position at all still renders,
        // as it did before the ownership check existed — but a buffer whose
        // indices cannot fit this vertex buffer is still left out, or the part
        // draws garbage.
        candidates = buffers
            .iter()
            .filter(|buffer| buffer.is_index())
            .filter(|buffer| !harvest.hides(&buffer.section))
            .filter(|buffer| !harvest.has_index_bindings() || harvest.binds_index(&buffer.section))
            .filter(|buffer| position.is_none_or(|own| same_variant(own, buffer)))
            .filter(|buffer| fits(buffer))
            .cloned()
            .collect();
    }

    // An IB's own component name outranks an alias mapping from a section that
    // also draws a sibling mesh. Belle binds the legs IB beside the body VB, so
    // the alias table says "legs" while the file clearly names the body. When
    // at least one IB is named after this component, drop IBs that are named
    // after a *different* component; unnamed/hash IBs stay (fail open).
    let key_core = resources::component_core(key);
    let self_named = |buffer: &IniResource| {
        let core = resources::component_core(&buffer.part_key());
        !core.is_empty()
            && ((!key_core.is_empty() && resources::cores_match(&core, &key_core))
                || (!position_core.is_empty() && resources::cores_match(&core, &position_core)))
    };
    if candidates.iter().any(self_named) {
        candidates.retain(|buffer| {
            self_named(buffer)
                || resources::component_core(&buffer.part_key()).is_empty()
                // A slice drawn with this very position is part of it however
                // its file is named: one merged vertex buffer can carry a head,
                // a body and their accessories under separate index buffers
                // (`Sunbringer Lindverne Bunny`).
                || harvest
                    .position_for_index(&buffer.section)
                    .is_some_and(|bound| harvest.is_position_alias(bound, position_section))
        });
    }

    candidates.sort_by_key(|buffer| index_rank(root, buffer, harvest, key, &position_core));

    let mut chosen: Vec<(u32, String, IniResource)> = Vec::new();
    for candidate in candidates {
        let first = harvest
            .index_first
            .get(&candidate.section.to_ascii_lowercase())
            .copied()
            .unwrap_or(0);
        let role = harvest
            .position_for_index(&candidate.section)
            .map(resources::component_core)
            .filter(|role| !role.is_empty())
            .unwrap_or_else(|| resources::component_core(&candidate.section));
        let ranges = harvest.draws_for(&candidate.section);
        if chosen.iter().any(|(own_first, own_role, own)| {
            *own_first == first
                && *own_role == role
                && same_draw_ranges(harvest.draws_for(&own.section), ranges)
        }) {
            continue;
        }
        chosen.push((first, role, candidate));
    }

    chosen.sort_by_key(|(first, _, _)| *first);
    chosen
        .into_iter()
        .map(|(_, _, resource)| {
            let ranges = harvest.draws_for(&resource.section).map(|ranges| {
                let mut unique: Vec<variants::DrawRange> = Vec::new();
                for range in ranges {
                    let Some(kept) = unique
                        .iter_mut()
                        .find(|kept| kept.count == range.count && kept.start == range.start)
                    else {
                        unique.push(range.clone());
                        continue;
                    };
                    // The same draw appears in the section that submits it and
                    // in the command list walked on its own; only the first
                    // knows the colour map in effect.
                    if kept.texture.is_none() && range.texture.is_some() {
                        *kept = range.clone();
                    }
                }
                unique
            });
            IndexPlan { resource, ranges }
        })
        .collect()
}

fn index_belongs(
    index: &IniResource,
    key: &str,
    position_core: &str,
    position_section: &str,
    harvest: &Harvest,
) -> bool {
    if let Some(mapped) = harvest.position_for_index(&index.section) {
        // The draw binds what the mod's compute shader filled; the geometry is
        // the file the shader read, which is this position.
        if harvest.is_position_alias(mapped, position_section) {
            return true;
        }

        let mapped_core = resources::component_core(mapped);
        // A mapped alias (`ResourceOutfitVB` → `outfit`) need not spell the
        // full component name; fall through to the IB's own name before
        // rejecting it.
        if !mapped_core.is_empty()
            && !position_core.is_empty()
            && resources::cores_match(&mapped_core, position_core)
        {
            return true;
        }
    }

    let index_key = index.part_key();
    if !key.is_empty() && index_key == *key {
        return true;
    }
    if key.is_empty() || index_key.is_empty() {
        return true;
    }

    resources::cores_match(
        &resources::component_core(&index_key),
        &resources::component_core(key),
    )
}

/// True when two index buffers submit the same draws, which makes them
/// alternative resolutions of one slice (the game picks one). Two buffers of a
/// section that draws them in sequence submit different ranges and both belong.
fn same_draw_ranges(a: Option<&[variants::DrawRange]>, b: Option<&[variants::DrawRange]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let mut left: Vec<(u32, u32)> = a.iter().map(|range| (range.start, range.count)).collect();
            let mut right: Vec<(u32, u32)> = b.iter().map(|range| (range.start, range.count)).collect();
            left.sort_unstable();
            left.dedup();
            right.sort_unstable();
            right.dedup();
            left == right
        }
        _ => false,
    }
}

fn index_rank(
    root: &Path,
    resource: &IniResource,
    harvest: &Harvest,
    key: &str,
    position_core: &str,
) -> (u8, u8, u8, String) {
    let name = resource.section.to_ascii_lowercase();
    let index_core = resources::component_core(&resource.part_key());
    let key_core = resources::component_core(key);

    // An IB whose own name names this component is a better fit than one that
    // only happens to be bound through `vb0` in a section that draws several
    // meshes (Miyabi draws the 981 buffer under both VB resources).
    let named = (!key.is_empty() && resource.part_key() == *key)
        || (!key_core.is_empty()
            && !index_core.is_empty()
            && resources::cores_match(&index_core, &key_core))
        || (!position_core.is_empty()
            && !index_core.is_empty()
            && resources::cores_match(&index_core, position_core));
    let mapped = harvest
        .position_for_index(&resource.section)
        .map(resources::component_core)
        .is_some_and(|core| {
            !core.is_empty()
                && !position_core.is_empty()
                && resources::cores_match(&core, position_core)
        });
    let identity = if named {
        0
    } else if mapped {
        1
    } else {
        2
    };

    let tier = if harvest.active.contains(&name) {
        0
    } else if harvest.inactive.contains(&name) {
        2
    } else {
        1
    };
    // The IB declared by the INI at the mod root outranks one from a sub-INI
    // when both describe the same component.
    let root_rank = if resource.scope_dir() == Some(root) {
        0
    } else {
        1
    };
    (identity, tier, root_rank, name)
}

/// Two buffers belong to the same mod variant when they live in the same
/// subdirectory (Grace/Rina ship several `.01`–`.04` copies side by side).
fn same_variant(left: &IniResource, right: &IniResource) -> bool {
    fn scope(resource: &IniResource) -> Option<String> {
        let name = resource.filename.as_deref()?.replace('\\', "/");
        let (dir, _) = name.rsplit_once('/')?;
        let dir = dir
            .trim_start_matches("./")
            .trim_matches('/')
            .to_ascii_lowercase();
        (!dir.is_empty()).then_some(dir)
    }

    match (scope(left), scope(right)) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

fn resolve_indices(
    root: &Path,
    buffers: &[IniResource],
    key: &str,
    vertex_count: usize,
    harvest: &Harvest,
    warnings: &mut Vec<String>,
    label: &str,
) -> (Option<Vec<u32>>, Option<IniResource>) {
    let Some(index_resource) = find_sibling(buffers, key, IniResource::is_index, harvest) else {
        if vertex_count % 3 == 0 {
            warnings.push(format!(
                "{label}: no index buffer; assuming sequential triangles."
            ));
            return (Some(decode::sequential_indices(vertex_count)), None);
        }
        return (None, None);
    };

    let Some(path) = resolve_file(root, &index_resource) else {
        warnings.push(format!(
            "{label}: index buffer {} was not found on disk.",
            index_resource.filename.clone().unwrap_or_default()
        ));
        return (None, None);
    };

    let Ok(bytes) = read_limited(&path) else {
        warnings.push(format!(
            "{label}: could not read the index buffer {}.",
            index_resource.filename.clone().unwrap_or_default()
        ));
        return (None, None);
    };

    match decode::decode_indices(
        &bytes,
        vertex_count,
        index_resource.format.as_deref(),
        warnings,
    ) {
        Some(indices) => (Some(indices), Some(index_resource)),
        None => {
            warnings.push(format!(
                "{label}: index buffer does not fit the mesh; assuming sequential triangles."
            ));
            if vertex_count % 3 == 0 {
                (
                    Some(decode::sequential_indices(vertex_count)),
                    Some(index_resource),
                )
            } else {
                (None, None)
            }
        }
    }
}

/// One resolved colour map: the key of the decoded preview, any diagnostic, and
/// the source file.
#[derive(Debug, Default)]
struct TextureMatch {
    key: Option<String>,
    error: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    material: Option<String>,
}

/// Decoded colour maps, keyed by the file they were read from. A mod that binds
/// the same atlas to many sub-draws would otherwise decode and PNG-encode it
/// once per part. One installed mod binds three 8192x8192 BC7 maps to nearly
/// every draw, which made a single preview take over seven minutes.
#[derive(Default)]
struct TextureCache {
    entries: HashMap<(PathBuf, bool), Result<Arc<texture::PreparedTexture>, String>>,
    /// The textures this build actually painted with, one entry per file: the
    /// payload carries each preview once and parts point at it by key.
    used: BTreeMap<String, PreviewTexture>,
}

impl TextureCache {
    fn load(
        &mut self,
        path: &Path,
        srgb: bool,
    ) -> Result<Arc<texture::PreparedTexture>, String> {
        let key = (path.to_path_buf(), srgb);
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }

        let loaded =
            texture::load_preview_texture(path, srgb).map_err(|error| error.to_string());
        if let Ok(texture) = &loaded {
            self.used
                .entry(texture.key.clone())
                .or_insert_with(|| PreviewTexture {
                    width: texture.width as u32,
                    height: texture.height as u32,
                    srgb,
                    has_alpha: texture.has_alpha,
                });
        }
        self.entries.insert(key, loaded.clone());
        loaded
    }
}

fn load_texture(
    root: &Path,
    textures: &[IniResource],
    key: &str,
    preferred: Option<&str>,
    index: Option<&IniResource>,
    harvest: Option<&Harvest>,
    warnings: &mut Vec<String>,
    cache: &mut TextureCache,
) -> TextureMatch {
    let key_is_head = [
        "face", "head", "makeup", "eye", "iris", "mouth", "teeth", "brow",
    ]
    .iter()
    .any(|marker| key.contains(marker));

    let visible: Vec<&IniResource> = textures
        .iter()
        .filter(|texture| !harvest.is_some_and(|harvest| harvest.hides(&texture.section)))
        .filter(|texture| !is_ui_texture(texture))
        .filter(|texture| key_is_head || !is_head_texture(&texture.lower_stem()))
        .collect();

    if visible.is_empty() {
        return TextureMatch::default();
    }

    // The INI folder that submitted this draw, used to disambiguate resource
    // names that several sub-INIs redeclare with different files.
    let texture_scope = index.and_then(|index| index.scope_dir());

    let ib_core = index
        .map(|index| resources::component_core(&index.section))
        .unwrap_or_default();
    let source_confident = index.is_some_and(|index| {
        harvest
            .and_then(|harvest| {
                harvest
                    .index_texture_section
                    .get(&index.section.to_ascii_lowercase())
            })
            .is_some_and(|source| {
                !ib_core.is_empty()
                    && resources::cores_match(&resources::component_core(source), &ib_core)
            })
    });

    let preferred_texture = preferred
        .and_then(|preferred| named_resource(&visible, preferred, texture_scope))
        .filter(|chosen| !variants::is_data_texture_name(&chosen.lower_stem()));

    // A mod that binds a diffuse per index buffer is telling us exactly which
    // atlas paints which submesh. `component_core` collapses A/B/C as variants
    // of one component, so a buffer with no binding of its own must not inherit
    // a sibling's atlas through that core: the preview cannot know what that
    // draw is painted with in game (the loader's own state decides it, and this
    // code does not model it), so it renders neutral rather than borrowing -
    // S11's bag (S11BodyB) used to wear the body sheet that way.
    let mod_binds_per_ib = harvest.is_some_and(|harvest| !harvest.index_texture.is_empty());
    let own_ib_bound = index.is_some_and(|resource| {
        harvest.is_some_and(|harvest| {
            harvest
                .index_texture
                .contains_key(&resource.section.to_ascii_lowercase())
        })
    });
    let borrows_sibling_atlas = mod_binds_per_ib && !own_ib_bound;

    // 1. A binding made by the IB's own section is trustworthy even when the
    //    texture name does not contain the component (Yuzuha's Tenga skin).
    if source_confident {
        if let Some(chosen) = preferred_texture {
            return finish_texture(root, chosen, warnings, cache);
        }
    }

    // 2. The IB's own identity is the strongest signal for split and
    //    shader-dump meshes (Body1B → Body1BDiffuse, 981c1a1e → 981c1a1e…DiffuseMap).
    if ib_core.len() >= 2 {
        if let Some(chosen) = visible.iter().copied().find(|texture| {
            let stem = texture.lower_stem();
            !variants::is_data_texture_name(&stem)
                && stem.starts_with(&ib_core)
                && resolve_file(root, texture).is_some()
        }) {
            return finish_texture(root, chosen, warnings, cache);
        }
    }

    // 3. The explicit binding (diffuse/ps-t0/`this`) after the own-identity
    //    check, so a section that draws a sibling mesh cannot leak its colour
    //    map onto this one.
    if let Some(chosen) = preferred_texture {
        return finish_texture(root, chosen, warnings, cache);
    }

    // 4. A texture override (`TextureOverride…Diffuse`) supplies the colour
    //    map for the component named in its section. This covers `this = …`
    //    texture swaps, which have no mesh binding at all.
    if let Some(harvest) = harvest.filter(|_| !borrows_sibling_atlas) {
        let mut cores: Vec<String> = Vec::new();
        if !ib_core.is_empty() {
            cores.push(ib_core.clone());
        }
        if !key.is_empty() {
            cores.push(resources::component_core(key));
        }

        let mut best: Option<(usize, &str)> = None;
        for (section, target) in &harvest.named_textures {
            let core = resources::component_core(section);
            for mesh in &cores {
                if resources::cores_match(&core, mesh) {
                    let common = common_prefix_len(&core, mesh);
                    if best.is_none_or(|(length, _)| common > length) {
                        best = Some((common, target.as_str()));
                    }
                }
            }
        }

        if let Some((_, target)) = best {
            if let Some(chosen) = named_resource(&visible, target, texture_scope) {
                if !variants::is_data_texture_name(&chosen.lower_stem()) {
                    return finish_texture(root, chosen, warnings, cache);
                }
            }
        }
    }

    // 5. The full IB stem, then the resolved-link table.
    if let Some(index) = index {
        let stem = index.lower_stem();
        if !stem.is_empty() {
            if let Some(chosen) = visible.iter().copied().find(|texture| {
                let candidate = texture.lower_stem();
                !variants::is_data_texture_name(&candidate)
                    && candidate.starts_with(&stem)
                    && resolve_file(root, texture).is_some()
            }) {
                return finish_texture(root, chosen, warnings, cache);
            }
        }

        if let Some(harvest) = harvest.filter(|_| !borrows_sibling_atlas) {
            if let Some((_, target)) = harvest.links.iter().find(|(mesh, _)| {
                resources::cores_match(&resources::component_core(mesh), &ib_core)
            }) {
                if let Some(chosen) = named_resource(&visible, target, texture_scope) {
                    if !variants::is_data_texture_name(&chosen.lower_stem()) {
                        return finish_texture(root, chosen, warnings, cache);
                    }
                }
            }
        }
    }

    // 6. A colour map whose name mentions this component.
    let matching: Vec<&IniResource> = if borrows_sibling_atlas {
        Vec::new()
    } else {
        visible
            .iter()
            .copied()
            .filter(|texture| {
                !key.is_empty()
                    && !variants::is_data_texture_name(&texture.lower_stem())
                    && texture.lower_stem().contains(key)
            })
            .collect()
    };

    let chosen = matching
        .iter()
        .copied()
        .find(|texture| is_diffuse(&texture.lower_stem()))
        .or_else(|| {
            matching
                .iter()
                .copied()
                .find(|texture| !variants::is_data_texture_name(&texture.lower_stem()))
        });

    if let Some(chosen) = chosen {
        return finish_texture(root, chosen, warnings, cache);
    }

    // Nothing named this component. Leave it neutral: reusing the mod's only
    // colour map paints knives, glasses, and cloth with the skin atlas.
    TextureMatch::default()
}

fn is_ui_texture(texture: &IniResource) -> bool {
    let path = texture
        .filename
        .as_deref()
        .unwrap_or_default()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let stem = texture.lower_stem();

    path.contains("/toggles/")
        || path.contains("/toggle/")
        || ["renderimage", "credit", "preview", "menubg"]
            .iter()
            .any(|marker| stem.contains(marker))
}

fn common_prefix_len(left: &str, right: &str) -> usize {
    left.chars()
        .zip(right.chars())
        .take_while(|(left, right)| left == right)
        .count()
}

/// Face/makeup maps belong to the head. Painting a body component with one is
/// worse than leaving it neutral.
fn is_head_texture(stem: &str) -> bool {
    [
        "face", "makeup", "blush", "lips", "iris", "eyebrow", "eyelash", "teeth", "mouth",
    ]
    .iter()
    .any(|marker| stem.contains(marker))
}

fn is_diffuse(stem: &str) -> bool {
    !variants::is_data_texture_name(stem)
        && (stem.contains("diffuse")
            || stem.contains("albedo")
            || stem.contains("basecolor")
            || stem.contains("base_color"))
}

/// The colour transform a Modding Studio recolour pass applies to its diffuse,
/// read from the `$ms_color_<id>_<field>` constants the tool writes (and, when
/// the game saved its own values, from `d3dx_user.ini` through the toggle
/// state).
///
/// The pass is inert unless the mod's own gate inside `CommandListMSColor_<id>`
/// is open — a strength of 0, or the untouched HSL triple the tool's *reset*
/// writes, leaves the texel alone — so a mod that ships a recolour but has it
/// switched off previews exactly as the game draws it.
fn recolor_spec(state: &ToggleState, id: &str) -> Option<RecolorSpec> {
    let value = |field: &str| {
        state
            .value(&format!("ms_color_{id}_{field}"))
            .and_then(|raw| raw.trim().parse::<f32>().ok())
    };

    // Every field the shader reads must be declared; a mod that writes only some
    // of them has no usable transform and is left alone.
    let mode = value("mode")?;
    let hue = value("hue")?;
    let saturation = value("saturation")?;
    let lightness = value("lightness")?;
    let strength = value("strength")?;
    let contrast = value("contrast")?;

    if strength == 0.0
        || (mode == 0.0
            && contrast == 0.5
            && hue == 0.5
            && saturation == 0.5
            && lightness == 0.5)
    {
        return None;
    }

    Some(RecolorSpec {
        mode,
        hue,
        saturation,
        lightness,
        strength,
        contrast,
        shadow: [
            value("shadow_r")?,
            value("shadow_g")?,
            value("shadow_b")?,
        ],
        highlight: [
            value("highlight_r")?,
            value("highlight_g")?,
            value("highlight_b")?,
        ],
    })
}

/// Match a texture resource by its `[Resource…]` section name (cover names
/// such as `ResourceBody.Base`) or by file stem.
fn named_resource<'a>(
    candidates: &[&'a IniResource],
    name: &str,
    scope: Option<&Path>,
) -> Option<&'a IniResource> {
    // Large multi-INI mods (a root body INI plus per-model subfolders) reuse
    // generic resource names like `Resource_Body_Diffuse` with different files.
    // Prefer the definition that lives in the same folder as the draw, so the
    // body does not get painted with a sibling model's atlas. Fall back to any
    // match: texture-only INIs legitimately declare colours away from the mesh.
    if let Some(scope) = scope {
        if let Some(chosen) = candidates.iter().copied().find(|texture| {
            texture.filename.is_some()
                && (texture.section.eq_ignore_ascii_case(name) || texture.lower_stem() == name)
                && texture.scope_dir() == Some(scope)
        }) {
            return Some(chosen);
        }
    }
    candidates.iter().copied().find(|texture| {
        texture.filename.is_some()
            && (texture.section.eq_ignore_ascii_case(name) || texture.lower_stem() == name)
    })
}

fn finish_texture(
    root: &Path,
    chosen: &IniResource,
    warnings: &mut Vec<String>,
    cache: &mut TextureCache,
) -> TextureMatch {
    let material = chosen.filename.clone();

    let Some(path) = resolve_file(root, chosen) else {
        let name = chosen.filename.clone().unwrap_or_default();
        warnings.push(format!("Texture {name} was not found on disk."));
        return TextureMatch {
            error: Some(format!("{name} is missing.")),
            material,
            ..TextureMatch::default()
        };
    };

    match cache.load(&path, true) {
        Ok(preview) => TextureMatch {
            key: Some(preview.key.clone()),
            error: None,
            material,
        },
        Err(error) => {
            // Same stable prefix as `finish_texture_path`: the panel counts it.
            warnings.push(format!(
                "texture could not be decoded and is shown untextured: {} ({error})",
                chosen.filename.clone().unwrap_or_default()
            ));
            TextureMatch {
                error: Some(error),
                material,
                ..TextureMatch::default()
            }
        }
    }
}

/// Load the colour map a specific sub-draw bound. When the resource has no file
/// on disk (a texture 3DMigoto captured from the running game) the part is left
/// neutral and the reason is reported instead of painting it with a sibling
/// section's atlas.
fn load_bound_texture(
    root: &Path,
    textures: &[IniResource],
    name: &str,
    scope: Option<&Path>,
    warnings: &mut Vec<String>,
    label: &str,
    cache: &mut TextureCache,
) -> TextureMatch {
    let candidates: Vec<&IniResource> = textures
        .iter()
        .filter(|texture| texture.filename.is_some())
        .collect();

    if let Some(chosen) = named_resource(&candidates, name, scope) {
        return finish_texture(root, chosen, warnings, cache);
    }

    warnings.push(format!(
        "{label}: this draw uses a texture captured from the running game ({name}) that is not stored on disk; rendered with the neutral material."
    ));
    TextureMatch::default()
}

fn finish_texture_path(
    path: &Path,
    warnings: &mut Vec<String>,
    cache: &mut TextureCache,
) -> TextureMatch {
    let material = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string());

    match cache.load(path, true) {
        Ok(preview) => TextureMatch {
            key: Some(preview.key.clone()),
            error: None,
            material,
        },
        Err(error) => {
            // A stable, user-facing prefix: the preview panel counts these to
            // say "N textures could not be decoded and are shown untextured".
            // `TEXTURE_WARNING_PREFIX` in ModDetailPanel.tsx matches it, and the
            // pipeline test below pins the wording.
            warnings.push(format!(
                "texture could not be decoded and is shown untextured: {} ({error})",
                path.display()
            ));
            TextureMatch {
                error: Some(error),
                material,
                ..TextureMatch::default()
            }
        }
    }
}

/// Component words that follow a character name in file, resource and mesh
/// names: `NekomataBodyPosition` → character `nekomata`, component `body`.
const COMPONENT_WORDS: &[&str] = &[
    "body", "legs", "leg", "hair", "face", "head", "coat", "gourd", "arm", "hand", "skin", "eye",
    "tail", "ear", "cloth", "weapon", "wing", "dress", "skirt", "shoe", "boot", "glove", "hat",
    "neck", "glass", "gun", "sword", "wea",
];

/// Split a name into the character it belongs to and the part it names. The
/// character is the leading alphabetic run before the first component word.
/// Names without a usable run (`A_Special_Day…`) yield `None`.
fn split_character_name(name: &str) -> Option<(String, String)> {
    let lower = name.to_ascii_lowercase();
    let run: String = lower
        .chars()
        .take_while(|character| character.is_ascii_alphabetic())
        .collect();
    if run.is_empty() {
        return None;
    }

    let mut cut = run.len();
    let mut component = String::new();
    for word in COMPONENT_WORDS {
        if let Some(position) = run.find(word) {
            if position > 0 && position < cut {
                cut = position;
                component = (*word).to_string();
            }
        }
    }

    let mut character = run[..cut].to_string();
    if let Some(stripped) = character.strip_suffix("mod") {
        if stripped.len() >= 4 {
            character = stripped.to_string();
        }
    }
    if character.len() < 4 {
        return None;
    }

    if component.is_empty() {
        // No known part word: the whole remainder is the component (usually
        // empty for a bare `BodyPosition` style name).
        component = run[cut..].to_string();
    }

    Some((character, component))
}

fn character_token(name: &str) -> Option<String> {
    split_character_name(name).map(|(character, _)| character)
}

/// Parts drawn on the character's body UV sheet. They may borrow another
/// mod's body atlas for the same character. Accessories (coat, gourd, glasses,
/// hair) have their own island and must never be painted with a body sheet.
fn is_body_group(component: Option<&str>) -> bool {
    matches!(
        component,
        Some(
            "body"
                | "legs"
                | "leg"
                | "arm"
                | "arms"
                | "hand"
                | "hands"
                | "skin"
                | "torso"
                | "waist"
                | "foot"
                | "feet"
        )
    )
}

/// A short, human readable tag for a bound colour resource, used to label the
/// per-material pieces a split section produces.
fn short_texture_tag(resource: &str) -> String {
    let mut tag = resource.to_ascii_lowercase();
    for prefix in ["textureoverride", "resource"] {
        if let Some(rest) = tag.strip_prefix(prefix) {
            tag = rest.to_string();
            break;
        }
    }
    tag = tag
        .trim_matches(|character: char| character == '_' || character == '-' || character == '.')
        .to_string();
    for marker in [
        "adiffuse",
        "bdiffuse",
        "cdiffuse",
        "diffuse",
        "albedo",
        "basecolor",
    ] {
        if let Some(position) = tag.find(marker) {
            // Tool-generated resource names put the distinguishing part *after*
            // the kind word (`ResourceMSDiffuse_c9c78ea5...`): keep it, or every
            // material of such a mod reads as the same `ms` chip.
            let tail = tag[position + marker.len()..]
                .trim_start_matches(|character: char| character == '_' || character == '-' || character == '.')
                .to_string();
            tag.truncate(position);
            if !tail.is_empty() {
                tag = format!("{} {tail}", tag.trim_end_matches(['_', '-', '.']));
            }
            break;
        }
    }
    let tag = tag
        .trim_matches(|character: char| character == '_' || character == '-' || character == '.');
    if tag.is_empty() {
        "texture".to_string()
    } else {
        tag.chars().take(20).collect()
    }
}

const MAX_LIBRARY_ENTRIES: usize = 4000;

/// Diffuse maps other installed mods ship, indexed by the character parsed out
/// of the file name. Used only as a last resort for a part whose own mod
/// deliberately leaves the colour to the game's original texture. Files under
/// the current mod are never considered.
#[derive(Default)]
struct TextureLibrary {
    entries: Vec<TextureEntry>,
}

struct TextureEntry {
    path: PathBuf,
    character: String,
    component: Option<String>,
    is_head: bool,
}

impl TextureLibrary {
    fn build(mods: &Path, root: &Path) -> Self {
        let mut library = TextureLibrary::default();
        let Ok(entries) = fs::read_dir(mods) else {
            return library;
        };

        for entry in entries.flatten() {
            if library.entries.len() >= MAX_LIBRARY_ENTRIES {
                break;
            }
            let dir = entry.path();
            if !dir.is_dir() || dir.as_path() == root {
                continue;
            }

            let mut files = Vec::new();
            collect_diffuse_files(&dir, 0, &mut files);
            for file in files {
                let stem = file
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if !is_diffuse(&stem) {
                    continue;
                }
                let Some((character, component)) = split_character_name(&stem) else {
                    continue;
                };
                library.entries.push(TextureEntry {
                    path: file,
                    character,
                    component: (!component.is_empty()).then_some(component),
                    is_head: is_head_texture(&stem),
                });
            }
        }

        library
    }

    fn find(&self, key: &str, character: &str, root: &Path) -> Option<PathBuf> {
        let wanted = split_character_name(key).map(|(_, component)| component);

        // 1. The same component on the same character is the strongest match.
        if let Some(wanted) = wanted.as_deref().filter(|component| !component.is_empty()) {
            if let Some(entry) = self.entries.iter().find(|entry| {
                entry.character == character
                    && entry.component.as_deref() == Some(wanted)
                    && !entry.path.starts_with(root)
            }) {
                return Some(entry.path.clone());
            }
        }

        // 2. Body-sheet parts (legs, arms, hands) share the body atlas.
        if is_body_group(wanted.as_deref()) {
            if let Some(entry) = self.entries.iter().find(|entry| {
                entry.character == character
                    && entry.component.as_deref() == Some("body")
                    && !entry.is_head
                    && !entry.path.starts_with(root)
            }) {
                return Some(entry.path.clone());
            }
        }

        None
    }
}

fn collect_diffuse_files(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth > 5 || files.len() > 2000 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with('.') || name.starts_with("disabled") {
                continue;
            }
            collect_diffuse_files(&path, depth + 1, files);
        } else if file_type.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".dds") {
                files.push(path);
            }
        }
    }
}

/// Normalise `folder.join(name)` and require the result to stay inside `root`.
/// `.` and `..` components are resolved lexically, so a declared
/// `..\textures\body\Blue.dds` is accepted when it stays under the mod folder
/// and refused the moment it climbs above it. Absolute and rooted paths are
/// only accepted when they already point inside `root`. Returns the normalised
/// path; the caller still checks that it is a real, symlink-confined file.
fn path_inside(root: &Path, folder: &Path, name: &str) -> Option<PathBuf> {
    let joined = folder.join(name);
    let remainder = joined.strip_prefix(root).ok()?;

    let mut depth: Vec<std::ffi::OsString> = Vec::new();
    for component in remainder.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if depth.pop().is_none() {
                    return None;
                }
            }
            Component::Normal(part) => depth.push(part.to_os_string()),
            Component::Prefix(_) | Component::RootDir => return None,
        }
    }

    let mut normalized = root.to_path_buf();
    for part in depth {
        normalized.push(part);
    }
    Some(normalized)
}

/// An existing file that is inside `root` once symlinks and junctions are
/// followed. `Path::starts_with` compares whole components, so a sibling folder
/// such as `<root>2` never counts as being inside `<root>`. The canonical path
/// is returned so later comparisons use one spelling.
fn confined_file(root: &Path, candidate: &Path) -> Option<PathBuf> {
    if !candidate.is_file() {
        return None;
    }

    let file = fs::canonicalize(candidate).ok()?;
    let root = fs::canonicalize(root).ok()?;
    file.starts_with(root).then_some(file)
}

/// Resolve a resource file inside the mod folder.
///
/// 3DMigoto resolves a relative `filename` against the folder of the INI that
/// declares it, which is `resolve_dir` (a folder scan records the folder it
/// walked). A name that carries a directory is a path: it resolves only in that
/// folder or as the same path from the mod root, never by bare name, so a
/// missing `.\Variant.02\Body.ib` cannot silently become a same-named file from
/// a sibling variant. A bare file name is a mod-relative reference and is
/// searched for in the whole mod. Every result must be a real file inside the
/// mod folder.
fn resolve_file(root: &Path, resource: &IniResource) -> Option<PathBuf> {
    let name = resource.filename.as_deref()?.replace('\\', "/");
    let folder = resource
        .resolve_dir
        .as_deref()
        .or(resource.base_dir.as_deref());

    if let Some(folder) = folder {
        if let Some(candidate) = path_inside(root, folder, &name) {
            if let Some(found) = confined_file(root, &candidate) {
                return Some(found);
            }
        }
    }

    if name.contains('/') {
        // An INI in a subfolder may also write the path from the mod root
        // (`Model/body.buf`). That is the declared path again, not a basename
        // substitution, and it still has to stay inside the mod folder.
        if let Some(candidate) = path_inside(root, root, &name) {
            if let Some(found) = confined_file(root, &candidate) {
                return Some(found);
            }
        }

        return None;
    }

    confined_file(root, &find_by_name(root, &name.to_ascii_lowercase(), 0)?)
}

fn dedupe_resources_by_path(root: &Path, resources: &mut Vec<IniResource>) {
    // Key on section *and* path: the same file may be declared under several
    // variant sections (`[ResourceBodyPosition.0]`…`.3`), and collapsing those
    // would erase the section identity the toggle ranking needs. A true
    // duplicate is the same section declared by two INIs.
    let mut seen: HashSet<(String, PathBuf)> = HashSet::new();
    resources.retain(|resource| {
        let path = resolve_file(root, resource).or_else(|| {
            resource
                .filename
                .as_deref()
                .map(|name| PathBuf::from(name.replace('\\', "/").to_ascii_lowercase()))
        });

        let Some(path) = path else {
            return true;
        };
        let key = (resource.section.to_ascii_lowercase(), path);
        seen.insert(key)
    });
}

/// Share explicit `stride` and `format` hints across resource sections that
/// point at the same physical buffer file (e.g., `[Resourcec0975bbfPosition]`
/// declares `stride = 40` while `[ResourceZZMS_SkinPosition_c0975bbf]` declares
/// `type = ByteAddressBuffer` with no stride for `Meshes/c0975bbf-Position.buf`).
fn propagate_file_layout_hints(root: &Path, buffers: &mut [IniResource]) {
    let mut resolved: Vec<Option<PathBuf>> = Vec::with_capacity(buffers.len());
    let mut stride_by_path: HashMap<PathBuf, usize> = HashMap::new();
    let mut format_by_path: HashMap<PathBuf, String> = HashMap::new();

    for buffer in buffers.iter() {
        let path = resolve_file(root, buffer);
        if let Some(ref p) = path {
            if let Some(s) = buffer.stride.filter(|s| *s > 0) {
                stride_by_path.entry(p.clone()).or_insert(s);
            }
            if let Some(ref f) = buffer.format {
                format_by_path.entry(p.clone()).or_insert_with(|| f.clone());
            }
        }
        resolved.push(path);
    }

    for (buffer, path) in buffers.iter_mut().zip(resolved) {
        let Some(p) = path else {
            continue;
        };
        if buffer.stride.is_none() {
            buffer.stride = stride_by_path.get(&p).copied();
        }
        if buffer.format.is_none() {
            buffer.format = format_by_path.get(&p).cloned();
        }
    }
}

fn find_by_name(dir: &Path, wanted: &str, depth: usize) -> Option<PathBuf> {
    if depth > 5 {
        return None;
    }

    let entries = fs::read_dir(dir).ok()?;
    let mut subdirectories = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };

        if file_type.is_file() && name == wanted {
            return Some(entry.path());
        }
        if file_type.is_dir() && !name.starts_with('.') {
            subdirectories.push(entry.path());
        }
    }

    // Iterate in a stable order: the fallback picks one file among same-named
    // copies, and a read_dir order that varies between machines would make the
    // same mod render differently.
    subdirectories.sort();

    for directory in subdirectories {
        if let Some(found) = find_by_name(&directory, wanted, depth + 1) {
            return Some(found);
        }
    }

    None
}

fn read_limited(path: &Path) -> AppResult<Vec<u8>> {
    let metadata = fs::metadata(path)?;

    if metadata.len() > MAX_RESOURCE_BYTES {
        return Err(AppError::Preview(format!(
            "{} is larger than {} MB.",
            path.display(),
            MAX_RESOURCE_BYTES / (1024 * 1024)
        )));
    }

    Ok(fs::read(path)?)
}

/// End-to-end checks against a synthetic mod folder: real INI text, real
/// `.buf`/`.ib`/`.dds` bytes on disk, through the same `build_preview` the UI
/// calls. Unit tests on the individual decoders cannot catch a wrong resource
/// classification, texture pick, or part split.
#[cfg(test)]
mod pipeline_tests {
    use super::*;
    use crate::mesh_loader::optimize::IndexFormat;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;

    struct Scratch {
        root: PathBuf,
        folder: String,
        dir: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);

            // Tests run in parallel, so each scratch folder needs its own root.
            let unique = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "zzmm-preview-{}-{unique}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            let dir = root.join(name);
            fs::create_dir_all(&dir).expect("mod folder");
            Self {
                root,
                folder: name.to_string(),
                dir,
            }
        }

        /// The app config folder the toggle store lives in.
        fn config_dir(&self) -> PathBuf {
            self.root.join("config")
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.dir.join(relative.replace('/', "\\"));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent folder");
            }
            fs::write(path, bytes).expect("write file");
        }

        fn write_text(&self, relative: &str, text: &str) {
            self.write(relative, text.as_bytes());
        }

        fn build(&self) -> AppResult<MeshPreview> {
            build_preview(&self.root, &self.folder, None, true)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// Positions packed into 40-byte ZZZ-style vertices with zero padding.
    fn position_buf(vertices: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for vertex in vertices {
            for value in vertex {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&[0u8; 28]);
        }
        bytes
    }

    fn u16_indices(indices: &[u16]) -> Vec<u8> {
        indices.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// Uncompressed 2x2 BGRA8 DDS with explicit masks, so `parse` sees the
    /// same pixel format a hand-made texture swap ships.
    fn bgra_dds(pixels: &[[u8; 4]; 4]) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&2u32.to_le_bytes());
        bytes[76..80].copy_from_slice(&8u32.to_le_bytes());
        bytes[84..88].copy_from_slice(&[0, 0, 0, 0]);
        bytes[88..92].copy_from_slice(&32u32.to_le_bytes());
        bytes[92..96].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        bytes[96..100].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        bytes[100..104].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        bytes[104..108].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        for &[r, g, b, a] in pixels {
            bytes.extend_from_slice(&[b, g, r, a]);
        }
        bytes
    }

    /// Decode one of a part's streams the way the viewer does: base64, then
    /// meshoptimizer's own decoder.
    fn vertex_stream<T: Clone + Default>(base64: &str, count: usize) -> Vec<T> {
        meshopt::decode_vertex_buffer::<T>(&STANDARD.decode(base64).expect("valid base64"), count)
            .expect("encoded vertex stream")
    }

    fn positions(part: &MeshPart) -> Vec<[f32; 3]> {
        vertex_stream(&part.positions, part.vertex_count as usize)
    }

    fn normals(part: &MeshPart) -> Vec<[f32; 3]> {
        vertex_stream(&part.normals, part.vertex_count as usize)
    }

    fn uvs(part: &MeshPart) -> Vec<[f32; 2]> {
        vertex_stream(&part.uvs, part.vertex_count as usize)
    }

    fn indices(part: &MeshPart) -> Vec<u32> {
        let bytes = STANDARD.decode(&part.indices).expect("valid base64");
        let count = part.triangle_count as usize * 3;

        match part.index_format {
            IndexFormat::U16 => meshopt::decode_index_buffer::<u16>(&bytes, count)
                .expect("encoded index buffer")
                .into_iter()
                .map(u32::from)
                .collect(),
            IndexFormat::U32 => {
                meshopt::decode_index_sequence::<u32>(&bytes, count).expect("encoded index buffer")
            }
        }
    }

    const BASIC_INI: &str = "\
[ResourceMyPropPosition]
filename = MyPropPosition.buf
stride = 40

[ResourceMyPropTexcoord]
filename = MyPropTexcoord.buf
stride = 20

[ResourceMyPropIB]
filename = MyProp.ib
format = DXGI_FORMAT_R16_UINT

[ResourceMyPropDiffuse]
filename = MyPropDiffuse.dds

[TextureOverrideMyProp]
hash = 12345678
vb0 = ResourceMyPropPosition
ib = ResourceMyPropIB
ps-t0 = ResourceMyPropDiffuse
drawindexed = 3, 0, 0
";

    fn basic_mod() -> Scratch {
        let scratch = Scratch::new("MyProp");
        scratch.write_text("MyProp.ini", BASIC_INI);
        scratch.write(
            "MyPropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        // f32 UV pairs at the start of a 20-byte texcoord vertex.
        let mut texcoord = Vec::new();
        for uv in [[0.0f32, 0.0f32], [0.5, 0.25], [1.0, 1.0]] {
            for value in uv {
                texcoord.extend_from_slice(&value.to_le_bytes());
            }
            texcoord.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("MyPropTexcoord.buf", &texcoord);
        scratch.write("MyProp.ib", &u16_indices(&[0, 1, 2]));
        scratch.write(
            "MyPropDiffuse.dds",
            &bgra_dds(&[[255, 0, 0, 255]; 4]),
        );
        scratch
    }

    #[test]
    fn builds_one_textured_part_from_a_declared_mod() {
        let scratch = basic_mod();
        let preview = scratch.build().expect("preview");

        assert_eq!(preview.parts.len(), 1);
        let part = &preview.parts[0];
        assert_eq!(part.vertex_count, 3);
        assert_eq!(part.triangle_count, 1);
        assert!(part.texture.is_some(), "diffuse was not decoded");
        assert!(
            !preview.textures[part.texture.as_deref().expect("key")].has_alpha,
            "an opaque diffuse is not an alpha cutout"
        );
        assert!(!preview.toggles_applied);

        assert_eq!(
            positions(part),
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(indices(part), vec![0, 1, 2]);
        // The UV pair must come from the texcoord buffer, not zeros.
        assert_eq!(
            uvs(part),
            vec![[0.0, 0.0], [0.5, 0.25], [1.0, 1.0]]
        );
        // Normals are computed in Rust and normalised.
        let computed = normals(part);
        assert_eq!(computed.len(), 3);
        let normal = computed[0];
        let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        assert!((length - 1.0).abs() < 1e-5);
    }

    #[test]
    fn flags_alpha_cutouts_of_a_partial_alpha_texture() {
        let scratch = basic_mod();
        // One transparent texel makes the whole diffuse a cutout candidate, the
        // way hair/lace atlases are packed.
        scratch.write(
            "MyPropDiffuse.dds",
            &bgra_dds(&[[255, 0, 0, 255], [0, 255, 0, 0], [0, 0, 255, 255], [255, 255, 0, 255]]),
        );

        let preview = scratch.build().expect("preview");
        let part = &preview.parts[0];
        let key = part.texture.as_deref().expect("diffuse was not decoded");
        assert!(preview.textures[key].has_alpha);
    }

    #[test]
    fn decodes_a_shared_atlas_once_and_lets_parts_point_at_it() {
        // Two components painted from one file used to carry a copy of the image
        // each: the payload now holds every decoded texture once, keyed, and the
        // parts reference it.
        let scratch = Scratch::new("Shared");
        scratch.write_text(
            "Shared.ini",
            "[ResourceSharedPosition]\nfilename = SharedPosition.buf\nstride = 40\n\n\
             [ResourceSharedTexcoord]\nfilename = SharedTexcoord.buf\nstride = 20\n\n\
             [ResourceSharedPosB]\nfilename = SharedPosB.buf\nstride = 40\n\n\
             [ResourceSharedIBA]\nfilename = SharedA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceSharedIBB]\nfilename = SharedB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceSharedDiffuse]\nfilename = SharedDiffuse.dds\n\n\
             [TextureOverrideSharedA]\nvb0 = ResourceSharedPosition\nib = ResourceSharedIBA\n\
             ps-t0 = ResourceSharedDiffuse\ndrawindexed = 3, 0, 0\n\n\
             [TextureOverrideSharedB]\nvb0 = ResourceSharedPosB\nib = ResourceSharedIBB\n\
             ps-t0 = ResourceSharedDiffuse\ndrawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "SharedPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write(
            "SharedPosB.buf",
            &position_buf(&[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]]),
        );
        let mut texcoord = Vec::new();
        for uv in [[0.0f32, 0.0f32], [0.5, 0.25], [1.0, 1.0]] {
            for value in uv {
                texcoord.extend_from_slice(&value.to_le_bytes());
            }
            texcoord.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("SharedTexcoord.buf", &texcoord);
        scratch.write("SharedA.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("SharedB.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("SharedDiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 2);
        assert_eq!(preview.textures.len(), 1, "the atlas must be carried once");
        let key = preview.parts[0].texture.clone().expect("diffuse");
        assert_eq!(preview.parts[1].texture.as_deref(), Some(key.as_str()));
    }

    /// A BC6H DDS in mode 15 (16-bit endpoints), the mode the decoder rejects.
    fn bc6_mode_fifteen_dds() -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&4u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&4u32.to_le_bytes());
        bytes[84..88].copy_from_slice(b"DX10");
        bytes.extend(95u32.to_le_bytes()); // DXGI_FORMAT_BC6H_UF16
        bytes.extend(vec![0u8; 16]);
        let mut block = [0u8; 16];
        block[0] = 0b0000_1111;
        bytes.extend(block);
        bytes
    }

    #[test]
    fn reports_a_texture_that_cannot_be_decoded() {
        // The part must still build (drawn untextured) and the warning must say
        // why, instead of the preview failing or the texture being applied as if
        // it decoded.
        let scratch = basic_mod();
        scratch.write("MyPropDiffuse.dds", &bc6_mode_fifteen_dds());

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert!(preview.parts[0].texture.is_none(), "texture was applied");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.starts_with("texture could not be decoded")),
            "{:?}",
            preview.warnings
        );
    }

    #[test]
    fn applies_a_modding_studio_recolour_to_the_part_that_runs_it() {
        // Shape of a Modding Studio mod: the tool declares the pass's constants
        // and runs one command list per recoloured object. The preview must
        // paint the part with the transformed texel, not the file's raw colour.
        let scratch = Scratch::new("Recolor");
        scratch.write_text(
            "Recolor.ini",
            "[Constants]\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_mode = 0\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_hue = 0.5\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_saturation = 0\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_lightness = 0.2\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_strength = 1\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_contrast = 0.5\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_shadow_r = 0.03\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_shadow_g = 0.03\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_shadow_b = 0.03\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_highlight_r = 1\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_highlight_g = 1\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_highlight_b = 1\n\n\
             [CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa]\n\
             ResourceMSColorTarget = null\n\n\
             [ResourceRecolorPosition]\nfilename = RecolorPosition.buf\nstride = 40\n\n\
             [ResourceRecolorIB]\nfilename = Recolor.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceRecolorDiffuse]\nfilename = RecolorDiffuse.dds\n\n\
             [TextureOverrideRecolor]\nvb0 = ResourceRecolorPosition\nib = ResourceRecolorIB\n\
             Resource\\ZZMI\\Diffuse = ref ResourceRecolorDiffuse\n\
             run = CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
             drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "RecolorPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("Recolor.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("RecolorDiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        let recolor = preview.parts[0].recolor.clone().expect("recolour pass");
        assert_eq!(recolor.mode, 0.0);
        assert_eq!(recolor.saturation, 0.0);
        assert_eq!(recolor.lightness, 0.2);
        assert_eq!(recolor.strength, 1.0);
        assert_eq!(recolor.contrast, 0.5);
        assert_eq!(recolor.shadow, [0.03, 0.03, 0.03]);
        assert_eq!(recolor.highlight, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn leaves_the_texel_alone_when_the_recolour_gate_is_closed() {
        // The pass only runs in game while its gate holds: strength 0 - or the
        // untouched HSL triple the tool's reset writes - means the mod is not
        // recolouring anything, so the preview must show the raw texture.
        let scratch = Scratch::new("RecolorOff");
        scratch.write_text(
            "RecolorOff.ini",
            "[Constants]\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_mode = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_hue = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_saturation = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_lightness = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_strength = 1\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_contrast = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_shadow_r = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_shadow_g = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_shadow_b = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_highlight_r = 1\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_highlight_g = 1\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_highlight_b = 1\n\n\
             [CommandListMSColor_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb]\n\
             ResourceMSColorTarget = null\n\n\
             [ResourceRecolorOffPosition]\nfilename = RecolorOffPosition.buf\nstride = 40\n\n\
             [ResourceRecolorOffIB]\nfilename = RecolorOff.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceRecolorOffDiffuse]\nfilename = RecolorOffDiffuse.dds\n\n\
             [TextureOverrideRecolorOff]\nvb0 = ResourceRecolorOffPosition\n\
             ib = ResourceRecolorOffIB\n\
             Resource\\ZZMI\\Diffuse = ref ResourceRecolorOffDiffuse\n\
             run = CommandListMSColor_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n\
             drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "RecolorOffPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("RecolorOff.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("RecolorOffDiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        assert!(preview.parts[0].recolor.is_none());
    }

    #[test]
    fn clamps_a_draw_that_asks_for_more_indices_than_the_buffer_holds() {
        // S11 shape: `drawindexed = 70221` against a 69273-index dump. The game
        // still draws the buffer, so the preview must render the part that
        // exists instead of dropping the whole mesh.
        let scratch = Scratch::new("Clamped");
        scratch.write_text(
            "Clamped.ini",
            "[ResourceClampedPosition]\nfilename = ClampedPosition.buf\nstride = 40\n\n\
             [ResourceClampedIB]\nfilename = Clamped.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideClamped]\nib = ResourceClampedIB\ndrawindexed = 9, 0, 0\n",
        );
        scratch.write(
            "ClampedPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        // Three indices where the INI asks for nine.
        scratch.write("Clamped.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1);
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("rendered the 3 that fit")),
            "{:?}",
            preview.warnings
        );
    }

    #[test]
    fn saves_toggle_values_where_the_game_reads_them() {
        let mods = std::env::temp_dir().join(format!("zzmm-save-{}", std::process::id()));
        let root = mods.join("SaveMod");
        let _ = std::fs::remove_dir_all(&mods);
        fs::create_dir_all(&root).expect("mod dir");
        fs::write(
            root.join("SaveMod.ini"),
            "[Constants]\n\
             global persist $jacket = 1\n\
             \n\
             [TextureOverrideBody]\n\
             if $jacket == 1\n\
             \tvb0 = ResourceJacketOn\n\
             endif\n",
        )
        .expect("ini");
        // The loader's user state, with another mod's value that must survive.
        fs::write(
            mods.join("d3dx_user.ini"),
            "; header\n[Constants]\n$\\mods\\other\\x.ini\\jacket = 1\n",
        )
        .expect("user ini");

        let saved = write_preview_toggles(
            &mods,
            &mods.join("config"),
            "SaveMod",
            &[
                PreviewToggleValue {
                    name: "Jacket".to_string(),
                    value: "0".to_string(),
                },
                PreviewToggleValue {
                    name: "NotMine".to_string(),
                    value: "1".to_string(),
                },
            ],
        )
        .expect("saved");

        assert_eq!(saved.written.len(), 1, "{saved:?}");
        assert_eq!(saved.missing, vec!["NotMine".to_string()]);
        assert!(saved.backup.is_some(), "a save keeps a backup");

        let content = fs::read_to_string(mods.join("d3dx_user.ini")).expect("read");
        assert!(
            content.contains("$\\mods\\savemod\\savemod.ini\\jacket = 0"),
            "{content}"
        );
        assert!(
            content.contains("$\\mods\\other\\x.ini\\jacket = 1"),
            "another mod's line survives"
        );
        assert!(content.starts_with("; header"), "comments survive");

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_saved_toggle_is_read_back_as_the_selected_variant() {
        // The claim the feature makes: save in the preview, reload, and the
        // preview (and therefore the game) starts on the saved variant.
        let scratch = Scratch::new("HatMod");
        scratch.write_text(
            "HatMod.ini",
            "[Constants]\n\
             global persist $show_hat = 0\n\
             \n\
             [ResourceHatOffPosition]\nfilename = HatOffPosition.buf\nstride = 40\n\n\
             [ResourceHatOnPosition]\nfilename = HatOnPosition.buf\nstride = 40\n\n\
             [ResourceHatIB]\nfilename = Hat.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideHat]\n\
             if $show_hat == 0\n\
             \tvb0 = ResourceHatOffPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             else\n\
             \tvb0 = ResourceHatOnPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             endif\n",
        );
        scratch.write(
            "HatOffPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write(
            "HatOnPosition.buf",
            &position_buf(&[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]]),
        );
        scratch.write("Hat.ib", &u16_indices(&[0, 1, 2]));
        // The loader's user state, in the CRLF style 3DMigoto writes.
        scratch.write("d3dx_user.ini", b"; header\r\n[Constants]\r\n");

        let before = scratch.build().expect("baseline preview");
        assert_eq!(before.parts[0].name, "HatOff");

        let saved = write_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            &scratch.folder,
            &[PreviewToggleValue {
                name: "Show_Hat".to_string(),
                value: "1".to_string(),
            }],
        )
        .expect("saved");
        assert_eq!(saved.written.len(), 1, "{saved:?}");
        assert!(saved.missing.is_empty() && saved.ambiguous.is_empty());

        // Reload: no overrides, only what the save wrote.
        let after = scratch.build().expect("preview after save");
        assert_eq!(after.parts[0].name, "HatOn", "{:?}", after.parts);
        assert!(after.toggles_applied, "the saved state drove the build");

        // The file kept its CRLF style and the untouched lines.
        let written = fs::read(scratch.dir.join("d3dx_user.ini")).expect("read user ini");
        let text = String::from_utf8(written).expect("utf8");
        assert!(text.contains("\r\n"), "CRLF preserved");
        assert_eq!(
            text.matches("\n").count(),
            text.matches("\r\n").count(),
            "no bare LF introduced"
        );
        assert!(text.starts_with("; header"));
    }

    #[test]
    fn a_toggle_declared_by_two_inis_is_reported_as_ambiguous() {
        let mods = std::env::temp_dir().join(format!("zzmm-ambig-{}", std::process::id()));
        let root = mods.join("AmbigMod");
        let _ = std::fs::remove_dir_all(&mods);
        fs::create_dir_all(&root).expect("mod dir");
        for name in ["a.ini", "b.ini"] {
            fs::write(
                root.join(name),
                "[Constants]\n global persist $jacket = 1\n",
            )
            .expect("ini");
        }
        fs::write(mods.join("d3dx_user.ini"), "[Constants]\n").expect("user ini");

        let result = write_preview_toggles(
            &mods,
            &mods.join("config"),
            "AmbigMod",
            &[PreviewToggleValue {
                name: "jacket".to_string(),
                value: "0".to_string(),
            }],
        );
        assert!(result.is_err(), "ambiguous namespace must not be guessed");

        let _ = std::fs::remove_dir_all(&mods);
    }

    /// INI with both variants of `$show_hat` behind a real `[Key*]` control, so
    /// a stored value is offered and applied.
    fn hat_mod(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        scratch.write_text(
            &format!("{name}.ini"),
            "[Constants]\n\
             global persist $show_hat = 0\n\
             \n\
             [ResourceHatOffPosition]\nfilename = HatOffPosition.buf\nstride = 40\n\n\
             [ResourceHatOnPosition]\nfilename = HatOnPosition.buf\nstride = 40\n\n\
             [ResourceHatIB]\nfilename = Hat.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [KeyToggleHat]\nkey = VK_F1\ntype = cycle\n$show_hat = 1\n\n\
             [TextureOverrideHat]\n\
             if $show_hat == 0\n\
             \tvb0 = ResourceHatOffPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             else\n\
             \tvb0 = ResourceHatOnPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             endif\n",
        );
        scratch.write(
            "HatOffPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write(
            "HatOnPosition.buf",
            &position_buf(&[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]]),
        );
        scratch.write("Hat.ib", &u16_indices(&[0, 1, 2]));
        fs::write(scratch.root.join("d3dx_user.ini"), "[Constants]\n").expect("user ini");
        scratch
    }

    #[test]
    fn a_stored_toggle_survives_the_game_rewriting_its_file() {
        let scratch = hat_mod("PersistMod");

        let saved = write_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            &scratch.folder,
            &[PreviewToggleValue {
                name: "show_hat".to_string(),
                value: "1".to_string(),
            }],
        )
        .expect("saved");
        assert_eq!(saved.written.len(), 1, "{saved:?}");

        // Reloading from disk (a restart, a switch back) must return the value.
        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(
            state.values,
            vec![PreviewToggleValue {
                name: "show_hat".to_string(),
                value: "1".to_string(),
            }]
        );
        assert!(state.migrated.is_empty(), "{state:?}");
        assert!(state.dropped.is_empty(), "{state:?}");

        // 3DMigoto rewrites `d3dx_user.ini` while the game runs. The app's own
        // copy keeps the value, so the preview still shows the chosen variant.
        fs::write(scratch.root.join("d3dx_user.ini"), "[Constants]\n").expect("rewrite");
        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(state.values.len(), 1, "{state:?}");
        assert_eq!(state.values[0].value, "1");

        // And the value the app hands back is the one the preview renders with.
        let preview = build_preview(
            &scratch.root,
            &scratch.folder,
            Some(state.values.clone()),
            true,
        )
        .expect("preview");
        assert_eq!(preview.parts[0].name, "HatOn", "{:?}", preview.parts);
    }

    #[test]
    fn a_stored_value_the_mod_no_longer_declares_is_not_read_back() {
        let scratch = hat_mod("StaleMod");

        // One value for a variable the mod dropped, one for a variable that
        // moved to a different INI: neither may resurface.
        let store_path = toggles::path_in(&scratch.config_dir());
        let mut store = toggles::load(&store_path);
        store.set("StaleMod", "StaleMod.ini", "jacket", "1");
        store.set("StaleMod", "old.ini", "show_hat", "1");
        toggles::save(&store_path, &store).expect("save");

        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert!(state.values.is_empty(), "{state:?}");
        assert_eq!(
            state.dropped,
            vec!["jacket".to_string(), "show_hat".to_string()]
        );

        // Pruned, not just filtered, so it cannot resurface on a later read.
        let reloaded = toggles::load(&store_path);
        assert!(
            reloaded.entries("StaleMod").is_empty(),
            "{:?}",
            reloaded.entries("StaleMod")
        );

        // A newly declared toggle starts from the mod's own default, not the
        // stale value: the preview draws the INI default variant.
        let preview = build_preview(&scratch.root, &scratch.folder, None, true).expect("preview");
        assert_eq!(preview.parts[0].name, "HatOff", "{:?}", preview.parts);
    }

    #[test]
    fn values_written_before_the_store_existed_are_adopted() {
        let scratch = hat_mod("LegacyMod");
        // A value the app wrote into the game's file before this store existed.
        fs::write(
            scratch.root.join("d3dx_user.ini"),
            "[Constants]\n$\\mods\\legacymod\\legacymod.ini\\show_hat = 1\n",
        )
        .expect("user ini");

        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(state.values.len(), 1, "{state:?}");
        assert_eq!(state.values[0].value, "1");
        assert_eq!(state.migrated, vec!["show_hat".to_string()]);

        // Adopted into the store, so it survives the game rewriting its file.
        let store = toggles::load(&toggles::path_in(&scratch.config_dir()));
        assert_eq!(store.value("LegacyMod", "show_hat").as_deref(), Some("1"));

        fs::write(scratch.root.join("d3dx_user.ini"), "[Constants]\n").expect("rewrite");
        let again =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(again.values.len(), 1, "{again:?}");
        assert!(again.migrated.is_empty(), "{again:?}");
    }

    #[test]
    fn a_disabled_folder_keeps_the_same_stored_key() {
        let scratch = hat_mod("DisableMod");
        write_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            &scratch.folder,
            &[PreviewToggleValue {
                name: "show_hat".to_string(),
                value: "1".to_string(),
            }],
        )
        .expect("saved");

        // Disabling renames the folder; the store keeps one key for it.
        let disabled = scratch.root.join("DISABLED_DisableMod");
        fs::rename(&scratch.dir, &disabled).expect("disable");
        let state = read_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            "DISABLED_DisableMod",
        )
        .expect("state");
        assert_eq!(state.values.len(), 1, "{state:?}");
        assert_eq!(state.values[0].value, "1");

        // The game's namespace is the mod folder itself, so re-enabling reads
        // the same line instead of a second, disabled-only one.
        let user = fs::read_to_string(scratch.root.join("d3dx_user.ini")).expect("read");
        assert!(
            user.contains("$\\mods\\disablemod\\disablemod.ini\\show_hat = 1"),
            "{user}"
        );
        assert!(!user.contains("disabled_disablemod"), "{user}");
    }

    /// `Eldreda Sunbringer Night Vine`'s shape: the mod names its buffers `b004`
    /// (position) and `b005` (texcoord), so nothing in the file names pairs
    /// them. The `vb1` the draw binds is the evidence, and the preview used to
    /// paint the whole model with a single texel of its atlas.
    #[test]
    fn uv_data_comes_from_the_vertex_buffer_the_draw_bound() {
        let scratch = Scratch::new("UvFromDraw");
        scratch.write_text(
            "mesh.ini",
            "[TextureOverrideMesh]\n\n\
             hash = abc\n\
             vb0 = ref ResourcePos\n\
             vb1 = ref ResourceUv\n\
             ib = ref ResourceMeshIB\n\
             drawindexed = 6, 0, 0\n\
             \n\
             [ResourceMeshIB]\n\
             filename = b003.ib\n\
             format = DXGI_FORMAT_R16_UINT\n\
             \n\
             [ResourcePos]\n\
             filename = b004.buf\n\
             stride = 40\n\
             \n\
             [ResourceUv]\n\
             filename = b005.buf\n\
             stride = 20\n",
        );

        // Six 40-byte vertices, then a 20-byte texcoord next to them.
        scratch.write("b004.buf", &vec![0u8; 6 * 40]);

        // A 20-byte stride of which the first 8 bytes are the UV pair: the
        // values sweep the atlas, which is what the decoder insists on.
        let mut uvs = Vec::new();
        for (u, v) in [
            (0.0f32, 0.0f32),
            (0.5, 0.0),
            (1.0, 0.0),
            (0.0, 0.5),
            (0.5, 0.5),
            (1.0, 0.5),
        ] {
            uvs.extend_from_slice(&u.to_le_bytes());
            uvs.extend_from_slice(&v.to_le_bytes());
            uvs.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("b005.buf", &uvs);
        scratch.write(
            "b003.ib",
            &[0u16, 1, 2, 3, 4, 5]
                .iter()
                .flat_map(|index| index.to_le_bytes())
                .collect::<Vec<u8>>(),
        );

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert!(
            !preview.parts[0].uvs.is_empty(),
            "the draw's vb1 is the texcoord: {:?}",
            preview.warnings
        );
    }

    /// Diagnostic: print the harvest's colour/hash grouping for one mod folder.
    /// `Eous_SWEEP_DIR=<Mods folder> Eous_SWEEP_ONLY=<folder> Eous_DIAG=1 cargo test --lib diag_hash_textures -- --ignored --nocapture`
    #[test]
    #[ignore = "manual: needs Eous_SWEEP_DIR and Eous_SWEEP_ONLY"]
    fn diag_hash_textures() {
        let Some(root) = std::env::var_os("Eous_SWEEP_DIR").map(PathBuf::from) else {
            return;
        };
        let folder = std::env::var("Eous_SWEEP_ONLY").unwrap_or_default();
        let dir = root.join(&folder);
        let mut parsed: Vec<ParsedIni> = Vec::new();
        for (relative, path, _size) in collect_ini_files(&dir) {
            let Ok((content, _encoding)) = text::read(&path) else {
                continue;
            };
            parsed.push((relative, path, parser::split_lines(&content)));
        }
        println!("files: {}", parsed.len());
        let mut state = ToggleState::default();
        for (_, _, lines) in &parsed {
            variants::collect_defaults(lines, &mut state);
        }
        if let Ok(raw) = std::env::var("Eous_DIAG_TOGGLE") {
            if let Some((name, value)) = raw.split_once('=') {
                state.set(name.trim(), value.trim());
                println!("TOGGLE {name}={value}");
            }
        }
        let harvest = harvest_all(&parsed, &state);


        let mut sections: Vec<&String> = harvest.section_hashes.keys().collect();
        sections.sort();
        for section in sections {
            let hash = harvest.section_hashes.get(section).cloned().unwrap_or_default();
            println!(
                "SECTION {section} hash={hash} diffuse={:?} indices={:?}",
                harvest.section_diffuse.get(section),
                harvest.section_indices.get(section)
            );
        }
        let mut indices: Vec<&String> = harvest.index_texture.keys().collect();
        indices.sort();
        for index in indices {
            println!("INDEX {index} -> {:?}", harvest.index_texture.get(index));
        }
        let mut draws: Vec<&String> = harvest.draws.keys().collect();
        draws.sort();
        for index in draws {
            let ranges = harvest.draws.get(index).cloned().unwrap_or_default();
            println!(
                "DRAWS {index} owner={:?} ranges={} textures={:?}",
                harvest.position_for_index(index),
                ranges.len(),
                ranges
                    .iter()
                    .map(|range| range.texture.clone())
                    .collect::<Vec<_>>()
            );
        }
        let maps: Vec<String> = harvest.textures.keys().cloned().collect();
        println!("TEXTURES by section: {} entries", maps.len());
        for (key, value) in &harvest.textures {
            if key.contains("身体") || key.contains("腿") {
                println!("TEXTURE {key} -> {value}");
            }
        }
    }

    /// Maintenance sweep over an installed library:
    /// `Eous_SWEEP_DIR=<Mods folder> cargo test --lib sweep_installed_mods -- --ignored --nocapture`
    #[test]
    #[ignore = "manual: needs Eous_SWEEP_DIR pointing at a Mods folder"]
    fn sweep_installed_mods() {
        let Some(root) = std::env::var_os("Eous_SWEEP_DIR").map(PathBuf::from) else {
            return;
        };

        let mut folders: Vec<String> = fs::read_dir(&root)
            .expect("read the sweep folder")
            .flatten()
            .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| !name.starts_with('.'))
            .collect();
        folders.sort();
        if let Some(only) = std::env::var_os("Eous_SWEEP_ONLY") {
            let only = only.to_string_lossy().to_string();
            folders.retain(|folder| folder == &only);
        }

        // `Eous_SWEEP_TOGGLE=variant=1` renders each folder under one toggle
        // value, which is how a mod's variants are compared without the UI.
        let override_value = std::env::var("Eous_SWEEP_TOGGLE").ok().and_then(|raw| {
            let (name, value) = raw.split_once('=')?;
            Some(PreviewToggleValue {
                name: name.trim().to_string(),
                value: value.trim().to_string(),
            })
        });

        for folder in folders {
            let started = std::time::Instant::now();
            let overrides = override_value.clone().map(|value| vec![value]);
            match build_preview(&root, &folder, overrides, true) {
                Ok(preview) => eprintln!(
                    "OK   {folder} | parts={} | tex={} | warn={} | toggles={} | {}ms | mesh={}B | parts={:?} | toggles={:?}",
                    preview.parts.len(),
                    preview
                        .parts
                        .iter()
                        .filter(|part| part.texture.is_some())
                        .count(),
                    preview.warnings.len(),
                    preview.toggles.len(),
                    started.elapsed().as_millis(),
                    // What the geometry costs on the wire: base64 of the
                    // encoded streams, which is what the IPC bridge carries.
                    preview
                        .parts
                        .iter()
                        .map(|part| part.positions.len()
                            + part.normals.len()
                            + part.uvs.len()
                            + part.indices.len())
                        .sum::<usize>(),
                    preview
                        .parts
                        .iter()
                        .map(|part| format!(
                            "{} v{} t{} far={:.0}%",
                            part.name,
                            part.vertex_count,
                            part.triangle_count,
                            far_edge_percent(part)
                        ))
                        .take(8)
                        .collect::<Vec<_>>(),
                    preview
                        .toggles
                        .iter()
                        .map(|toggle| toggle.name.clone())
                        .take(8)
                        .collect::<Vec<_>>(),
                ),
                Err(error) => eprintln!(
                    "FAIL {folder} | {} | {}ms",
                    error,
                    started.elapsed().as_millis()
                ),
            }
        }
    }

    /// Decode a part and report the share of triangles that span the whole
    /// mesh — the library sweep's pairing check.
    fn far_edge_percent(part: &crate::mesh_loader::model::MeshPart) -> f32 {
        use crate::mesh_loader::optimize::IndexFormat;
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        use meshopt::{decode_index_buffer, decode_index_sequence, decode_vertex_buffer};

        let (Ok(position_bytes), Ok(index_bytes)) =
            (STANDARD.decode(&part.positions), STANDARD.decode(&part.indices))
        else {
            return 0.0;
        };

        let Ok(positions) = decode_vertex_buffer::<[f32; 3]>(&position_bytes, part.vertex_count as usize)
        else {
            return 0.0;
        };
        let indices: Vec<u32> = match part.index_format {
            IndexFormat::U16 => decode_index_buffer::<u16>(&index_bytes, part.triangle_count as usize * 3)
                .map(|indices| indices.into_iter().map(u32::from).collect())
                .unwrap_or_default(),
            IndexFormat::U32 => {
                decode_index_sequence::<u32>(&index_bytes, part.triangle_count as usize * 3)
                    .unwrap_or_default()
            }
        };

        decode::far_edge_share(&positions, &indices) * 100.0
    }

    #[test]
    fn a_commented_draw_in_a_skipped_group_contributes_no_part() {
        // S11Mod's real shape, reproduced: one 18,932-vertex position buffer cut
        // into three disjoint index buffers (0..15603 / 15604..18897 /
        // 18898..18931 = 15,604 + 3,294 + 34 vertices), the first replaced with
        // a live `drawindexed = 70221` (of the 69,273-index dump) and the other
        // two commented out. All four overrides share `hash = abc`, and the
        // `...IB` section sets `handling = skip`, so the game submits BodyA
        // only - BodyB is the bag (hip-height island) the owner does not see
        // and BodyC is the visor. The preview used to draw B and C as whole
        // buffers, painting the bag back in. BodyC uses a `#` comment on
        // purpose: both comment prefixes must disable the draw.
        let scratch = Scratch::new("S11Shape");
        scratch.write_text(
            "S11Shape.ini",
            "[ResourceBodyPosition]\nfilename = BodyPosition.buf\nstride = 40\n\n\
             [ResourceBodyAIB]\nfilename = BodyA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyBIB]\nfilename = BodyB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyCIB]\nfilename = BodyC.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideBody]\nhash = abc\nhandling = skip\n\n\
             [TextureOverrideBodyA]\nhash = abc\nmatch_first_index = 0\nib = ResourceBodyAIB\ndrawindexed = 70221, 0, 0\n\n\
             [TextureOverrideBodyB]\nhash = abc\nmatch_first_index = 46062\nib = ResourceBodyBIB\n; drawindexed = 9123, 0, 0\n\n\
             [TextureOverrideBodyC]\nhash = abc\nmatch_first_index = 55185\nib = ResourceBodyCIB\n# drawindexed = 90, 0, 0\n",
        );

        // 18,932 vertices behind the one buffer, as in the dump.
        let mut positions = Vec::with_capacity(18_932 * 40);
        for index in 0..18_932usize {
            let x = (index % 256) as f32 * 0.01;
            let y = (index / 256) as f32 * 0.01;
            for value in [x, y, 0.5f32] {
                positions.extend_from_slice(&value.to_le_bytes());
            }
            positions.extend_from_slice(&[0u8; 28]);
        }
        scratch.write("BodyPosition.buf", &positions);

        // Indices that stay inside each submesh's own vertex range.
        let ring = |from: usize, count: usize, indices: usize| -> Vec<u8> {
            (0..indices)
                .flat_map(|slot| {
                    let vertex = from + (slot % count);
                    (vertex as u16).to_le_bytes()
                })
                .collect()
        };
        scratch.write("BodyA.ib", &ring(0, 15_604, 69_273));
        scratch.write("BodyB.ib", &ring(15_604, 3_294, 9_123));
        scratch.write("BodyC.ib", &ring(18_898, 34, 90));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "BodyA", "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 23_091, "{:?}", preview.parts);
        // The live draw still clamps to the dump's real index count.
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("rendered the 69273 that fit")),
            "{:?}",
            preview.warnings
        );
    }

    #[test]
    fn a_rebind_only_index_buffer_still_draws_the_whole_buffer() {
        // The other side of the rule: a section that only rebinds `ib` and
        // never writes a `drawindexed` line leaves the game's own draw in
        // place, so the whole buffer is the draw. This must keep rendering -
        // only a *skipped* hash group with nothing submitted means "the mod
        // removed this geometry".
        let scratch = Scratch::new("Rebind");
        scratch.write_text(
            "Rebind.ini",
            "[ResourcePropPosition]\nfilename = PropPosition.buf\nstride = 40\n\n\
             [ResourcePropIB]\nfilename = Prop.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverridePropIB]\nib = ResourcePropIB\n",
        );
        scratch.write(
            "PropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("Prop.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1, "{:?}", preview.parts);
    }

    #[test]
    fn a_commented_draw_in_a_hash_that_is_not_skipped_keeps_the_whole_buffer() {
        // M1 regression guard: a commented replacement draw only removes
        // geometry when the mod also skips the original draw for that hash.
        // Without `handling = skip` the game still submits the draw, so the
        // whole buffer must keep rendering.
        let scratch = Scratch::new("NotSkipped");
        scratch.write_text(
            "NotSkipped.ini",
            "[ResourcePropPosition]\nfilename = PropPosition.buf\nstride = 40\n\n\
             [ResourcePropAIB]\nfilename = PropA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourcePropBIB]\nfilename = PropB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverridePropA]\nhash = abc\nib = ResourcePropAIB\ndrawindexed = 3, 0, 0\n\n\
             [TextureOverridePropB]\nhash = abc\nib = ResourcePropBIB\n; drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "PropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("PropA.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("PropB.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 2, "{:?}", preview.parts);
        let total: u32 = preview.parts.iter().map(|part| part.triangle_count).sum();
        assert_eq!(total, 2, "{:?}", preview.parts);
    }

    #[test]
    fn a_skipped_hash_without_a_commented_draw_keeps_the_whole_buffer() {
        // Fail-open when the mod skips the hash but never comments out a draw:
        // the omission only fires on the explicit "this draw is off" evidence.
        let scratch = Scratch::new("SkippedNoComment");
        scratch.write_text(
            "SkippedNoComment.ini",
            "[ResourcePropPosition]\nfilename = PropPosition.buf\nstride = 40\n\n\
             [ResourcePropAIB]\nfilename = PropA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverridePropIB]\nhash = abc\nhandling = skip\n\n\
             [TextureOverridePropA]\nhash = abc\nib = ResourcePropAIB\n",
        );
        scratch.write(
            "PropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("PropA.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1, "{:?}", preview.parts);
    }

    #[test]
    fn a_commented_draw_in_a_group_with_drawindexed_auto_keeps_the_whole_buffer() {
        // Nekomata/Astra/Nicole shape: `handling = skip` + `drawindexed = auto`
        // in the `...IB` section replaces the original draw with the whole
        // bound buffer, and a sibling section binds the mod's IB (and may carry
        // a commented draw of its own). The group does submit geometry, so the
        // part must survive the skip rule.
        let scratch = Scratch::new("AutoDraw");
        scratch.write_text(
            "AutoDraw.ini",
            "[ResourceHairPosition]\nfilename = HairPosition.buf\nstride = 40\n\n\
             [ResourceHairAIB]\nfilename = HairA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideHairIB]\nhash = abc\nhandling = skip\ndrawindexed = auto\n\n\
             [TextureOverrideHairA]\nhash = abc\nmatch_first_index = 0\nib = ResourceHairAIB\n; drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "HairPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("HairA.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1, "{:?}", preview.parts);
    }

    #[test]
    fn a_slice_with_no_binding_does_not_inherit_a_siblings_atlas() {
        // S11 shape: the body IB binds the mod's atlas, the bag IB (a separate
        // slice, its own match_first_index) binds none. `component_core`
        // collapses A/B as variants of one component, so the bag used to be
        // painted with the body sheet - it looked like skin and suit fabric.
        let scratch = Scratch::new("Slices");
        scratch.write_text(
            "Slices.ini",
            "[ResourceBodyPosition]\nfilename = BodyPosition.buf\nstride = 40\n\n\
             [ResourceBodyAIB]\nfilename = BodyA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyBIB]\nfilename = BodyB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyTexcoord]\nfilename = BodyTexcoord.buf\nstride = 20\n\n\
             [ResourceBodyADiffuse]\nfilename = BodyADiffuse.dds\n\n\
             [TextureOverrideBodyA]\nmatch_first_index = 0\nib = ResourceBodyAIB\n\
             vb1 = ResourceBodyTexcoord\n\
             Resource\\ZZMI\\Diffuse = ref ResourceBodyADiffuse\ndrawindexed = 3, 0, 0\n\n\
             [TextureOverrideBodyB]\nmatch_first_index = 3\nib = ResourceBodyBIB\n\
             vb1 = ResourceBodyTexcoord\n; drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "BodyPosition.buf",
            &position_buf(&[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ]),
        );
        let mut texcoord = Vec::new();
        for uv in [[0.0f32, 0.0f32], [0.5, 0.25], [1.0, 1.0], [0.25, 0.75]] {
            for value in uv {
                texcoord.extend_from_slice(&value.to_le_bytes());
            }
            texcoord.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("BodyTexcoord.buf", &texcoord);
        scratch.write("BodyA.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("BodyB.ib", &u16_indices(&[1, 2, 3]));
        scratch.write("BodyADiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 2, "{:?}", preview.parts);

        let body = preview
            .parts
            .iter()
            .find(|part| part.name.starts_with("BodyA"))
            .expect("body part");
        assert!(body.texture.is_some(), "the bound slice keeps its atlas");

        let bag = preview
            .parts
            .iter()
            .find(|part| part.name.starts_with("BodyB"))
            .expect("unbound slice");
        assert!(
            bag.texture.is_none(),
            "the unbound slice must not borrow the body sheet"
        );
        assert!(preview
            .warnings
            .iter()
            .any(|warning| warning.contains("no diffuse texture is shipped")));
    }

    #[test]
    fn ignores_manager_backups_that_would_duplicate_geometry() {
        let scratch = basic_mod();
        // Same INI under a backup name: stacking it would render the triangle
        // twice with stale resource paths.
        scratch.write_text("DISABLED_MyProp.ini", BASIC_INI);
        scratch.write_text("MyProp.ini.bak", BASIC_INI);

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].triangle_count, 1);
    }
}

#[cfg(test)]
mod texture_tests {
    use super::*;

    fn parsed_ini(text: &str) -> ParsedIni {
        (
            "body.ini".to_string(),
            PathBuf::from("body.ini"),
            parser::split_lines(text),
        )
    }

    /// State seeded from `[Constants]` exactly as `build_preview` does.
    fn base_state(parsed: &[ParsedIni]) -> ToggleState {
        let mut state = ToggleState::default();
        for (_, _, lines) in parsed {
            variants::collect_defaults(lines, &mut state);
        }
        state
    }

    #[test]
    fn exposes_only_toggles_that_change_the_model() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $hide_hat = 0\r\n\
             global persist $unused = 0\r\n\
             [KeyHideHat]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $hide_hat = 0, 1\r\n\
             [TextureOverrideHat]\r\n\
             if $hide_hat == 0\r\n\
             \tvb0 = ResourceHatPosition\r\n\
             \tib = ResourceHatIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceHatHidden\r\n\
             \tib = ResourceHatHiddenIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             endif\r\n\
             if $unused == 1\r\n\
             \t; the branch has no binding, so the toggle changes nothing\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        let toggle = &toggles[0];
        assert_eq!(toggle.name, "hide_hat");
        assert_eq!(toggle.label, "Hide hat");
        assert_eq!(toggle.value, "0");
        assert_eq!(toggle.options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn exposes_a_model_changing_key_bound_toggle() {
        // A `[Key*]` cycle that only moves a draw range still changes the
        // submitted triangles: the model-output predicate must keep exposing it.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $shoes = 0\r\n\
             [KeyShoes]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $shoes = 0, 1\r\n\
             [TextureOverrideShoes]\r\n\
             if $shoes == 1\r\n\
             \tib = ResourceShoesIB\r\n\
             \tdrawindexed = 6, 6, 0\r\n\
             else\r\n\
             \tib = ResourceNoShoesIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        assert_eq!(toggles[0].name, "shoes");
        assert_eq!(toggles[0].value, "0");
        assert_eq!(toggles[0].options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn excludes_model_changing_internal_condition_flags() {
        // BelleStars_Toggles shape: `$bear` and `$starshairdraw` are
        // [Constants]/condition flags that switch geometry, but no [Key*]
        // section binds them, so the viewer must not offer them as in-game
        // controls. `$noop` is key-bound yet changes nothing, proving the
        // model-output predicate still filters candidates after the new gate.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $bear = 0\r\n\
             global persist $starshairdraw = 1\r\n\
             global persist $noop = 0\r\n\
             [KeyNoop]\r\n\
             key = VK_2\r\n\
             type = cycle\r\n\
             $noop = 0, 1\r\n\
             [TextureOverrideBear]\r\n\
             if $bear == 1\r\n\
             \tvb0 = ResourceBearPosition\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosition\r\n\
             endif\r\n\
             [TextureOverrideHair]\r\n\
             if $starshairdraw == 1\r\n\
             \tvb0 = ResourceStarHairPosition\r\n\
             endif\r\n\
             if $noop == 1\r\n\
             \t; no binding: the key-bound variable changes nothing\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert!(toggles.is_empty(), "{toggles:?}");
    }

    #[test]
    fn a_menu_toggled_item_flag_is_a_control_without_a_key_section() {
        // Sunna/Yuzuha shape: the slot menu flips the item flags itself
        // (`$jacket = 1 - $jacket`), so no `[Key*]` section ever binds them,
        // yet they are exactly what the user toggles in game.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $jacket = 1\r\n\
             [CommandListClickedSlot]\r\n\
             $jacket = 1 - $jacket\r\n\
             [Present]\r\n\
             run = CommandListClickedSlot\r\n\
             [TextureOverrideJacket]\r\n\
             if $jacket == 1\r\n\
             \tvb0 = ResourceJacketOn\r\n\
             else\r\n\
             \tvb0 = ResourceJacketOff\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        let toggle = &toggles[0];
        assert_eq!(toggle.name, "jacket");
        assert_eq!(toggle.label, "Jacket");
        assert_eq!(toggle.value, "1");
        assert_eq!(toggle.options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn a_flag_the_mod_derives_itself_is_not_a_control() {
        // BelleStars shape: the mod writes `$bear` from game state every frame
        // and never from itself, so the user cannot toggle it in game.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global $bear = 0\r\n\
             [Present]\r\n\
             post $bear = 0\r\n\
             [CommandListSetBear]\r\n\
             $bear = 1\r\n\
             [TextureOverrideBear]\r\n\
             if $bear == 1\r\n\
             \tvb0 = ResourceBearPosition\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosition\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert!(toggles.is_empty(), "{toggles:?}");
    }

    #[test]
    fn a_menu_only_toggle_is_not_a_control() {
        // The slot menu rebinds `ps-t100` on its own art, without a draw, and
        // the item flags it flips still have to earn their place: a flag that
        // only switches menu art must not appear next to a body part toggle.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $oiled = 0\r\n\
             global persist $jacket = 1\r\n\
             [CommandListClickedSlot]\r\n\
             $oiled = 1 - $oiled\r\n\
             $jacket = 1 - $jacket\r\n\
             [CommandListSlotItemImage]\r\n\
             if $oiled == 0\r\n\
             \tps-t100 = ResourceMenuItem.1\r\n\
             else\r\n\
             \tps-t100 = ResourceMenuItem.1Hover\r\n\
             endif\r\n\
             [TextureOverrideJacket]\r\n\
             if $jacket == 1\r\n\
             \tvb0 = ResourceJacketOn\r\n\
             \tib = ResourceJacketOnIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceJacketOff\r\n\
             \tib = ResourceJacketOffIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        let names: Vec<&str> = toggles.iter().map(|toggle| toggle.name.as_str()).collect();
        assert_eq!(names, vec!["jacket"], "{toggles:?}");
    }

    #[test]
    fn an_override_flips_the_variant_the_preview_draws() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $hide_hat = 0\r\n\
             [TextureOverrideHat]\r\n\
             if $hide_hat == 0\r\n\
             \tvb0 = ResourceHatOn\r\n\
             else\r\n\
             \tvb0 = ResourceHatOff\r\n\
             endif\r\n",
        )];
        let mut state = base_state(&parsed);
        let gate: BTreeSet<String> = ["hide_hat".to_string()].into_iter().collect();

        apply_overrides(
            &mut state,
            &[PreviewToggleValue {
                name: "Hide_Hat".to_string(),
                value: "1".to_string(),
            }],
            &gate,
        );
        assert_eq!(state.value("hide_hat"), Some("1"));

        // A name the mod does not gate on is ignored instead of mutating state.
        apply_overrides(
            &mut state,
            &[PreviewToggleValue {
                name: "draw_type".to_string(),
                value: "0".to_string(),
            }],
            &gate,
        );
        assert_eq!(state.value("draw_type"), None);

        // A non-numeric value cannot be one of the viewer's numeric options.
        apply_overrides(
            &mut state,
            &[PreviewToggleValue {
                name: "hide_hat".to_string(),
                value: "on".to_string(),
            }],
            &gate,
        );
        assert_eq!(state.value("hide_hat"), Some("1"));

        let harvest = harvest_all(&parsed, &state);
        assert!(harvest.active.contains("resourcehatoff"));
        assert!(harvest.hides("ResourceHatOn"));
    }

    #[test]
    fn cycle_toggle_keeps_its_constants_default_and_sorts_numerically() {
        // The exact reproduction from the paired-branch review: a cycle writes
        // only its on-values, while the [Constants] default is the off state.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $swapkey = 0\r\n\
             [KeyCycle]\r\n\
             key = VK_3\r\n\
             type = cycle\r\n\
             $swapkey = 2, 10\r\n\
             [TextureOverrideBody]\r\n\
             if $swapkey == 2\r\n\
             \tvb0 = ResourceBody2\r\n\
             else if $swapkey == 10\r\n\
             \tvb0 = ResourceBody10\r\n\
             else\r\n\
             \tvb0 = ResourceBody0\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        let toggle = &toggles[0];
        assert_eq!(toggle.name, "swapkey");
        assert_eq!(toggle.value, "0");
        assert_eq!(
            toggle.options,
            vec!["0".to_string(), "2".to_string(), "10".to_string()]
        );
        assert!(
            toggle.options.contains(&toggle.value),
            "currentValue must be one of options"
        );
    }

    #[test]
    fn present_derived_selector_is_exposed() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $outfit = 0\r\n\
             global persist $outfit_on = 0\r\n\
             [KeyOutfit]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $outfit = 0, 1\r\n\
             [Present]\r\n\
             if $outfit == 1\r\n\
             \t$outfit_on = 1\r\n\
             else\r\n\
             \t$outfit_on = 0\r\n\
             endif\r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if $outfit_on == 1\r\n\
             \tvb0 = ResourceOutfit1\r\n\
             else\r\n\
             \tvb0 = ResourceOutfit0\r\n\
             endif\r\n",
        )];
        let mut state = base_state(&parsed);
        // `$outfit_on` is only derived by `[Present]`, exactly as in the build.
        for (_, _, lines) in &parsed {
            variants::apply_present_assignments(lines, &mut state);
        }
        assert_eq!(state.value("outfit_on"), Some("0"));
        let harvest = harvest_all(&parsed, &state);
        assert!(harvest.active.contains("resourceoutfit0"));

        let toggles = supported_toggles(&parsed, &state, &harvest);
        let outfit = toggles
            .iter()
            .find(|toggle| toggle.name == "outfit")
            .expect("Present-mediated selector must be exposed");
        assert_eq!(outfit.value, "0");
        assert_eq!(outfit.options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn completed_boolean_pair_makes_a_single_branch_toggle_exposed() {
        // Only `0` is written: the `else` branch is the implicit `1`.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $show_weapon = 0\r\n\
             [KeyShowWeapon]\r\n\
             key = VK_1\r\n\
             type = toggle\r\n\
             $show_weapon = 0\r\n\
             [TextureOverrideWeapon]\r\n\
             if $show_weapon == 0\r\n\
             \tvb0 = ResourceWeaponHidden\r\n\
             else\r\n\
             \tvb0 = ResourceWeaponShown\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1);
        assert_eq!(toggles[0].options, vec!["0".to_string(), "1".to_string()]);
    }


    #[test]
    fn build_preview_honours_a_toggle_override() {
        let mods = std::env::temp_dir().join(format!(
            "zzmm-toggle-preview-{}",
            std::process::id()
        ));
        let root = mods.join("ToggleWeaponMod");
        let _ = std::fs::remove_dir_all(&mods);
        std::fs::create_dir_all(&root).expect("temp mod dir");

        let vertex_buffer = |vertices: usize| {
            let mut bytes = Vec::with_capacity(vertices * 40);
            for index in 0..vertices {
                let base = index as f32 * 0.1;
                for value in [base, 0.0, base] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                bytes.extend_from_slice(&[0u8; 28]);
            }
            bytes
        };
        let index_buffer = |indices: &[u16]| -> Vec<u8> {
            indices.iter().flat_map(|index| index.to_le_bytes()).collect()
        };

        std::fs::write(root.join("WeaponOffPosition.buf"), vertex_buffer(4)).expect("off vb");
        std::fs::write(root.join("WeaponOnPosition.buf"), vertex_buffer(8)).expect("on vb");
        std::fs::write(root.join("WeaponOff.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("off ib");
        std::fs::write(root.join("WeaponOn.ib"), index_buffer(&[0, 1, 2, 3, 4, 5]))
            .expect("on ib");
        std::fs::write(
            root.join("weapon.ini"),
            "[Constants]\r\n\
             global persist $show_weapon = 0\r\n\
             \r\n\
             [KeyShowWeapon]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $show_weapon = 0, 1\r\n\
             \r\n\
             [ResourceWeaponOffPosition]\r\n\
             filename = WeaponOffPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceWeaponOnPosition]\r\n\
             filename = WeaponOnPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceWeaponOffIB]\r\n\
             filename = WeaponOff.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceWeaponOnIB]\r\n\
             filename = WeaponOn.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideWeapon]\r\n\
             hash = abc\r\n\
             if $show_weapon == 0\r\n\
             \tvb0 = ResourceWeaponOffPosition\r\n\
             \tib = ResourceWeaponOffIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceWeaponOnPosition\r\n\
             \tib = ResourceWeaponOnIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             endif\r\n",
        )
        .expect("ini");

        let base = build_preview(&mods, "ToggleWeaponMod", None, true).expect("base preview");
        assert_eq!(base.toggles.len(), 1, "{:?}", base.toggles);
        assert_eq!(base.toggles[0].name, "show_weapon");
        assert_eq!(base.toggles[0].value, "0");
        assert_eq!(base.parts.len(), 1);
        assert_eq!(base.parts[0].name, "WeaponOff");
        assert_eq!(base.parts[0].vertex_count, 4);

        let toggled = build_preview(
            &mods,
            "ToggleWeaponMod",
            Some(vec![PreviewToggleValue {
                name: "Show_Weapon".to_string(),
                value: "1".to_string(),
            }]),
            true,
        )
        .expect("override preview");
        assert_eq!(toggled.parts.len(), 1);
        assert_eq!(toggled.parts[0].name, "WeaponOn");
        // The buffer holds 8 vertices; the draw's six indices reference six of
        // them, and meshoptimizer's pass ships only what is drawn.
        assert_eq!(toggled.parts[0].vertex_count, 6);
        assert_eq!(toggled.parts[0].triangle_count, 2);
        assert_eq!(toggled.toggles[0].value, "1");
    }

    /// `Sunbringer Lindverne Bunny`'s shape, all three traps at once:
    ///
    /// * the body position is a buffer the mod's own compute shader fills
    ///   (`[ResourceBodyPosed]`, no file, written from `BodyPos_Lind.buf`), so
    ///   the draw binds something that cannot be decoded while its source can;
    /// * one section draws the head slice and then the body, binding two index
    ///   buffers in sequence under the same `match_first_index` — consecutive
    ///   slices, not alternatives of one draw;
    /// * the horns have their own position and index buffer, which the body's
    ///   fallback used to swallow and then draw against the wrong vertices (the
    ///   spikes the preview showed).
    #[test]
    fn renders_a_compute_filled_body_with_the_index_buffers_it_draws() {
        let mods = std::env::temp_dir().join(format!(
            "zzmm-compute-preview-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&mods);

        let vertices = |count: usize| -> Vec<u8> { vec![0u8; count * 40] };
        let indices = |values: &[u16]| -> Vec<u8> {
            let mut bytes = Vec::new();
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes
        };

        let root = mods.join("ComputePosed");
        fs::create_dir_all(&root).expect("compute dir");
        fs::write(root.join("BodyPos_Lind.buf"), vertices(6)).expect("pos vb");
        fs::write(root.join("BodyIB.buf"), indices(&[0, 1, 2, 3, 4, 5])).expect("body ib");
        fs::write(root.join("HeadEarsIB.buf"), indices(&[0, 1, 2])).expect("head ib");
        fs::write(root.join("HornsPos.buf"), vertices(3)).expect("horns vb");
        fs::write(root.join("HornsIB.buf"), indices(&[0, 1, 2])).expect("horns ib");
        fs::write(
            root.join("body.ini"),
            "[TextureOverrideBodyPosition]\r\n\
             hash = 9d012702\r\n\
             run = CommandListCSPose\r\n\
             \r\n\
             [CommandListCSPose]\r\n\
             cs-t1 = copy ResourceBodyPosLind\r\n\
             cs-u0 = copy ResourceBodyPosed\r\n\
             run = CustomShaderCSPose\r\n\
             ResourceBodyPosed = copy cs-u0\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = c0975bbf\r\n\
             vb0 = ResourceBodyPosed\r\n\
             ib = ResourceHeadEarsIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             drawindexed = 3, 3, 0\r\n\
             \r\n\
             [TextureOverrideHorns]\r\n\
             hash = 41a44a7a\r\n\
             vb0 = ResourceHornsPos\r\n\
             ib = ResourceHornsIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             \r\n\
             [ResourceBodyPosed]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             array = 6\r\n\
             \r\n\
             [ResourceBodyPosLind]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             filename = BodyPos_Lind.buf\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             filename = BodyIB.buf\r\n\
             \r\n\
             [ResourceHeadEarsIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             filename = HeadEarsIB.buf\r\n\
             \r\n\
             [ResourceHornsPos]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             filename = HornsPos.buf\r\n\
             \r\n\
             [ResourceHornsIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             filename = HornsIB.buf\r\n",
        )
        .expect("compute ini");

        let preview = build_preview(&mods, "ComputePosed", None, true).expect("compute preview");
        let mut tris: Vec<u32> = preview
            .parts
            .iter()
            .map(|part| part.triangle_count)
            .collect();
        tris.sort_unstable();
        assert_eq!(preview.parts.len(), 3, "{:?}", preview.parts);
        assert_eq!(tris, [1, 1, 2], "head slice, horns, body");
        // The horns are drawn from their own position: the body's fallback must
        // not claim their index buffer and pair it with the body vertices.
        assert!(
            preview
                .parts
                .iter()
                .any(|part| part.name == "HornsPos" && part.triangle_count == 1),
            "{:?}",
            preview.parts
        );

        let _ = fs::remove_dir_all(&mods);
    }

    /// `Sunbringer Race Queen`'s shape: the body vertex buffer is drawn with
    /// index buffers named after the pieces (`SunbringerUpperIB`,
    /// `SunbringerLowerIB` — nothing says "body", and `vb0` is bound by a
    /// sibling override that shares the `hash`). The preview used to report no
    /// part at all; every bound index buffer now gets its own part.
    ///
    /// The abbreviated-name half of the same fix (`LindBunnyPos_Lind.buf`, the
    /// `Lindverne Bunny` shape) is pinned by `resources`' own unit test.
    #[test]
    fn renders_a_body_whose_index_buffers_are_named_after_its_pieces() {
        let mods = std::env::temp_dir().join(format!(
            "zzmm-versatile-preview-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&mods);

        let vertices = |count: usize| {
            let mut bytes = Vec::with_capacity(count * 40);
            for index in 0..count {
                let base = index as f32 * 0.1;
                for value in [base, 0.0, base] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                bytes.extend_from_slice(&[0u8; 28]);
            }
            bytes
        };
        let indices = |values: &[u16]| -> Vec<u8> {
            values.iter().flat_map(|index| index.to_le_bytes()).collect()
        };

        let pieces = mods.join("PieceIBs");
        fs::create_dir_all(&pieces).expect("piece dir");
        fs::write(pieces.join("BodyPosition.buf"), vertices(6)).expect("vb");
        fs::write(pieces.join("Upper.ib"), indices(&[0, 1, 2])).expect("upper ib");
        fs::write(pieces.join("Lower.ib"), indices(&[3, 4, 5])).expect("lower ib");
        fs::write(
            pieces.join("pieces.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceUpperIB]\r\n\
             filename = Upper.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceLowerIB]\r\n\
             filename = Lower.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBodyBlend]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceUpperIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = ResourceLowerIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("pieces ini");

        let preview = build_preview(&mods, "PieceIBs", None, true).expect("piece preview");
        assert_eq!(
            preview.parts.len(),
            2,
            "one part per bound index buffer: {:?}",
            preview
                .parts
                .iter()
                .map(|part| part.name.clone())
                .collect::<Vec<_>>()
        );

        let _ = fs::remove_dir_all(&mods);
    }

    fn texture(section: &str, filename: &str) -> IniResource {
        IniResource {
            section: section.to_string(),
            filename: Some(filename.to_string()),
            ..IniResource::default()
        }
    }

    #[test]
    fn an_ib_name_beats_a_sibling_sections_data_map() {
        let visible = vec![
            texture("ResourceBody1BNormalMap", "Body1BNormalMap.dds"),
            texture("ResourceBody1BDiffuse", "Body1BDiffuse.dds"),
        ];
        let index = IniResource {
            section: "ResourceBody1BIB".to_string(),
            filename: Some("Body1B.ib".to_string()),
            ..IniResource::default()
        };

        let mut warnings = Vec::new();
        let material = load_texture(
            Path::new("."),
            &visible,
            "body1b",
            Some("resourcebody1bnormmap"),
            Some(&index),
            Some(&Harvest::default()),
            &mut warnings,
            &mut TextureCache::default(),
        )
        .material;

        assert_eq!(material.as_deref(), Some("Body1BDiffuse.dds"));
    }

    #[test]
    fn never_uses_a_normal_map_as_the_colour_source() {
        let visible = vec![texture("ResourceKnifeNormalMap", "KnifeNormalMap.dds")];

        let mut warnings = Vec::new();
        let texture = load_texture(
            Path::new("."),
            &visible,
            "knife",
            Some("resourceknifenormalmap"),
            None,
            None,
            &mut warnings,
            &mut TextureCache::default(),
        );

        assert!(texture.key.is_none());
        assert!(texture.material.is_none());
    }

    #[test]
    fn resolves_a_redeclared_resource_inside_the_draws_own_ini_folder() {
        let root = Path::new(".");
        let seed_dir = root.join("Seed");
        let funnel_dir = root.join("Funnel");

        // Both sub-INIs declare `[Resource_Body_Diffuse]` with different files.
        let mut seed_body = texture("Resource_Body_Diffuse", "Tex\\body.dds");
        seed_body.base_dir = Some(seed_dir.clone());
        let mut funnel_body = texture("Resource_Body_Diffuse", "Fuyou.dds");
        funnel_body.base_dir = Some(funnel_dir);
        // Funnel sorts first, so a global first-match would pick its atlas.
        let visible = vec![&funnel_body, &seed_body];

        let chosen = named_resource(&visible, "resource_body_diffuse", Some(seed_dir.as_path()))
            .expect("same-folder definition");
        assert_eq!(chosen.filename.as_deref(), Some("Tex\\body.dds"));

        // No same-folder candidate: fall back to the global match so
        // texture-only INIs that live away from the mesh still resolve.
        let chosen = named_resource(
            &visible,
            "resource_body_diffuse",
            Some(Path::new("elsewhere")),
        )
        .expect("global fallback");
        assert_eq!(chosen.filename.as_deref(), Some("Fuyou.dds"));
    }

    #[test]
    fn skips_declared_but_missing_identity_textures() {
        let dir = std::env::temp_dir().join(format!("zzmm-tex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        // The bound atlas exists; the IB-named alternative was declared in the
        // INI but never shipped (Yuzuha's outfit).
        std::fs::write(dir.join("Tenga.dds"), b"not a dds").expect("write atlas");

        let mut body = texture("ResourceBody.Tenga", "Tenga.dds");
        body.base_dir = Some(dir.clone());
        let mut outfit = texture("ResourceYuzuhaOutfitADiffuse", "YuzuhaOutfitADiffuse.dds");
        outfit.base_dir = Some(dir.clone());
        let visible = vec![outfit, body];

        let index = IniResource {
            section: "ResourceYuzuhaOutfitAIB".to_string(),
            filename: Some("YuzuhaOutfitA.ib".to_string()),
            base_dir: Some(dir.clone()),
            ..IniResource::default()
        };

        let mut harvest = Harvest::default();
        harvest.index_texture_section.insert(
            "resourceyuzuhaoutfitaib".to_string(),
            "textureoverrideyuzuhaskina".to_string(),
        );
        harvest.index_texture.insert(
            "resourceyuzuhaoutfitaib".to_string(),
            "resourcebody.tenga".to_string(),
        );

        let mut warnings = Vec::new();
        let picked = load_texture(
            &dir,
            &visible,
            "yuzuhaoutfit",
            Some("resourcebody.tenga"),
            Some(&index),
            Some(&harvest),
            &mut warnings,
            &mut TextureCache::default(),
        );

        assert_eq!(picked.material.as_deref(), Some("Tenga.dds"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decodes_each_colour_map_only_once() {
        let dir = std::env::temp_dir().join(format!("zzmm-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        // A 2x2 uncompressed BGRA DDS, so the first load really decodes pixels.
        let mut dds = vec![0u8; 128];
        dds[0..4].copy_from_slice(b"DDS ");
        dds[4..8].copy_from_slice(&124u32.to_le_bytes());
        dds[12..16].copy_from_slice(&2u32.to_le_bytes());
        dds[16..20].copy_from_slice(&2u32.to_le_bytes());
        dds[88..92].copy_from_slice(&32u32.to_le_bytes());
        dds[92..96].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        dds[96..100].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        dds[100..104].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        dds[104..108].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        dds.extend_from_slice(&[0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255]);

        let path = dir.join("SharedAtlas.dds");
        std::fs::write(&path, &dds).expect("write dds");

        // The same atlas is bound by every part of a mesh; it must be decoded
        // and encoded once, not once per part.
        let mut cache = TextureCache::default();
        let first = cache.load(&path, true).expect("first load");
        let second = cache.load(&path, true).expect("second load");

        assert!(Arc::ptr_eq(&first, &second), "the second read reuses the first decode");
        assert_eq!(cache.entries.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_stale_and_backup_ini_names() {
        assert!(is_ignored_ini_name("disabled_backup_1.merged.ini"));
        assert!(is_ignored_ini_name("old seed.ini"));
        assert!(is_ignored_ini_name("backup_body.ini"));
        assert!(is_ignored_ini_name("~temp.ini"));
        assert!(is_ignored_ini_name("body - copy.ini"));
        assert!(!is_ignored_ini_name("body.ini"));
        assert!(!is_ignored_ini_name("seed.ini"));
    }

    #[test]
    fn prefers_the_self_named_index_over_a_cross_draw_alias() {
        let buffers = vec![
            IniResource {
                section: "ResourceBellelegsPosition".to_string(),
                filename: Some("BellelegsPosition.buf".to_string()),
                ..IniResource::default()
            },
            IniResource {
                section: "ResourceBellelegsAIB".to_string(),
                filename: Some("BellelegsA.ib".to_string()),
                format: Some("DXGI_FORMAT_R32_UINT".to_string()),
                ..IniResource::default()
            },
            IniResource {
                section: "ResourceBellebodyAIB".to_string(),
                filename: Some("BellebodyA.ib".to_string()),
                format: Some("DXGI_FORMAT_R32_UINT".to_string()),
                ..IniResource::default()
            },
        ];

        // The body section binds the legs IB while drawing the body VB, so the
        // alias table claims the body IB belongs to the legs as well.
        let mut harvest = Harvest::default();
        harvest.index_position.insert(
            "resourcebellebodyaib".to_string(),
            "ResourceBellelegsVB".to_string(),
        );
        harvest
            .bound_indices
            .insert("resourcebellebodyaib".to_string());
        harvest
            .bound_indices
            .insert("resourcebellelegsaib".to_string());

        let plans = select_index_plan(
            Path::new("."),
            &buffers,
            "bellelegs",
            "ResourceBellelegsPosition",
            0,
            &harvest,
            &HashMap::new(),
            &HashMap::new(),
        );

        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].resource.section, "ResourceBellelegsAIB");
    }

    #[test]
    fn splits_character_and_component_from_mesh_names() {
        assert_eq!(
            split_character_name("nekomatabody"),
            Some(("nekomata".to_string(), "body".to_string()))
        );
        assert_eq!(
            split_character_name("nekomatalegs"),
            Some(("nekomata".to_string(), "legs".to_string()))
        );
        assert_eq!(
            split_character_name("yixuancoat"),
            Some(("yixuan".to_string(), "coat".to_string()))
        );
        // A third-party prefix breaks the leading alphabetic run.
        assert_eq!(split_character_name("a_special_daytriggerhair"), None);
        assert_eq!(character_token("Yanagimod"), Some("yanagi".to_string()));
        assert_eq!(character_token("YiXuanMod"), Some("yixuan".to_string()));
    }

    #[test]
    fn library_only_borrows_body_atlases_for_body_parts() {
        let entry = |path: &str, character: &str, component: &str| TextureEntry {
            path: PathBuf::from(path),
            character: character.to_string(),
            component: (!component.is_empty()).then(|| component.to_string()),
            is_head: is_head_texture(component),
        };
        let library = TextureLibrary {
            entries: vec![
                entry("mods/skin/NekomataBodyADiffuse.dds", "nekomata", "body"),
                entry("mods/skin/YiXuanBodyADiffuse.dds", "yixuan", "body"),
            ],
        };
        let root = Path::new("mods/current");

        // Legs are drawn on the body sheet, so the sibling atlas is valid.
        assert_eq!(
            library.find("nekomatalegs", "nekomata", root),
            Some(PathBuf::from("mods/skin/NekomataBodyADiffuse.dds"))
        );
        // A coat has its own UV island; painting it with the body sheet is wrong.
        assert_eq!(library.find("yixuancoat", "yixuan", root), None);
        // Hair is never borrowed from a body sheet.
        assert_eq!(library.find("yanagihair", "yanagi", root), None);
    }
}

/// Resource `filename` resolution. 3DMigoto resolves a declared file against
/// the folder of the INI that declares it; a same-named file living in another
/// variant's folder must never be substituted for it.
#[cfg(test)]
mod resource_path_tests {
    use super::*;

    fn vertex_buffer(vertices: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(vertices * 40);
        for index in 0..vertices {
            let base = index as f32 * 0.1;
            for value in [base, 0.0, base] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&[0u8; 28]);
        }
        bytes
    }

    fn index_buffer(indices: &[u16]) -> Vec<u8> {
        indices
            .iter()
            .flat_map(|index| index.to_le_bytes())
            .collect()
    }

    fn temp_mods(name: &str) -> PathBuf {
        let mods = std::env::temp_dir().join(format!("zzmm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mods);
        mods
    }

    fn texture(section: &str, filename: &str) -> IniResource {
        IniResource {
            section: section.to_string(),
            filename: Some(filename.to_string()),
            ..IniResource::default()
        }
    }

    #[test]
    fn a_relative_path_resolves_inside_the_declaring_inis_folder() {
        // Both variants ship the same file names; only the declared variant's
        // files may be used. The previous resolution joined the path onto the
        // INI *file* and then searched the mod by name, which returned
        // `Variant.01`'s buffer for the active `Variant.02` draw.
        let mods = temp_mods("variant-paths");
        let root = mods.join("VariantMod");
        for variant in ["Variant.01", "Variant.02"] {
            std::fs::create_dir_all(root.join(variant)).expect("variant dir");
        }
        std::fs::write(root.join("Variant.01/BodyPosition.buf"), vertex_buffer(4)).expect("vb 1");
        std::fs::write(root.join("Variant.02/BodyPosition.buf"), vertex_buffer(8)).expect("vb 2");
        std::fs::write(root.join("Variant.01/Body.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("ib 1");
        std::fs::write(
            root.join("Variant.02/Body.ib"),
            index_buffer(&[0, 1, 2, 1, 2, 3, 4, 5, 6, 7, 4, 6]),
        )
        .expect("ib 2");
        std::fs::write(
            root.join("variant.ini"),
            "[Constants]\r\n\
             global persist $v = 1\r\n\
             \r\n\
             [ResourceBodyPosition.0]\r\n\
             filename = .\\Variant.01\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyPosition.1]\r\n\
             filename = .\\Variant.02\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB.0]\r\n\
             filename = .\\Variant.01\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceBodyIB.1]\r\n\
             filename = .\\Variant.02\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if $v == 0\r\n\
             \tvb0 = ResourceBodyPosition.0\r\n\
             \tib = ResourceBodyIB.0\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosition.1\r\n\
             \tib = ResourceBodyIB.1\r\n\
             \tdrawindexed = 12, 0, 0\r\n\
             endif\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "VariantMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 8, "active variant's position buffer");
        assert_eq!(preview.parts[0].triangle_count, 4, "active variant's index buffer");

        // The other variant still resolves to its own files.
        let other = build_preview(
            &mods,
            "VariantMod",
            Some(vec![PreviewToggleValue {
                name: "v".to_string(),
                value: "0".to_string(),
            }]),
            true,
        )
        .expect("preview");
        assert_eq!(other.parts[0].vertex_count, 4);
        assert_eq!(other.parts[0].triangle_count, 2);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_missing_relative_path_is_reported_and_never_substituted() {
        // `Variant.02` ships no `Body.ib`; `Variant.01`'s must not stand in for
        // it. The head slice keeps the preview alive so the warning is
        // observable on a successful build.
        let mods = temp_mods("missing-path");
        let root = mods.join("MissingMod");
        std::fs::create_dir_all(root.join("Variant.01")).expect("variant 1");
        std::fs::create_dir_all(root.join("Variant.02")).expect("variant 2");
        std::fs::write(root.join("Variant.02/BodyPosition.buf"), vertex_buffer(9)).expect("vb");
        std::fs::write(root.join("Variant.01/Body.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("foreign ib");
        std::fs::write(root.join("Variant.02/HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Variant.02/Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("missing.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = .\\Variant.02\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = .\\Variant.02\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = .\\Variant.02\\HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = .\\Variant.02\\Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "MissingMod", None, true).expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("Body.ib was not found on disk")),
            "missing buffer must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview.parts.iter().all(|part| part.triangle_count != 2),
            "the sibling variant's index buffer must not be used"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_bare_file_name_still_resolves_from_a_nested_ini() {
        // An INI in a subfolder may name a file that lives beside the mod root;
        // that documented fallback must survive the stricter path handling.
        let mods = temp_mods("bare-name");
        let root = mods.join("BareMod");
        std::fs::create_dir_all(root.join("sub")).expect("sub dir");
        std::fs::write(root.join("SharedPosition.buf"), vertex_buffer(4)).expect("vb");
        std::fs::write(root.join("Shared.ib"), index_buffer(&[0, 1, 2, 1, 2, 3])).expect("ib");
        std::fs::write(
            root.join("sub/part.ini"),
            "[ResourceSharedPosition]\r\n\
             filename = SharedPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceSharedIB]\r\n\
             filename = Shared.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideShared]\r\n\
             hash = abc\r\n\
             vb0 = ResourceSharedPosition\r\n\
             ib = ResourceSharedIB\r\n\
             drawindexed = 6, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "BareMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 4);
        assert_eq!(preview.parts[0].triangle_count, 2);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_nested_ini_resolves_a_path_written_from_the_mod_root() {
        // The INI lives in `sub/`, so its own folder is the first base; the
        // declared `Model/...` path is written from the mod root instead. Both
        // readings are the declared path, so the second one must be tried.
        let mods = temp_mods("nested-ini");
        let root = mods.join("NestedMod");
        std::fs::create_dir_all(root.join("sub")).expect("sub dir");
        std::fs::create_dir_all(root.join("Model")).expect("model dir");
        std::fs::write(root.join("Model/BodyPosition.buf"), vertex_buffer(6)).expect("vb");
        std::fs::write(
            root.join("Model/BodyIndex.ib"),
            index_buffer(&[0, 1, 2, 1, 2, 3, 4, 5, 3]),
        )
        .expect("ib");
        std::fs::write(
            root.join("sub/part.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = Model/BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = Model/BodyIndex.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 9, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "NestedMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 6);
        assert_eq!(preview.parts[0].triangle_count, 3);
        assert!(preview.warnings.is_empty(), "{:?}", preview.warnings);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_parent_step_that_stays_inside_the_mod_still_resolves() {
        // Installed mods reach shared files one level up
        // (`resources/..\textures\body\Blue.dds`); containment must allow that
        // while still refusing a step above the mod folder.
        let mods = temp_mods("parent-step");
        let root = mods.join("ParentMod");
        std::fs::create_dir_all(root.join("resources")).expect("ini dir");
        std::fs::create_dir_all(root.join("Model")).expect("model dir");
        std::fs::write(root.join("Model/BodyPosition.buf"), vertex_buffer(6)).expect("vb");
        std::fs::write(
            root.join("Model/BodyIndex.ib"),
            index_buffer(&[0, 1, 2, 1, 2, 3, 4, 5, 3]),
        )
        .expect("ib");
        std::fs::write(
            root.join("resources/part.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = ..\\Model\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = ..\\Model\\BodyIndex.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 9, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "ParentMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 6);
        assert_eq!(preview.parts[0].triangle_count, 3);
        assert!(preview.warnings.is_empty(), "{:?}", preview.warnings);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn path_normalisation_refuses_steps_above_the_mod_folder() {
        let root = Path::new("/mods/Mod");
        let resources = root.join("resources");

        // A step up from a subfolder stays inside the mod.
        assert_eq!(
            path_inside(root, &resources, "../textures/body/Blue.dds"),
            Some(root.join("textures/body/Blue.dds"))
        );
        // `.` segments and mixed steps normalise.
        assert_eq!(
            path_inside(root, &resources, "./.././Model/Body.buf"),
            Some(root.join("Model/Body.buf"))
        );
        // Climbing above the mod folder is refused.
        assert_eq!(path_inside(root, root, "../Leaked.buf"), None);
        assert_eq!(path_inside(root, &resources, "../../Leaked.buf"), None);
        // An absolute path outside the mod is refused.
        assert_eq!(path_inside(root, root, "C:/elsewhere/Leaked.buf"), None);
    }

    #[test]
    fn a_path_that_leaves_the_mod_folder_is_refused() {
        // The declared path walks out of the mod and a real file sits there.
        // The preview must not read it, and must say the buffer is missing.
        let mods = temp_mods("escape-path");
        let root = mods.join("EscapeMod");
        std::fs::create_dir_all(&root).expect("mod dir");
        std::fs::write(mods.join("LeakedPosition.buf"), vertex_buffer(9)).expect("outside vb");
        std::fs::write(root.join("HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("escape.ini"),
            "[ResourceLeakedPosition]\r\n\
             filename = ..\\LeakedPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideLeaked]\r\n\
             hash = abc\r\n\
             vb0 = ResourceLeakedPosition\r\n\
             draw = 9, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "EscapeMod", None, true).expect("preview");
        assert!(
            preview.warnings.iter().any(|warning| warning
                .contains("LeakedPosition.buf was not found on disk")),
            "the refused path must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview
                .parts
                .iter()
                .all(|part| part.vertex_count != 9 && part.triangle_count != 3),
            "a file outside the mod folder must never be read"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_missing_path_is_never_filled_by_a_same_named_root_file() {
        // The declared `.\Variant.02\Body.ib` is absent; a same-named file sits
        // at the mod root. The path must not fall back to it.
        let mods = temp_mods("root-basename");
        let root = mods.join("RootNameMod");
        std::fs::create_dir_all(root.join("Variant.02")).expect("variant dir");
        std::fs::write(root.join("Variant.02/BodyPosition.buf"), vertex_buffer(9)).expect("vb");
        std::fs::write(root.join("Body.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("root ib");
        std::fs::write(root.join("HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("rootname.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = .\\Variant.02\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = .\\Variant.02\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "RootNameMod", None, true).expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("Body.ib was not found on disk")),
            "missing path must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview.parts.iter().all(|part| part.triangle_count != 2),
            "the root-level same-named file must not stand in for the missing path"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn the_mod_root_ini_wins_a_position_tiebreak() {
        // Two INIs declare the same component, so one position is kept. The
        // sub-INI sorts first, so only the "declared by the mod-root INI"
        // tiebreak can pick the root one: its folder, not its file path, is
        // what makes it the primary declaration.
        let mods = temp_mods("root-tiebreak");
        let root = mods.join("RootTieMod");
        std::fs::create_dir_all(root.join("Root")).expect("root folder");
        std::fs::create_dir_all(root.join("aaa/Sub")).expect("sub folder");
        std::fs::write(root.join("Root/BodyPosition.buf"), vertex_buffer(6)).expect("root vb");
        std::fs::write(root.join("aaa/Sub/BodyPosition.buf"), vertex_buffer(3)).expect("sub vb");
        std::fs::write(
            root.join("mod.ini"),
            "[ResourceRootBodyPosition]\r\n\
             filename = Root/BodyPosition.buf\r\n\
             stride = 40\r\n",
        )
        .expect("root ini");
        std::fs::write(
            root.join("aaa/other.ini"),
            "[ResourceSubBodyPosition]\r\n\
             filename = Sub/BodyPosition.buf\r\n\
             stride = 40\r\n",
        )
        .expect("sub ini");

        let preview = build_preview(&mods, "RootTieMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(
            preview.parts[0].vertex_count, 6,
            "the mod-root INI's copy must win the tiebreak"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn the_mod_root_ini_wins_an_index_tiebreak() {
        // Same component from a sub-INI (sorts first by section name) and from
        // the mod-root INI: the root declaration must be the surviving plan.
        let root = Path::new("/mods/RankMod");
        let sub = root.join("Sub");
        let resource = |section: &str, filename: &str, folder: &Path, ini: &Path| IniResource {
            section: section.to_string(),
            filename: Some(filename.to_string()),
            format: Some("DXGI_FORMAT_R32_UINT".to_string()),
            base_dir: Some(ini.to_path_buf()),
            resolve_dir: Some(folder.to_path_buf()),
            ..IniResource::default()
        };
        let buffers = vec![
            IniResource {
                section: "ResourceBodyPosition".to_string(),
                filename: Some("BodyPosition.buf".to_string()),
                stride: Some(40),
                base_dir: Some(root.join("mod.ini")),
                resolve_dir: Some(root.to_path_buf()),
                ..IniResource::default()
            },
            resource("ResourceBodyIBA", "BodyIB.ib", &sub, &sub.join("other.ini")),
            resource("ResourceBodyIBZ", "BodyIB.ib", root, &root.join("mod.ini")),
        ];

        let plans = select_index_plan(
            root,
            &buffers,
            "body",
            "ResourceBodyPosition",
            0,
            &Harvest::default(),
            &HashMap::new(),
            &HashMap::new(),
        );

        assert_eq!(plans.len(), 1, "{:?}", plans.len());
        assert_eq!(
            plans[0].resource.section, "ResourceBodyIBZ",
            "the mod-root INI's index buffer must win the tiebreak"
        );
    }

    #[test]
    fn a_texture_scope_prefers_the_draws_own_folder() {
        // Both sub-INIs redeclare `Resource_Body_Diffuse`; the draw comes from
        // `Seed`, so its folder's definition must win even though `Funnel`
        // sorts first. The scope is a folder, not an INI file path.
        let root = Path::new("/mods/ScopeMod");
        let seed = root.join("Seed");
        let funnel = root.join("Funnel");

        let mut funnel_body = texture("Resource_Body_Diffuse", "Fuyou.dds");
        funnel_body.resolve_dir = Some(funnel);
        let mut seed_body = texture("Resource_Body_Diffuse", "Tex\\body.dds");
        seed_body.resolve_dir = Some(seed.clone());
        let visible = vec![&funnel_body, &seed_body];

        let index = IniResource {
            section: "ResourceYuzuhaSkinAIB".to_string(),
            resolve_dir: Some(seed.clone()),
            ..IniResource::default()
        };

        let chosen = named_resource(&visible, "resource_body_diffuse", index.scope_dir())
            .expect("same-folder definition");
        assert_eq!(chosen.filename.as_deref(), Some("Tex\\body.dds"));
    }

    #[cfg(windows)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    #[cfg(unix)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[cfg(not(any(windows, unix)))]
    fn make_dir_link(_link: &Path, _target: &Path) -> bool {
        false
    }

    #[test]
    fn a_directory_link_out_of_the_mod_is_refused() {
        // The mod contains a directory link to a folder outside itself that
        // holds a real buffer. Lexically the path is inside the mod, so only
        // the canonical containment check can refuse it.
        let mods = temp_mods("dir-link");
        let root = mods.join("LinkMod");
        std::fs::create_dir_all(&root).expect("mod dir");
        let outside = mods.join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        std::fs::write(outside.join("LeakedPosition.buf"), vertex_buffer(9)).expect("outside vb");
        std::fs::write(root.join("HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("link.ini"),
            "[ResourceLeakedPosition]\r\n\
             filename = linked/LeakedPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideLeaked]\r\n\
             hash = abc\r\n\
             vb0 = ResourceLeakedPosition\r\n\
             draw = 9, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        if !make_dir_link(&root.join("linked"), &outside) {
            eprintln!("skipping: this environment cannot create a directory link");
            let _ = std::fs::remove_dir_all(&mods);
            return;
        }

        let preview = build_preview(&mods, "LinkMod", None, true).expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("LeakedPosition.buf was not found on disk")),
            "a linked file outside the mod must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview.parts.iter().all(|part| part.vertex_count != 9),
            "a file reached through a link out of the mod must never be read"
        );

        let _ = std::fs::remove_dir(&root.join("linked"));
        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn decodes_modding_studio_toggle_labels_from_comment_metadata() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};

        let payload = STANDARD.encode(
            r#"{"version":4,"toggles":{"a82f705d99614a4dbbb4730b24879f9c":{"name":"Short"}}}"#,
        );
        let parsed = vec![(
            "test.ini".to_string(),
            PathBuf::from("test.ini"),
            parser::split_lines(&format!("; Modding Studio toggle data: {payload}\n")),
        )];
        let labels = ms_toggle_labels(&parsed);
        assert_eq!(
            labels
                .get("ms_toggle_a82f705d99614a4dbbb4730b24879f9c")
                .map(String::as_str),
            Some("Short")
        );
    }

    fn tiny_rgba_dds(r: u8, g: u8, b: u8, a: u8) -> Vec<u8> {
        let mut out = vec![0u8; 128 + 4 * 4 * 4];
        out[0..4].copy_from_slice(b"DDS ");
        out[4..8].copy_from_slice(&124u32.to_le_bytes()); // dwSize
        out[8..12].copy_from_slice(&0x0002_1007u32.to_le_bytes()); // flags
        out[12..16].copy_from_slice(&4u32.to_le_bytes()); // height
        out[16..20].copy_from_slice(&4u32.to_le_bytes()); // width
        out[76..80].copy_from_slice(&32u32.to_le_bytes()); // pf size
        out[80..84].copy_from_slice(&0x41u32.to_le_bytes()); // DDPF_RGB | DDPF_ALPHAPIXELS
        out[88..92].copy_from_slice(&32u32.to_le_bytes()); // rgb bit count
        out[92..96].copy_from_slice(&0x0000_00ffu32.to_le_bytes()); // R
        out[96..100].copy_from_slice(&0x0000_ff00u32.to_le_bytes()); // G
        out[100..104].copy_from_slice(&0x00ff_0000u32.to_le_bytes()); // B
        out[104..108].copy_from_slice(&0xff00_0000u32.to_le_bytes()); // A
        for pixel in out[128..].chunks_exact_mut(4) {
            pixel.copy_from_slice(&[r, g, b, a]);
        }
        out
    }

    #[test]
    fn lindverne_merged_skeleton_pool_renders_and_filters_ui_panel_toggles() {
        let mods = temp_mods("lindverne-pool");
        let root = mods.join("LindverneMod");
        std::fs::create_dir_all(root.join("k")).expect("dir");

        // 6 vertices, stride 40 (positions + authored normals + tangents)
        let mut pos_bytes = Vec::new();
        let verts: [[f32; 3]; 6] = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.5, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.5, 2.0, 0.0],
        ];
        for p in &verts {
            for c in p {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
            // Authored unit normal (0, 0, 1)
            for c in [0.0f32, 0.0, 1.0] {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
            // Tangent (1, 0, 0, 1)
            for c in [1.0f32, 0.0, 0.0, 1.0] {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        std::fs::write(root.join("c0975bbf-Position.buf"), &pos_bytes).expect("pos");

        let mut ib_bytes = Vec::new();
        for idx in [0u32, 1, 2, 3, 4, 5] {
            ib_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("c0975bbf-64986-0.ib"), &ib_bytes).expect("ib");

        // Main INI: ZZMS compute-skinned Pool + DRAW_TYPE/VERTEX_COUNT + GameVb0 restore
        std::fs::write(
            root.join("Lindverne.ini"),
            "[Constants]\n\
             global persist $outfit = 0\n\
             global $active0 = 0\n\
             [KeyOutfit]\n\
             key = alt 5\n\
             type = cycle\n\
             $outfit = 0, 1\n\
             [TextureOverride_VB_c0975bbf_Blend]\n\
             hash = 11111111\n\
             if DRAW_TYPE == 2 || DRAW_TYPE == 4\n\
               $active0 = 1\n\
             elif DRAW_TYPE == 1 && VERTEX_COUNT == 6\n\
               run = CustomShaderZZMS_Skin_c0975bbf\n\
             endif\n\
             [CustomShaderZZMS_Skin_c0975bbf]\n\
             cs-t1 = ref ResourceZZMS_SkinPosition_c0975bbf\n\
             cs-u0 = ref PoolZZMS_Out_c0975bbf[$zzms_o0]\n\
             dispatch = 1, 1, 1\n\
             [TextureOverride_IB_c0975bbf]\n\
             hash = 22222222\n\
             ResourceZZMS_GameVb0 = ref vb0\n\
             vb0 = ref PoolZZMS_Out_c0975bbf[$zzms_o0]\n\
             ib = Resource_IB_c0975bbf\n\
             drawindexed = 3, 0, 0\n\
             if $outfit == 1\n\
               drawindexed = 3, 3, 0\n\
             endif\n\
             vb0 = ref ResourceZZMS_GameVb0\n\
             [ResourceZZMS_SkinPosition_c0975bbf]\n\
             type = Buffer\n\
             stride = 40\n\
             filename = c0975bbf-Position.buf\n\
             [Resource_IB_c0975bbf]\n\
             format = DXGI_FORMAT_R32_UINT\n\
             filename = c0975bbf-64986-0.ib\n\
             [ResourceZZMS_GameVb0]\n",
        )
        .expect("main ini");

        // Secondary 2D overlay panel INI with mouse-only $fade + row comment label
        std::fs::write(
            root.join("k/1.ini"),
            "[Constants]\n\
             global $fade = 0\n\
             [Present]\n\
             if $fade > 0\n\
               $fade = $fade - 1\n\
               ps-t100 = ResourceImageToRender\n\
               run = CustomShaderPanel\n\
             endif\n\
             [CustomShaderPanel]\n\
             o0 = set_viewport bb\n\
             draw = 4, 0\n\
             [KeyClick]\n\
             key = LBUTTON\n\
             run = CommandListClick\n\
             [CommandListClick]\n\
             ; Row 1: alt 5 - panties variant\n\
             $\\Lindverne\\outfit = ($\\Lindverne\\outfit + 1) % 2\n",
        )
        .expect("panel ini");

        let preview = build_preview(&mods, "LindverneMod", None, true).expect("preview");
        assert!(
            !preview.parts.is_empty(),
            "compute-skinned PoolZZMS_Out body must render, got warnings: {:?}",
            preview.warnings
        );

        let toggles = &preview.toggles;
        let names: Vec<&str> = toggles.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"outfit"), "outfit toggle missing: {toggles:?}");
        assert!(!names.contains(&"fade"), "2D panel $fade leaked into toggles: {toggles:?}");
        let outfit = toggles.iter().find(|t| t.name == "outfit").unwrap();
        assert_eq!(outfit.label, "Panties Variant");

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn gimi_orfix_ps_t0_normal_and_ps_t1_diffuse_binds_correctly() {
        let mods = temp_mods("gimi-orfix");
        let root = mods.join("GimiOrfixMod");
        std::fs::create_dir_all(&root).expect("dir");

        // 3 vertices, stride 40
        let mut pos_bytes = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
            pos_bytes.extend_from_slice(&[0u8; 28]);
        }
        std::fs::write(root.join("BodyPosition.buf"), &pos_bytes).expect("pos");

        // 3 UVs at offset 0 (stride 8, R32G32_FLOAT)
        let mut tc_bytes = Vec::new();
        for uv in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
            tc_bytes.extend_from_slice(&uv[0].to_le_bytes());
            tc_bytes.extend_from_slice(&uv[1].to_le_bytes());
        }
        std::fs::write(root.join("BodyTexcoord.buf"), &tc_bytes).expect("tc");

        let mut ib_bytes = Vec::new();
        for idx in [0u32, 1, 2] {
            ib_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("Body.ib"), &ib_bytes).expect("ib");

        // Create tiny valid 4x4 RGBA DDS files for normal and diffuse
        std::fs::write(root.join("BodyDiffuse.dds"), tiny_rgba_dds(200, 120, 80, 255))
            .expect("diffuse dds");
        std::fs::write(root.join("BodyNormalMap.dds"), tiny_rgba_dds(128, 128, 255, 255))
            .expect("normal dds");

        std::fs::write(
            root.join("Furina.ini"),
            "[TextureOverrideBodyPosition]\n\
             hash = 11111111\n\
             vb0 = ResourceBodyPosition\n\
             vb1 = ResourceBodyTexcoord\n\
             [TextureOverrideBodyIB]\n\
             hash = 22222222\n\
             ib = ResourceBodyIB\n\
             ps-t0 = ResourceBodyNormalMap\n\
             ps-t1 = ResourceBodyDiffuse\n\
             drawindexed = 3, 0, 0\n\
             [ResourceBodyPosition]\n\
             type = Buffer\n\
             stride = 40\n\
             filename = BodyPosition.buf\n\
             [ResourceBodyTexcoord]\n\
             type = Buffer\n\
             stride = 8\n\
             filename = BodyTexcoord.buf\n\
             [ResourceBodyIB]\n\
             format = DXGI_FORMAT_R32_UINT\n\
             filename = Body.ib\n\
             [ResourceBodyNormalMap]\n\
             filename = BodyNormalMap.dds\n\
             [ResourceBodyDiffuse]\n\
             filename = BodyDiffuse.dds\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "GimiOrfixMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        let part = &preview.parts[0];
        assert!(part.texture.is_some(), "diffuse ps-t1 should bind");
        assert!(part.normal.is_some(), "normal ps-t0 should bind as normal");
        assert_ne!(part.texture, part.normal, "diffuse and normal must not be swapped or identical");
        let diffuse_view = preview.textures.get(part.texture.as_ref().unwrap()).unwrap();
        let normal_view = preview.textures.get(part.normal.as_ref().unwrap()).unwrap();
        assert!(diffuse_view.srgb);
        assert!(!normal_view.srgb);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn wwmi_vb4_texcoord_and_base_vertex_location_renders_correctly() {
        let mods = temp_mods("wwmi-vb4");
        let root = mods.join("WwmiMod");
        std::fs::create_dir_all(&root).expect("dir");

        // 6 vertices: 0..3 at y=0..1, 3..6 at y=10..11; drawindexed uses base_vertex = 3
        let mut pos_bytes = Vec::new();
        for p in [
            [0.0f32, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 10.0, 0.0],
            [1.0, 10.0, 0.0],
            [0.0, 11.0, 0.0],
        ] {
            for c in p {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        std::fs::write(root.join("CharPosition.buf"), &pos_bytes).expect("pos");

        // 6 texcoords on vb4 at offset 0 (R32G32_FLOAT)
        let mut tc_bytes = Vec::new();
        for uv in [
            [0.0f32, 0.0],
            [0.5, 0.0],
            [0.0, 0.5],
            [0.2, 0.2],
            [0.8, 0.2],
            [0.2, 0.8],
        ] {
            tc_bytes.extend_from_slice(&uv[0].to_le_bytes());
            tc_bytes.extend_from_slice(&uv[1].to_le_bytes());
        }
        std::fs::write(root.join("CharTexcoord.buf"), &tc_bytes).expect("tc");

        let mut ib_bytes = Vec::new();
        for idx in [0u32, 1, 2] {
            ib_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("Char.ib"), &ib_bytes).expect("ib");

        std::fs::write(
            root.join("Mod.ini"),
            "[TextureOverrideComponent0]\n\
             hash = 33333333\n\
             vb0 = ResourceCharPosition\n\
             vb4 = ResourceCharTexcoord\n\
             ib = ResourceCharIB\n\
             drawindexed = 3, 0, 3\n\
             [ResourceCharPosition]\n\
             type = Buffer\n\
             stride = 12\n\
             filename = CharPosition.buf\n\
             [ResourceCharTexcoord]\n\
             type = Buffer\n\
             stride = 8\n\
             filename = CharTexcoord.buf\n\
             [ResourceCharIB]\n\
             format = DXGI_FORMAT_R32_UINT\n\
             filename = Char.ib\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "WwmiMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 3);
        assert!(!preview.parts[0].uvs.is_empty(), "vb4 texcoord should decode UVs");

        let _ = std::fs::remove_dir_all(&mods);
    }
}
