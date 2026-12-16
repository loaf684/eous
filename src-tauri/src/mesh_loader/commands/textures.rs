use super::*;

/// One resolved colour map: the key of the decoded preview, any diagnostic, and
/// the source file.
#[derive(Debug, Default)]
pub(super) struct TextureMatch {
    pub(super) key: Option<String>,
    pub(super) error: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) material: Option<String>,
}

/// Decoded colour maps, keyed by the file they were read from. A mod that binds
/// the same atlas to many sub-draws would otherwise decode and PNG-encode it
/// once per part. One installed mod binds three 8192x8192 BC7 maps to nearly
/// every draw, which made a single preview take over seven minutes.
#[derive(Default)]
pub(super) struct TextureCache {
    pub(super) gpu: Option<texture::GpuTextureSupport>,
    pub(super) entries: HashMap<(PathBuf, bool), Result<Arc<texture::PreparedTexture>, String>>,
    /// The textures this build actually painted with, one entry per file: the
    /// payload carries each preview once and parts point at it by key.
    pub(super) used: BTreeMap<String, PreviewTexture>,
}

impl TextureCache {
    pub(super) fn new(gpu: Option<texture::GpuTextureSupport>) -> Self {
        Self {
            gpu,
            entries: HashMap::new(),
            used: BTreeMap::new(),
        }
    }

    pub(super) fn load(
        &mut self,
        path: &Path,
        srgb: bool,
    ) -> Result<Arc<texture::PreparedTexture>, String> {
        let key = (path.to_path_buf(), srgb);
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }

        let loaded = texture::load_preview_texture_with_gpu(path, srgb, self.gpu.as_ref())
            .map_err(|error| error.to_string());
        if let Ok(texture) = &loaded {
            self.used
                .entry(texture.key.clone())
                .or_insert_with(|| PreviewTexture {
                    width: texture.width as u32,
                    height: texture.height as u32,
                    srgb,
                    has_alpha: texture.has_alpha,
                    encoding: texture.encoding,
                    mip_levels: texture.mip_levels.clone(),
                    rebuild_normal_z: texture.rebuild_normal_z,
                });
        }
        self.entries.insert(key, loaded.clone());
        loaded
    }
}

pub(super) fn load_texture(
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

pub(super) fn is_ui_texture(texture: &IniResource) -> bool {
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

pub(super) fn common_prefix_len(left: &str, right: &str) -> usize {
    left.chars()
        .zip(right.chars())
        .take_while(|(left, right)| left == right)
        .count()
}

/// Face/makeup maps belong to the head. Painting a body component with one is
/// worse than leaving it neutral.
pub(super) fn is_head_texture(stem: &str) -> bool {
    [
        "face", "makeup", "blush", "lips", "iris", "eyebrow", "eyelash", "teeth", "mouth",
    ]
    .iter()
    .any(|marker| stem.contains(marker))
}

pub(super) fn is_diffuse(stem: &str) -> bool {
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
pub(super) fn recolor_spec(state: &ToggleState, id: &str) -> Option<RecolorSpec> {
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
pub(super) fn named_resource<'a>(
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

pub(super) fn finish_texture(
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
pub(super) fn load_bound_texture(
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

pub(super) fn finish_texture_path(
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
pub(super) const COMPONENT_WORDS: &[&str] = &[
    "body", "legs", "leg", "hair", "face", "head", "coat", "gourd", "arm", "hand", "skin", "eye",
    "tail", "ear", "cloth", "weapon", "wing", "dress", "skirt", "shoe", "boot", "glove", "hat",
    "neck", "glass", "gun", "sword", "wea",
];

/// Split a name into the character it belongs to and the part it names. The
/// character is the leading alphabetic run before the first component word.
/// Names without a usable run (`A_Special_Day…`) yield `None`.
pub(super) fn split_character_name(name: &str) -> Option<(String, String)> {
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

pub(super) fn character_token(name: &str) -> Option<String> {
    split_character_name(name).map(|(character, _)| character)
}

/// Parts drawn on the character's body UV sheet. They may borrow another
/// mod's body atlas for the same character. Accessories (coat, gourd, glasses,
/// hair) have their own island and must never be painted with a body sheet.
pub(super) fn is_body_group(component: Option<&str>) -> bool {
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
pub(super) fn short_texture_tag(resource: &str) -> String {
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

pub(super) const MAX_LIBRARY_ENTRIES: usize = 4000;

/// Diffuse maps other installed mods ship, indexed by the character parsed out
/// of the file name. Used only as a last resort for a part whose own mod
/// deliberately leaves the colour to the game's original texture. Files under
/// the current mod are never considered.
#[derive(Default)]
pub(super) struct TextureLibrary {
    pub(super) entries: Vec<TextureEntry>,
}

pub(super) struct TextureEntry {
    pub(super) path: PathBuf,
    pub(super) character: String,
    pub(super) component: Option<String>,
    pub(super) is_head: bool,
}

impl TextureLibrary {
    pub(super) fn build(mods: &Path, root: &Path) -> Self {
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

    pub(super) fn find(&self, key: &str, character: &str, root: &Path) -> Option<PathBuf> {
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

pub(super) fn collect_diffuse_files(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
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

