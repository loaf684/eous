//! Reads 3DMigoto's persisted toggle state (`d3dx_user.ini`) and works out
//! which resource sections the mod actually uses with that state.
//!
//! 3DMigoto saves every `global persist $var` to `d3dx_user.ini` next to
//! `d3dx.ini`, namespaced by the mod's deployed path, e.g.
//! `$\mods\<folder>\<file>.ini\swapkey = 1`. Mods with several variants put the
//! alternative resources inside `if $swapkey == 1 … endif` blocks in their
//! `[TextureOverride*]` sections, so evaluating those blocks with the saved
//! values selects exactly the variant the game shows.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use crate::ini_parser::parser::{self, IniLine};
use crate::ini_parser::text;
use crate::mesh_loader::{resources, roles};

/// Sentinel setting pushed for a whole-line commented `drawindexed` (for
/// example `; drawindexed = 9123, 0, 0`). `walk` records it against the index
/// buffer bound at that point without treating it as a submitted draw.
pub(super) const DISABLED_DRAW_MARKER: &str = "__disabled_drawindexed__";

/// Saved variable values for one mod, keyed by the lower-cased variable name.
#[derive(Debug, Default, Clone)]
pub struct ToggleState {
    pub(super) values: HashMap<String, String>,
    /// True when at least one value actually came from `d3dx_user.ini`.
    pub from_user_config: bool,
}

impl ToggleState {
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub(super) fn insert(&mut self, name: String, value: String) {
        self.values.insert(name, value);
    }

    /// Seed a preview-only system value (3DMigoto's `DRAW_TYPE`, `$active`)
    /// unless the mod or the saved user config already defines it.
    pub fn set_if_absent(&mut self, name: &str, value: &str) {
        if !self.values.contains_key(name) {
            self.values.insert(name.to_string(), value.to_string());
        }
    }

    /// Force a value, regardless of the INI default or saved state. Used for
    /// the viewer's explicit toggle overrides.
    pub fn set(&mut self, name: &str, value: &str) {
        self.insert(name.to_ascii_lowercase(), value.to_string());
    }

    /// Overlay values saved by 3DMigoto on top of the INI defaults.
    pub fn absorb(&mut self, other: &ToggleState) {
        for (name, value) in &other.values {
            self.values.insert(name.clone(), value.clone());
        }
        self.from_user_config |= other.from_user_config;
    }
}

/// One submitted `drawindexed` sub-range and the colour map that was bound when
/// it was submitted. A section that rebinds the diffuse between draws (a merged
/// hair + cape mod) paints different ranges with different textures, so the
/// range and its colour source travel together instead of collapsing onto the
/// first draw of the section.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawRange {
    pub count: u32,
    pub start: u32,
    /// Optional 3rd argument of `drawindexed = count, start, base_vertex`
    /// (`BaseVertexLocation` in D3D11). Critical for WWMI, EFMI, SRMI and
    /// merged multi-component VBs that index local 0-based slices with a vertex
    /// base offset.
    pub base_vertex: i32,
    /// Resolved colour map resource bound at this draw, if any. `None` means the
    /// draw inherited no diffuse (the game's original texture, or a runtime
    /// capture that has no file on disk).
    pub texture: Option<String>,
    /// Resolved normal map resource bound at this draw (e.g. `Resource\*\NormalMap`
    /// or GIMI/SRMI ORFix `ps-t0 = Resource*NormalMap`), if any.
    pub normal: Option<String>,
    /// Resolved light map resource bound at this draw (`Resource\*\LightMap`), if any.
    pub light_map: Option<String>,
    /// Resolved material/PBR map resource bound at this draw (`Resource\*\MaterialMap`), if any.
    pub material_map: Option<String>,
    /// Modding Studio recolour pass the draw runs over that colour map, as the
    /// 32-hex id of its `CommandListMSColor_<id>`. The mod applies the transform
    /// to the texture before the game shades it, so a part that carries one is
    /// painted with the recoloured texel, not the file's own colours.
    pub recolor: Option<String>,
    /// Draw transparency (`0 < opacity < 1`) for draws submitted through the
    /// TTLib transparency API (`$\TTL\alpha` + `CommandList\TTL\Draw`), or
    /// `None` for an ordinary opaque draw. The viewer renders a part with an
    /// opacity below 1 as a blended, depth-writing-off material so the body
    /// stays visible through the cloth as it does in game.
    pub opacity: Option<f32>,
    /// `hash =` of the section that submitted this draw, when it has one. The
    /// same index buffer can feed draws from several `hash =` groups, some of
    /// which index the game's original vertex buffer rather than the mod's.
    pub source_hash: Option<String>,
    /// Top-level section whose walk submitted this draw (a nested command list
    /// keeps its caller's section), so hash-group colour sharing can tell a
    /// split-INI sibling from a section that bound its own materials.
    pub source_section: Option<String>,
    /// True when the draw was submitted after an importer `SetTextures` call
    /// with no mod colour bound: it deliberately draws the game's original
    /// texture and must not inherit a hash group's shared colour.
    pub explicit_untextured: bool,
}

