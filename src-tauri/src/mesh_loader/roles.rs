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
    /// Normal, light, material, mask, specular…: data, never a colour source.
    Data,
}

const COLOUR_WORDS: &[&str] = &[
    "diffuse",
    "albedo",
    "basecolor",
    "base_color",
    "colormap",
    "colourmap",
    "color",
    "colour",
];

const DATA_WORDS: &[&str] = &[
    "normalmap",
    "normal",
    "norm",
    "nrm",
    "lightmap",
    "light",
    "material",
    "pbr",
    "mask",
    "specular",
    "roughness",
    "metalness",
    "metallic",
    "emissive",
    "glow",
    "heightmap",
    "height",
    "opacity",
    "alpha",
    "shader",
    "wengine",
    "_fx",
    "null",
];

fn contains_word(haystack: &str, words: &[&str]) -> bool {
    words.iter().any(|word| haystack.contains(word))
}

/// The role a slot name states: `ps-t[FilterBodyBDiffuse]` says colour,
/// `ps-t[FilterBodyBLightMap]` says data. A bare `ps-t3` says nothing.
pub fn role_of_slot(slot: &str) -> Option<Role> {
    let lower = slot.to_ascii_lowercase();
    if contains_word(&lower, COLOUR_WORDS) {
        return Some(Role::Colour);
    }
    if contains_word(&lower, DATA_WORDS) {
        return Some(Role::Data);
    }
    None
}

/// The role a resource name states, for loaders and mods that bind textures
/// without a named slot.
pub fn role_of_name(name: &str) -> Option<Role> {
    role_of_slot(name)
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

    /// Read `<loader>/Core/<importer>/{main.ini, Libraries/*.ini}`.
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
        if let Ok(entries) = std::fs::read_dir(core.join("Libraries")) {
            let mut libraries: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension()
                        .map(|extension| extension.to_string_lossy().eq_ignore_ascii_case("ini"))
                        .unwrap_or(false)
                })
                .collect();
            libraries.sort();
            files.extend(libraries);
        }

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

/// The role of one texture binding, from the slot name, then the loader table,
/// then the resource name.
pub fn binding_role(slot: &str, resource: &str) -> Option<Role> {
    if let Some(role) = role_of_slot(slot) {
        return Some(role);
    }
    if let Some(roles) = installed() {
        if let Some(role) = roles.role(slot) {
            return Some(role);
        }
    }
    role_of_name(resource)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_slot_states_its_role() {
        assert_eq!(role_of_slot("ps-t[FilterBodyBDiffuse]"), Some(Role::Colour));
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
        assert_eq!(roles.role("PS-T1"), Some(Role::Data));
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