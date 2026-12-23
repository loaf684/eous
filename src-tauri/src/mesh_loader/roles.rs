//! Texture slot roles, read from the INI slot names and from the loader the
//! user actually runs.
//!
//! Every XXMI importer binds the same four maps (colour, normal, light,
//! material) to different slots: Zenless names the slot in a filter
//! (`ps-t[FilterBodyBDiffuse]`), while Genshin, Star Rail and Wuthering Waves
//! use bare indices whose meaning comes from the loader's own shader fix
//! libraries (`ps-t3 = ref ResourceNormalMap`). Guessing the role from the
//! resource name alone breaks on the first mod that names its files its own way,
//! so the role is taken from, in order:
//!
//! 1. the slot name in the INI (`ps-t[FilterXDiffuse]`),
//! 2. the loader's `Core/<importer>/{main.ini,Libraries/*.ini}` tables,
//! 3. the resource-name vocabulary (the last resort, unchanged).
//!
//! The libraries live next to the Mods folder the user points at, so the table
//! describes the loader that will draw the mod — no per-release data to keep in
//! sync.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

/// What a texture slot means for shading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The colour/albedo sheet: the only map the preview paints with.
    Colour,
    /// Tangent-space normal map: relief detail, never a colour source.
    Normal,
    /// Light, material, mask, specular, fx, ramp…: data, never a colour source.
    Data,
}

impl Role {
    /// True for any non-colour map (normal, light, material, mask, fx…).
    pub fn is_data(self) -> bool {
        !matches!(self, Role::Colour)
    }
}

const COLOUR_WORDS: &[&str] = &[
    "diffuse",
    "albedo",
    "basecolor",
    "basecolour",
    "colormap",
    "colourmap",
    "diff",
    "alb",
];

const NORMAL_WORDS: &[&str] = &["normalmap", "normal", "norm", "nrm", "bump"];

const DATA_WORDS: &[&str] = &[
    "lightmap",
    "light",
    "materialmap",
    "material",
    "matcap",
    "pbr",
    "orm",
    "arm",
    "mrao",
    "mask",
    "specular",
    "spec",
    "roughness",
    "rough",
    "metalness",
    "metallic",
    "metalmap",
    "emissive",
    "emissivemap",
    "glow",
    "glowmap",
    "glowmapp",
    "heightmap",
    "height",
    "opacity",
    "opacitymap",
    "alpha",
    "alphamap",
    "specmap",
    "specularmap",
    "roughnessmap",
    "metalnessmap",
    "shadowmap",
    "aomap",
    "detailmap",
    "tintmap",
    "flowmap",
    "maskmap",
    "rampmap",
    "shader",
    "wengine",
    "fxmap",
    "fx",
    "sheen",
    "ramp",
    "shadowramp",
    "shadow",
    "outline",
    "lut",
    "ao",
    "ambient",
    "null",
];