/// Compute-shader vertex morph specification extracted from a `[CustomShader*]`
/// that deforms a rest-pose position buffer (`cs-t0`) using a packed half-float
/// delta buffer (`cs-t1`) weighted by `xN`/`yN`/`zN`/`wN` shader constants into
/// an output vertex buffer (`cs-u0`).
#[derive(Debug, Clone, PartialEq)]
pub struct ComputeMorphSpec {
    pub output_buffer: String,
    pub rest_buffer: String,
    pub delta_buffer: String,
    /// Expressions bound to `xN`, `yN`, `zN`, `wN` before `dispatch`.
    pub weight_exprs: [Option<String>; 4],
}

/// Resource references classified by whether the binding line is active under
/// the saved toggle state.
#[derive(Debug, Default, Clone)]
pub struct Harvest {
    pub active: HashSet<String>,
    pub inactive: HashSet<String>,
    /// Alternative parts the game really skips: inactive vb0 bindings in a
    /// section where another variant *is* active. A binding that is inactive
    /// only because a system value (`DRAW_TYPE`, …) made the branch
    /// unevaluable stays out of this set, so the preview fails open instead of
    /// losing geometry it cannot reason about.
    pub excluded: HashSet<String>,
    /// Position resource → texture resource bound (or resolved) in the same
    /// section.
    pub textures: HashMap<String, String>,
    /// (mesh resource, texture resource) pairs discovered anywhere the two are
    /// used together — including index-buffer sections that only resolve the
    /// `Resource\ZZMI\Diffuse` indirection. Matched by component core.
    pub links: Vec<(String, String)>,
    /// Index-buffer resource → active `drawindexed` sub-draw ranges as
    /// (count, start). Everything outside them is a variant the saved toggle
    /// state does not draw. Each range carries the colour map bound at that
    /// draw so a section that swaps textures mid-list splits cleanly.
    pub draws: HashMap<String, Vec<DrawRange>>,
    /// Index-buffer resource → the position (`vb0`) it is drawn with. One
    /// section may bind several IB/VB pairs in sequence (skin, then outfit),
    /// so this is captured when each draw is submitted, not from the section
    /// as a whole.
    pub index_position: HashMap<String, String>,
    /// Index-buffer resource → the diffuse texture resolved while that IB was
    /// bound. Split IBs (`Body1A`/`Body1B`) can use different colour maps.
    pub index_texture: HashMap<String, String>,
    /// Index-buffer resource → the normal map resolved while that IB was bound.
    pub index_normal: HashMap<String, String>,
    /// Index-buffer resource → the light map resolved while that IB was bound.
    pub index_lightmap: HashMap<String, String>,
    /// Index-buffer resource → the material map resolved while that IB was bound.
    pub index_materialmap: HashMap<String, String>,
    /// Index-buffer resource → the section that supplied `index_texture`.
    /// A section that also draws another mesh can otherwise leak its diffuse
    /// onto the sibling IB (shader dumps draw several components per section).
    pub index_texture_section: HashMap<String, String>,
    /// Index-buffer resource → `match_first_index`. Sections that share a
    /// first index are alternative resolutions of the same draw; different
    /// values are consecutive slices of one mesh and all belong in the
    /// preview.
    pub index_first: HashMap<String, u32>,
    /// Texture-override section → the resource it supplies (`this = …`,
    /// `Resource\ZZMI\Diffuse`, or `ps-t0`). Texture overrides carry the
    /// component in their section name and often have no mesh binding at all.
    pub named_textures: HashMap<String, String>,
    /// Position resources that appear on a `vb0 =` binding line at all (active
    /// or inactive). A position declared in `[Resource*]` but never bound is a
    /// part the game does not draw (a commented-out/disabled variant), so the
    /// preview must not render it.
    pub bound_positions: HashSet<String>,
    /// Position resources a `vb0` line bound inside a branch the toggle state
    /// *takes*. A merged mod gives every variant the same buffer names in its
    /// own folder (`000_…Position.buf` under `assets/variant_01` and `…/02`),
    /// so `bound_positions` alone cannot tell which of them the game draws now;
    /// the preview picks the active one instead of the first by file order.
    pub active_positions: HashSet<String>,
    /// Index resources that appear on an `ib =` binding line at all. An index
    /// buffer that is only declared is never submitted.
    pub bound_indices: HashSet<String>,
    /// Index resources bound inside an active branch.
    pub active_indices: HashSet<String>,
    /// Buffer a mod's own compute shader fills (`[ResourceXxxPosed]` or
    /// `[PoolZZMS_Out_*]`, no file) → the file-backed resources the shader reads
    /// it from. The draw binds the filled buffer, but only the source can be
    /// decoded, so both name the same geometry.
    pub compute_sources: BTreeMap<String, Vec<String>>,
    /// Real vertex stride (>= 12) inherited by a file-backed compute input from
    /// the posed `RWBuffer` output it fills.
    pub compute_strides: BTreeMap<String, usize>,
    /// Compute-shader morph passes (`rest + delta * weights -> output`) found in
    /// the mod's `[CustomShader*]` sections.
    pub morph_specs: Vec<ComputeMorphSpec>,
    /// Section → the colour a branch the preview cannot evaluate would bind
    /// (`if !$\SlotFix\is_outline_shader && vs != 8940.22`). A dump colours the
    /// game's own mesh that way, and the guess beats a sibling's atlas when a
    /// draw has no deterministic colour.
    pub weak_diffuse: BTreeMap<String, Vec<String>>,
    /// Section → the colour maps its own lines bound. A `hash =` group spreads
    /// its slots over several sections (a dump binds the diffuse in one INI and
    /// the index buffer in another), so this is what [`Harvest::share_hash_colours`]
    /// hands to the sections that draw without one.
    pub section_diffuse: BTreeMap<String, Vec<String>>,
    /// Section → the normal maps its own lines bound.
    pub section_normal: BTreeMap<String, Vec<String>>,
    /// Section → the light maps its own lines bound.
    pub section_lightmap: BTreeMap<String, Vec<String>>,
    /// Section → the material maps its own lines bound.
    pub section_materialmap: BTreeMap<String, Vec<String>>,
    /// Section → the index buffers it bound.
    pub section_indices: BTreeMap<String, Vec<String>>,
    /// Position resource → `(slot, resource)` of the vertex buffers a draw
    /// submitted with it. Dumps name their buffers `b004`/`b005`, so this is the
    /// only link between a position and the texcoord it must be read with.
    pub position_vertices: HashMap<String, Vec<(String, String)>>,
    /// Resources explicitly cleared with `= null` (`ib = null`). The game
    /// unbinds the slot, so a draw after the clear must not inherit the
    /// previous binding.
    pub cleared: HashSet<String>,
    /// Section → its `hash =` value. 3DMigoto merges every override that
    /// shares a hash, so the hash is how a `handling = skip` in one section
    /// suppresses the draw another section binds. `BTreeMap` keeps
    /// `share_hash_colours` deterministic across runs and toggle probes.
    pub section_hashes: BTreeMap<String, String>,
    /// Hash values whose original draw is suppressed (`handling = skip`) for
    /// the current saved toggle state. A conditional skip in a branch the
    /// state does not take is not recorded, so the preview keeps the part.
    pub skipped_hashes: HashSet<String>,
    /// Sections that suppress the original draw but declare no hash (matched
    /// by `match_first_index` alone); tracked separately so the failure mode
    /// stays fail-open when no hash identifies the group.
    pub skipped_sections: HashSet<String>,
    /// Hash values that submit a replacement `drawindexed = auto`: the whole
    /// bound buffer is the draw. S11-style commented draws in a skipped group
    /// have no such line, while Nekomata/Astra/Nicole bind their IB beside one.
    pub auto_draw_hashes: HashSet<String>,
    /// Index-buffer resource → the sections that disable a `drawindexed` for it
    /// with a whole-line comment. A commented draw is the mod's explicit
    /// "this draw is off"; it is only honoured when the section's hash group is
    /// also skipped (see [`Harvest::omits_index_draw`]).
    pub disabled_draw_sections: HashMap<String, BTreeSet<String>>,
}

impl Harvest {
    /// True when the resource sits only in a branch that the saved toggle
    /// state actively excludes.
    pub fn hides(&self, section: &str) -> bool {
        let key = section.to_ascii_lowercase();
        self.excluded.contains(&key) && !self.active.contains(&key)
    }

    pub fn texture_for(&self, position_section: &str) -> Option<&str> {
        self.textures
            .get(&position_section.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// `(slot, resource)` of the vertex buffers a draw submitted beside this
    /// position. The caller picks the texcoord: dumps name their buffers
    /// `b004`/`b005`, so nothing else pairs a position with its UVs.
    pub fn vertices_for_position(&self, position_section: &str) -> &[(String, String)] {
        self.position_vertices
            .get(&position_section.to_ascii_lowercase())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// True when a position binding name denotes `position_section`: the same
    /// buffer, or one the mod's compute shader fills from it (a `…Posed` alias
    /// of `…PosLind`). A draw binds the filled buffer while the geometry lives
    /// in the file, so the two name one position.
    pub fn is_position_alias(&self, bound: &str, position_section: &str) -> bool {
        let bound = bound.to_ascii_lowercase();
        let section = position_section.to_ascii_lowercase();
        if bound == section {
            return true;
        }

        let sources = |name: &str| {
            self.compute_sources
                .get(name)
                .map(Vec::as_slice)
                .unwrap_or(&[])
        };
        sources(&bound).iter().any(|source| source == &section)
            || sources(&section).iter().any(|source| source == &bound)
    }

    pub fn texture_for_index(&self, index_resource: &str) -> Option<&str> {
        self.index_texture
            .get(&index_resource.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn normal_for_index(&self, index_resource: &str) -> Option<&str> {
        self.index_normal
            .get(&index_resource.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn lightmap_for_index(&self, index_resource: &str) -> Option<&str> {
        self.index_lightmap
            .get(&index_resource.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn materialmap_for_index(&self, index_resource: &str) -> Option<&str> {
        self.index_materialmap
            .get(&index_resource.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn position_for_index(&self, index_resource: &str) -> Option<&str> {
        self.index_position
            .get(&index_resource.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// The sub-draw ranges an index buffer is really submitted with, each with
    /// the colour map bound at that draw.
    pub fn draws_for(&self, index_resource: &str) -> Option<&[DrawRange]> {
        self.draws
            .get(&index_resource.to_ascii_lowercase())
            .map(Vec::as_slice)
    }

    /// True when the INI binds at least one vertex buffer. Mods that never bind
    /// `vb0` (pure shader dumps driven by `draw = ...`) have no binding table,
    /// and the loader must not prune their parts.
    pub fn has_position_bindings(&self) -> bool {
        !self.bound_positions.is_empty()
    }

    pub fn has_index_bindings(&self) -> bool {
        !self.bound_indices.is_empty()
    }

    /// True when a position resource, or a sibling naming the same component,
    /// appears on a `vb0` binding line.
    pub fn binds_position(&self, section: &str) -> bool {
        binds_like(&self.bound_positions, section)
    }

    /// True when *this resource* is the one an override binds to a position
    /// slot. `bound_positions` holds the names written on `vb0`-style lines, so
    /// a buffer called `LindBunnyPosed` counts even though its file name never
    /// spells "position" — which is what a rename or a `_Lind` / `_Seed` variant
    /// suffix leaves behind.
    pub fn binds_as_position(&self, resource_section: &str) -> bool {
        // Exact name only: the sibling buffers of one body (its blend, texcoord
        // and index files) share the component core, so a looser comparison
        // would promote all of them to position candidates.
        self.bound_positions
            .iter()
            .any(|bound| bound.eq_ignore_ascii_case(resource_section))
    }

    /// True when this exact resource was bound to a position slot inside a
    /// branch the current toggle state takes.
    pub fn actively_binds_position(&self, resource_section: &str) -> bool {
        self.active_positions
            .iter()
            .any(|bound| bound.eq_ignore_ascii_case(resource_section))
    }

    /// True when an index resource, or a sibling naming the same component,
    /// appears on an `ib` binding line.
    pub fn binds_index(&self, section: &str) -> bool {
        binds_like(&self.bound_indices, section)
    }

    /// True when this section belongs to a hash group whose original draw the
    /// mod suppresses with `handling = skip` for the current toggle state.
    fn skips_original_draw(&self, section: &str) -> bool {
        let key = section.to_ascii_lowercase();
        if self.skipped_sections.contains(&key) {
            return true;
        }
        self.section_hashes
            .get(&key)
            .is_some_and(|hash| self.skipped_hashes.contains(hash))
    }

    /// True when the section's hash group submits a replacement
    /// `drawindexed = auto`, which draws the whole bound buffer.
    fn auto_draws_whole_buffer(&self, section: &str) -> bool {
        self.section_hashes
            .get(&section.to_ascii_lowercase())
            .is_some_and(|hash| self.auto_draw_hashes.contains(hash))
    }

    /// True when a commented-out `drawindexed` for this index buffer is final:
    /// every section that disables a draw for it sits in a hash group whose
    /// original draw the mod suppresses (`handling = skip`) and that submits no
    /// replacement `drawindexed = auto`. The game then draws no geometry here,
    /// so the preview must omit the part instead of falling back to the whole
    /// buffer.
    ///
    /// Fails open: a buffer with no commented draw is never omitted, and a
    /// commented draw in a hash that is not skipped (or that has an `auto`
    /// draw) keeps the whole-buffer fallback because the game still draws it.
    pub fn omits_index_draw(&self, index_resource: &str) -> bool {
        let Some(sections) = self
            .disabled_draw_sections
            .get(&index_resource.to_ascii_lowercase())
        else {
            return false;
        };
        !sections.is_empty()
            && sections.iter().all(|section| {
                self.skips_original_draw(section) && !self.auto_draws_whole_buffer(section)
            })
    }

    /// Merge another INI's harvest: mods may spread their sections over
    /// several files.
    #[cfg(test)]
    pub fn absorb(&mut self, other: Harvest) {
        self.active.extend(other.active);
        self.inactive.extend(other.inactive);
        self.excluded.extend(other.excluded);
        self.textures.extend(other.textures);
        self.links.extend(other.links);
        self.index_position.extend(other.index_position);
        self.index_texture.extend(other.index_texture);
        self.index_normal.extend(other.index_normal);
        self.index_lightmap.extend(other.index_lightmap);
        self.index_materialmap.extend(other.index_materialmap);
        self.index_texture_section
            .extend(other.index_texture_section);
        self.index_first.extend(other.index_first);
        self.named_textures.extend(other.named_textures);
        self.bound_positions.extend(other.bound_positions);
        self.active_positions.extend(other.active_positions);
        self.bound_indices.extend(other.bound_indices);
        self.active_indices.extend(other.active_indices);
        for (name, sources) in other.compute_sources {
            self.compute_sources
                .entry(name)
                .or_default()
                .extend(sources);
        }
        self.compute_strides.extend(other.compute_strides);
        for spec in other.morph_specs {
            if !self.morph_specs.contains(&spec) {
                self.morph_specs.push(spec);
            }
        }
        for (section, list) in other.weak_diffuse {
            self.weak_diffuse.entry(section).or_default().extend(list);
        }
        for (section, list) in other.section_diffuse {
            self.section_diffuse.entry(section).or_default().extend(list);
        }
        for (section, list) in other.section_normal {
            self.section_normal.entry(section).or_default().extend(list);
        }
        for (section, list) in other.section_lightmap {
            self.section_lightmap.entry(section).or_default().extend(list);
        }
        for (section, list) in other.section_materialmap {
            self.section_materialmap
                .entry(section)
                .or_default()
                .extend(list);
        }
        for (section, list) in other.section_indices {
            self.section_indices.entry(section).or_default().extend(list);
        }
        for (position, list) in other.position_vertices {
            self.position_vertices
                .entry(position)
                .or_default()
                .extend(list);
        }
        self.cleared.extend(other.cleared);
        self.section_hashes.extend(other.section_hashes);
        self.skipped_hashes.extend(other.skipped_hashes);
        self.skipped_sections.extend(other.skipped_sections);
        self.auto_draw_hashes.extend(other.auto_draw_hashes);
        for (resource, sections) in other.disabled_draw_sections {
            self.disabled_draw_sections
                .entry(resource)
                .or_default()
                .extend(sections);
        }
        for (resource, ranges) in other.draws {
            let entry = self.draws.entry(resource.clone()).or_default();
            for range in ranges {
                let Some(existing) = entry.iter_mut().find(|existing| {
                    existing.count == range.count
                        && existing.start == range.start
                        && existing.base_vertex == range.base_vertex
                }) else {
                    entry.push(range);
                    continue;
                };
                // A section that `run`s the command list which submits the draw
                // knows the colour map in effect at that draw; the command list
                // walked on its own does not (it binds none). The INIs are
                // folded alphabetically, so the bare record arrives first and
                // must not win: `TextureOverride…` binds the outfit atlas and
                // the same ranges in `CommandList…` carry nothing.
                if existing.texture.is_none() && range.texture.is_some() {
                    existing.texture = range.texture;
                    existing.recolor = range.recolor;
                }
                if existing.normal.is_none() && range.normal.is_some() {
                    existing.normal = range.normal;
                }
                if existing.light_map.is_none() && range.light_map.is_some() {
                    existing.light_map = range.light_map;
                }
                if existing.material_map.is_none() && range.material_map.is_some() {
                    existing.material_map = range.material_map;
                }
            }
        }
    }
}

/// Match a resource against a set of bound names, falling back to component
/// identity so an alias (`ResourceOutfitVB` bound for `ResourceOutfitPosition`)
/// still counts as bound. Fail open whenever an unparseable name is involved so
/// the preview never drops a part it cannot reason about.
pub(super) fn binds_like(bound: &HashSet<String>, section: &str) -> bool {
    let key = section.to_ascii_lowercase();
    if bound.contains(&key) {
        return true;
    }

    let core = resources::component_core(section);
    if core.is_empty() {
        return true;
    }

    for candidate in bound {
        if candidate == &key {
            return true;
        }
        let other = resources::component_core(candidate);
        if other.is_empty() || resources::cores_match(&other, &core) {
            return true;
        }
    }

    false
}


mod config;
mod discover;
mod eval;
mod harvest;
#[cfg(test)]
mod tests;

pub use config::*;
pub use discover::*;
pub use eval::*;
pub use harvest::*;