/// Split a resource/slot identifier into lowercase words along punctuation,
/// digit boundaries, and camelCase transitions (`FilterStarlightBodyDiffuse` →
/// `["filter", "starlight", "body", "diffuse"]`, `SkinColorMask` →
/// `["skin", "color", "mask"]`, `Body_NRM` → `["body", "nrm"]`).
///
/// Word-level matching prevents character/outfit names like `Starlight`
/// (contains `light`), `Masquerade` (`mask`), or `Abnormal` (`norm`) from being
/// misclassified as data maps, while still catching glued suffixes like
/// `BodyDiffuse` or `HairNormalMap`.
fn split_identifier_words(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();

    for (index, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        if ch.is_ascii_digit() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let prev_lower = index > 0 && chars[index - 1].is_ascii_lowercase();
        let next_lower = index + 1 < chars.len() && chars[index + 1].is_ascii_lowercase();
        let prev_upper = index > 0 && chars[index - 1].is_ascii_uppercase();
        if ch.is_ascii_uppercase() && !current.is_empty() && (prev_lower || (prev_upper && next_lower)) {
            words.push(std::mem::take(&mut current));
        }
        current.push(ch.to_ascii_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// Match a vocabulary word against the identifier's tokens or glued token
/// suffixes (`bodynormalmap`, `hairdiffuse`, `bodylightmap`), while avoiding
/// false hits inside ordinary words (`starlight` ≠ `light`, `mask` inside a
/// longer root word).
fn matches_vocab(words: &[String], exact_words: &[&str], suffix_words: &[&str]) -> bool {
    words.iter().any(|word| {
        exact_words.iter().any(|candidate| word == candidate)
            || suffix_words.iter().any(|candidate| {
                word.len() > candidate.len()
                    && word.ends_with(candidate)
                    && !(*candidate == "light"
                        && (word.ends_with("starlight")
                            || word.ends_with("sunlight")
                            || word.ends_with("moonlight")
                            || word.ends_with("daylight")
                            || word.ends_with("twilight")
                            || word.ends_with("highlight")))
            })
    })
}

const COLOUR_SUFFIXES: &[&str] = &["diffuse", "albedo", "basecolor", "basecolour", "colormap", "colourmap"];
const NORMAL_SUFFIXES: &[&str] = &["normalmap", "normal", "nrm", "bump"];
const DATA_SUFFIXES: &[&str] = &[
    "lightmap",
    "light",
    "materialmap",
    "material",
    "matcap",
    "specular",
    "roughness",
    "metalness",
    "metallic",
    "metalmap",
    "emissive",
    "emissivemap",
    "glow",
    "glowmap",
    "glowmapp",
    "heightmap",
    "opacity",
    "opacitymap",
    "alpha",
    "alphamap",
    "specmap",
    "specularmap",
    "roughnessmap",
    "metalnessmap",
    "shadowmap",
    "aomap",
    "detailmap",
    "tintmap",
    "flowmap",
    "maskmap",
    "rampmap",
    "mask",
    "shadowramp",
    "colormask",
    "colourmask",
    "fxmap",
    "sheen",
];

/// The role a slot name states: `ps-t[FilterBodyBDiffuse]` says colour,
/// `ps-t[FilterBodyBNormalMap]` says normal, `ps-t[FilterBodyBLightMap]` says
/// data. A bare `ps-t3` says nothing.
pub fn role_of_slot(slot: &str) -> Option<Role> {
    let words = split_identifier_words(slot);
    if words.is_empty() {
        return None;
    }

    // Explicit compound masks like `SkinColorMask` or `ColorRamp` are data maps,
    // not colour sheets.
    let has_mask_or_ramp = matches_vocab(&words, &["mask", "ramp", "lut", "fx", "fxmap", "null"], &["colormask", "colourmask", "shadowramp", "fxmap"]);
    if matches_vocab(&words, COLOUR_WORDS, COLOUR_SUFFIXES) && !has_mask_or_ramp {
        return Some(Role::Colour);
    }
    if matches_vocab(&words, NORMAL_WORDS, NORMAL_SUFFIXES) {
        return Some(Role::Normal);
    }
    if matches_vocab(&words, DATA_WORDS, DATA_SUFFIXES) {
        return Some(Role::Data);
    }
    // Plain `color`/`colour` token counts as colour only when not paired with a
    // data qualifier (already checked above).
    if words.iter().any(|w| w == "color" || w == "colour") {
        return Some(Role::Colour);
    }
    // Single-letter suffix convention (`_d`, `_n`, `_nm`) used by some UE/Unity
    // exporters (WWMI/EFMI/HIMI).
    if let Some(last) = words.last() {
        match last.as_str() {
            "d" => return Some(Role::Colour),
            "n" | "nm" => return Some(Role::Normal),
            _ => {}
        }
    }
    None
}

/// The role a resource name states, for loaders and mods that bind textures
/// without a named slot.
pub fn role_of_name(name: &str) -> Option<Role> {
    let lower = name.to_ascii_lowercase();
    // Preserve exact matches for legacy `_fx` stems (`Body_FX`) that don't have
    // a trailing qualifier.
    if lower.ends_with("_fx") {
        return Some(Role::Data);
    }
    role_of_slot(name)
}

/// True when `name` names a normal map (`*NormalMap*`, `*Normal*`, `*_NRM*`,
/// `*_Norm*`, `*_NM`).
pub fn is_normal_name(name: &str) -> bool {
    matches!(role_of_name(name), Some(Role::Normal))
}

/// True when `name` names a lightmap (`*LightMap*`, `*_LM`, `*_Light`),
/// excluding ordinary words like `Starlight` / `Highlight`.
pub fn is_lightmap_name(name: &str) -> bool {
    let words = split_identifier_words(name);
    if words.is_empty() {
        return false;
    }
    if matches_vocab(&words, COLOUR_WORDS, COLOUR_SUFFIXES)
        || matches_vocab(&words, NORMAL_WORDS, NORMAL_SUFFIXES)
    {
        return false;
    }
    matches_vocab(&words, &["lightmap", "light", "lm"], &["lightmap", "light"])
}

/// True when `name` names a PBR/material mask (`*MaterialMap*`, `*Material*`,
/// `*_MM`, `*_ORM`, `*_ARM`, `*_MRAO`, `*_MetalMap`).
pub fn is_materialmap_name(name: &str) -> bool {
    let words = split_identifier_words(name);
    if words.is_empty() {
        return false;
    }
    if matches_vocab(&words, COLOUR_WORDS, COLOUR_SUFFIXES)
        || matches_vocab(&words, NORMAL_WORDS, NORMAL_SUFFIXES)
    {
        return false;
    }
    matches_vocab(
        &words,
        &[
            "materialmap",
            "material",
            "mm",
            "orm",
            "arm",
            "mrao",
            "metalmap",
            "pbr",
        ],
        &["materialmap", "material", "metalmap"],
    )
}

/// Slot index → role, as the loader's fix libraries declare it.
#[derive(Debug, Default, Clone)]
pub struct SlotRoles {
    slots: HashMap<String, Role>,
}

impl SlotRoles {
    pub fn role(&self, slot: &str) -> Option<Role> {
        self.slots.get(&slot.to_ascii_lowercase()).copied()
    }

    /// Read `<loader>/Core/<importer>/{main.ini, Libraries/**/*.ini}`.
    ///
    /// The lines that matter are the shader fixes' texture bindings
    /// (`ps-t3 = ref ResourceNormalMap`): their *resource* name states the role
    /// the loader expects on that slot. A slot bound to more than one role keeps
    /// the first, which is decided by the fix libraries' own order.
    pub fn for_loader(mods_dir: &Path) -> Self {
        let Some(loader_dir) = mods_dir.parent() else {
            return Self::default();
        };
        let importer = loader_dir
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_uppercase())
            .unwrap_or_default();
        let core = loader_dir.join("Core").join(&importer);

        let mut roles = Self::default();
        let mut files = vec![core.join("main.ini")];
        let mut libraries = Vec::new();
        collect_ini_recursive(&core.join("Libraries"), 0, &mut libraries);
        libraries.sort();
        files.extend(libraries);

        for file in files {
            let Ok(raw) = std::fs::read_to_string(&file) else {
                continue;
            };
            roles.absorb(&raw);
        }

        roles
    }

    /// Fold one INI body in. Kept separate so the rule is testable on text.
    pub fn absorb(&mut self, raw: &str) {
        for line in raw.lines() {
            let line = line.split(';').next().unwrap_or_default().trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            if !key.starts_with("ps-t") {
                continue;
            }
            // `ps-t3` only: a named filter slot is the mod's own business.
            if !key[4..].chars().all(|character| character.is_ascii_digit()) {
                continue;
            }
            let value = value.trim().trim_start_matches("ref ").trim();
            let Some(role) = role_of_name(value) else {
                continue;
            };
            self.slots.entry(key).or_insert(role);
        }
    }
}

/// The slot table of the loader that owns the Mods folder being previewed.
///
/// Cached per loader directory: reading a few hundred lines once per preview
/// would otherwise repeat for every part of every mod.
static CACHE: LazyLock<Mutex<HashMap<PathBuf, Arc<SlotRoles>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Table installed for the preview being built. The harvest walks INI text with
/// no path of its own, so the caller that knows the mod folder installs it.
static INSTALLED: RwLock<Option<Arc<SlotRoles>>> = RwLock::new(None);

pub fn for_mod_root(mod_root: &Path) -> Arc<SlotRoles> {
    // The mod sits in `<loader>/Mods/<folder>`; a mod outside a loader layout has
    // no table to read.
    let Some(loader_dir) = mod_root.parent().and_then(|mods| mods.parent()) else {
        return Arc::new(SlotRoles::default());
    };
    if let Some(cached) = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(loader_dir)
    {
        return cached.clone();
    }

    let roles = Arc::new(SlotRoles::for_loader(&mod_root.parent().unwrap_or(loader_dir)));
    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(loader_dir.to_path_buf(), roles.clone());
    roles
}

pub fn install(roles: Arc<SlotRoles>) {
    *INSTALLED
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(roles);
}

pub fn installed() -> Option<Arc<SlotRoles>> {
    INSTALLED
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn collect_ini_recursive(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_ini_recursive(&path, depth + 1, out);
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("ini"))
        {
            out.push(path);
        }
    }
}

/// The role of one texture binding: explicit slot name first, then explicit
/// resource name (so ORFix `ps-t0 = ResourceNormalMap` is never misread as
/// colour even if a loader library binds diffuse on `ps-t0`), then the loader
/// table for anonymous dump names (`ResourceTex0`).
pub fn binding_role(slot: &str, resource: &str) -> Option<Role> {
    if let Some(role) = role_of_slot(slot) {
        return Some(role);
    }
    if let Some(role) = role_of_name(resource) {
        return Some(role);
    }
    if let Some(roles) = installed() {
        if let Some(role) = roles.role(slot) {
            return Some(role);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_slot_states_its_role() {
        assert_eq!(role_of_slot("ps-t[FilterBodyBDiffuse]"), Some(Role::Colour));
        assert_eq!(role_of_slot("ps-t[FilterBodyBNormalMap]"), Some(Role::Normal));
        assert_eq!(role_of_slot("ps-t[FilterBodyBLightMap]"), Some(Role::Data));
        assert_eq!(role_of_slot("ps-t[FilterBodyBMaterialMap]"), Some(Role::Data));
        assert_eq!(role_of_slot("ps-t3"), None);
        assert_eq!(role_of_slot("ib"), None);
    }

    #[test]
    fn resource_names_state_a_role_and_colour_wins() {
        assert_eq!(role_of_name("ResourceBodyMaterial"), Some(Role::Data));
        assert_eq!(role_of_name("ResourceBodyMaterialDiffuse"), Some(Role::Colour));
        assert_eq!(role_of_name("BodyTexture"), None);
        assert_eq!(role_of_name("StarlightBody"), None);
        assert_eq!(role_of_name("MasqueradeDress"), None);
        assert_eq!(role_of_name("SkinColorMask"), Some(Role::Data));
        assert_eq!(role_of_name("ResourceFXMap"), Some(Role::Data));
        assert_eq!(role_of_name("ResourceLindverneStockingSheen"), Some(Role::Data));
        assert_eq!(role_of_name("ResourceBody_NRM"), Some(Role::Normal));
        assert!(is_normal_name("c0975bbf-64986-0-NormalMap"));
        assert!(is_normal_name("Body_N"));
        assert!(is_lightmap_name("c0975bbf-64986-0-LightMap"));
        assert!(is_lightmap_name("Body_LM"));
        assert!(!is_lightmap_name("StarlightBodyDiffuse"));
        assert!(is_materialmap_name("c0975bbf-64986-0-MaterialMap"));
        assert!(is_materialmap_name("Body_ORM"));
        assert!(!is_materialmap_name("ResourceBodyMaterialDiffuse"));
    }

    #[test]
    fn the_loader_libraries_supply_plain_slot_roles() {
        // The shape GIMI/SRMI/WWMI fixes use: a bare slot bound to a resource
        // whose name states the map.
        let mut roles = SlotRoles::default();
        roles.absorb(
            "[CommandListFixDNX]\n\
             ps-t0 = ref ResourceDiffuse\n\
             ps-t1 = ref ResourceNormalMap\n\
             ps-t2 = ref ResourceLightMap\n\
             ps-t3 = ref ResourceMaterialMap\n",
        );

        assert_eq!(roles.role("ps-t0"), Some(Role::Colour));
        assert_eq!(roles.role("PS-T1"), Some(Role::Normal));
        assert!(roles.role("PS-T1").unwrap().is_data());
        assert_eq!(roles.role("ps-t2"), Some(Role::Data));
        assert_eq!(roles.role("ps-t3"), Some(Role::Data));
        assert_eq!(roles.role("ps-t7"), None);
    }

    #[test]
    fn a_named_filter_slot_is_never_taken_from_the_libraries() {
        let mut roles = SlotRoles::default();
        roles.absorb("ps-t[FilterXDiffuse] = ref ResourceNormalMap\n");
        assert_eq!(roles.role("ps-t[filterxdiffuse]"), None);
    }
}