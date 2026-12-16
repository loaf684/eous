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
use crate::mesh_loader::resources;

/// Sentinel setting pushed for a whole-line commented `drawindexed` (for
/// example `; drawindexed = 9123, 0, 0`). `walk` records it against the index
/// buffer bound at that point without treating it as a submitted draw.
const DISABLED_DRAW_MARKER: &str = "__disabled_drawindexed__";

/// Saved variable values for one mod, keyed by the lower-cased variable name.
#[derive(Debug, Default, Clone)]
pub struct ToggleState {
    values: HashMap<String, String>,
    /// True when at least one value actually came from `d3dx_user.ini`.
    pub from_user_config: bool,
}

impl ToggleState {
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn insert(&mut self, name: String, value: String) {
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
    /// Modding Studio recolour pass the draw runs over that colour map, as the
    /// 32-hex id of its `CommandListMSColor_<id>`. The mod applies the transform
    /// to the texture before the game shades it, so a part that carries one is
    /// painted with the recoloured texel, not the file's own colours.
    pub recolor: Option<String>,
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
    /// Section → the colour a branch the preview cannot evaluate would bind
    /// (`if !$\SlotFix\is_outline_shader && vs != 8940.22`). A dump colours the
    /// game's own mesh that way, and the guess beats a sibling's atlas when a
    /// draw has no deterministic colour.
    pub weak_diffuse: HashMap<String, Vec<String>>,
    /// Section → the colour maps its own lines bound. A `hash =` group spreads
    /// its slots over several sections (a dump binds the diffuse in one INI and
    /// the index buffer in another), so this is what [`Harvest::share_hash_colours`]
    /// hands to the sections that draw without one.
    pub section_diffuse: HashMap<String, Vec<String>>,
    /// Section → the normal maps its own lines bound.
    pub section_normal: HashMap<String, Vec<String>>,
    /// Section → the index buffers it bound.
    pub section_indices: HashMap<String, Vec<String>>,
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
    /// suppresses the draw another section binds.
    pub section_hashes: HashMap<String, String>,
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
        for (section, list) in other.weak_diffuse {
            self.weak_diffuse.entry(section).or_default().extend(list);
        }
        for (section, list) in other.section_diffuse {
            self.section_diffuse.entry(section).or_default().extend(list);
        }
        for (section, list) in other.section_normal {
            self.section_normal.entry(section).or_default().extend(list);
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
            }
        }
    }
}

/// Match a resource against a set of bound names, falling back to component
/// identity so an alias (`ResourceOutfitVB` bound for `ResourceOutfitPosition`)
/// still counts as bound. Fail open whenever an unparseable name is involved so
/// the preview never drops a part it cannot reason about.
fn binds_like(bound: &HashSet<String>, section: &str) -> bool {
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

/// Look for `d3dx_user.ini` next to `d3dx.ini` (the loader/importer directory).
/// `dirs` is ordered: mod folder, Mods folder, its parent (the loader root).
pub fn read_toggle_state(
    dirs: &[PathBuf],
    folder_name: &str,
    namespaces: &[String],
) -> ToggleState {
    let mut state = ToggleState::default();
    let folder = folder_name.trim().to_ascii_lowercase();
    let folder_underscored = folder.replace(' ', "_");
    let folder_hyphened = folder.replace(' ', "-");
    let namespaces: Vec<String> = namespaces
        .iter()
        .map(|namespace| namespace.trim().replace('/', "\\").trim_matches('\\').to_ascii_lowercase())
        .filter(|namespace| !namespace.is_empty())
        .collect();

    let paths: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|dir| ["d3dx_user.ini", "3DUser.ini"].map(|name| dir.join(name)))
        .collect();

    for path in paths {
        if !path.is_file() {
            continue;
        }

        let Ok((content, _)) = text::read(&path) else {
            continue;
        };

        for line in content.lines() {
            let Some((lhs, value)) = split_assignment(line) else {
                continue;
            };
            if !lhs.starts_with('$') {
                continue;
            }

            let normalized = lhs.replace('/', "\\").to_ascii_lowercase();
            let Some(name) = normalized.rsplit('\\').next() else {
                continue;
            };
            let name = name.trim().to_string();
            if name.is_empty() {
                continue;
            }

            let value = value.trim().trim_matches('"').to_string();

            // Only values whose namespace names this mod's folder are ours.
            // Matching by variable name alone would pick up another mod's
            // state, so a renamed folder simply means "no saved state".
            if namespaces
                .iter()
                .any(|namespace| normalized.starts_with(&format!("$\\{namespace}\\")))
                || (!folder.is_empty()
                    && (normalized.contains(&folder)
                        || normalized.contains(&folder_underscored)
                        || normalized.contains(&folder_hyphened)))
            {
                state.insert(name, value);
                state.from_user_config = true;
            }
        }
    }

    state
}

/// The `namespace = …` an INI declares, if any.
///
/// 3DMigoto keys a persisted variable under this name *instead of* the mod's
/// deployed path, so a mod that ships one (an author's absolute path such as
/// `C:\Drive\MIHOYO\Mods\_BBB Project_by_LHQ70\Robin_Tsukuyomi`) only reads
/// values the app wrote when the app uses the same name.
pub fn namespace_of(lines: &[IniLine]) -> Option<String> {
    for line in lines {
        let text = strip_comment(&line.text);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        // The declaration is a file-level setting, before any section.
        if trimmed.starts_with('[') {
            return None;
        }
        let Some((key, value)) = split_assignment(trimmed) else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("namespace") {
            let value = value.trim().trim_matches('"').trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Extract a `$variable` declared in `[Constants]`, supporting both initialized
/// (`global persist $var = 0`) and bare (`global persist $var`) declarations.
fn parse_constant_declaration(line: &str) -> Option<(String, Option<String>)> {
    let text = strip_comment(line);
    if text.is_empty() {
        return None;
    }
    if let Some((lhs, value)) = split_assignment(text) {
        if !lhs.contains('$') {
            return None;
        }
        let name = normalize_var_name(lhs);
        if name.is_empty() {
            return None;
        }
        let val = value.trim().trim_matches('"').to_string();
        return Some((name, (!val.is_empty()).then_some(val)));
    }
    if !text.contains('$') {
        return None;
    }
    let name = normalize_var_name(text);
    let clean: String = name
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if clean.is_empty() {
        None
    } else {
        Some((clean, None))
    }
}

/// True when this INI declares `$name` in a `[Constants]` block, i.e. it is the
/// file whose namespace the loader persists the variable under.
pub fn declares_constant(lines: &[IniLine], name: &str) -> bool {
    let wanted = normalize_var_name(name);
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("constants") {
            continue;
        }
        for index in section.header + 1..section.end {
            if let Some((variable, _)) = parse_constant_declaration(&lines[index].text) {
                if variable == wanted {
                    return true;
                }
            }
        }
    }
    false
}

/// Every `$variable` a `[Constants]` block declares, lower-cased and without
/// the `$`. This is the set the mod currently declares as persisted state, so a
/// stored value whose name is no longer in it may not be applied.
pub fn declared_constants(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("constants") {
            continue;
        }
        for index in section.header + 1..section.end {
            if let Some((name, _)) = parse_constant_declaration(&lines[index].text) {
                names.insert(name);
            }
        }
    }
    names
}

/// The key 3DMigoto writes a persisted variable under: the loader's `\mods`
/// prefix, the mod folder, the INI that declares it, then the variable.
/// `$\mods\sunna\resources\sunna.ini\jacket = 1`
pub fn user_config_key(
    folder: &str,
    ini_relative: &str,
    namespace: Option<&str>,
    variable: &str,
) -> String {
    let variable = variable.trim().trim_start_matches('$').to_ascii_lowercase();
    // An explicit namespace replaces the deployed path entirely: the loader
    // writes `$\<namespace>\<variable>` and nothing else.
    if let Some(namespace) = namespace.map(str::trim).filter(|name| !name.is_empty()) {
        let namespace = namespace
            .replace('/', "\\")
            .trim_matches('\\')
            .to_ascii_lowercase();
        return format!("$\\{namespace}\\{variable}");
    }
    let folder = folder.trim().to_ascii_lowercase().replace('/', "\\");
    let ini = ini_relative.trim().to_ascii_lowercase().replace('/', "\\");
    format!("$\\mods\\{folder}\\{ini}\\{variable}")
}

/// Set one persisted value in the loader's user-ini text, adding the line under
/// `[Constants]` when it is not there yet. Returns `None` when nothing changed,
/// so a save with no effective change does not rewrite the file.
pub fn write_user_value(content: &str, key: &str, value: &str) -> Option<String> {
    let wanted = key.to_ascii_lowercase();
    // 3DMigoto writes CRLF. Rebuild with whatever the file already uses so a
    // save never rewrites 872 line endings just to change one value.
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let mut replaced = false;

    for line in &mut lines {
        let Some((lhs, _)) = split_assignment(line) else {
            continue;
        };
        if lhs.trim().to_ascii_lowercase() == wanted {
            let next = format!("{key} = {value}");
            if line.trim() == next {
                return None;
            }
            *line = next;
            replaced = true;
            break;
        }
    }

    if !replaced {
        let entry = format!("{key} = {value}");
        match lines
            .iter()
            .position(|line| line.trim().eq_ignore_ascii_case("[constants]"))
        {
            Some(header) => lines.insert(header + 1, entry),
            None => {
                if !lines.is_empty() && !lines.last().is_some_and(|line| line.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push("[Constants]".to_string());
                lines.push(entry);
            }
        }
    }

    let mut out = lines.join(newline);
    if content.ends_with('\n') {
        out.push_str(newline);
    }
    Some(out)
}

/// `[Constants]` declarations: variables and their in-game default values.
/// Bare `global persist $var` declarations default to `"0"` just as 3DMigoto
/// initializes them.
pub fn collect_defaults(lines: &[IniLine], state: &mut ToggleState) {
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("constants") {
            continue;
        }

        for index in section.header + 1..section.end {
            let Some((name, value)) = parse_constant_declaration(&lines[index].text) else {
                continue;
            };

            if state.value(&name).is_none() {
                state.insert(name, value.unwrap_or_else(|| "0".to_string()));
            }
        }
    }
}

/// Discover `$active*` presence flags that `[TextureOverride*]` sections set to
/// `1` while the character is on screen (`$active0 = 1`, `$active1 = 1`,
/// `$is_active = 1`) and `[Present]` clears with `post $active0 = 0`. Seeding
/// them to `"1"` lets `[Present]` and `[TextureOverride*]` branches guarded by
/// `$active0 == 1` evaluate accurately in the preview.
pub fn collect_active_flags(lines: &[IniLine]) -> BTreeSet<String> {
    let mut flags = BTreeSet::new();
    for section in parser::sections(lines) {
        let lower = section.name.to_ascii_lowercase();
        if !lower.starts_with("textureoverride") && !lower.starts_with("shaderoverride") {
            continue;
        }
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            let Some((lhs, rhs)) = split_assignment(text) else {
                continue;
            };
            let lhs = lhs.trim();
            if !lhs.starts_with('$') {
                continue;
            }
            let name = normalize_var_name(lhs);
            let val = rhs.trim();
            if (val == "1" || val == "1.0")
                && (name == "active"
                    || name.starts_with("active")
                    || name.ends_with("active")
                    || name.contains("_active"))
            {
                flags.insert(name);
            }
        }
    }
    flags
}

/// Replay the plain assignments in `[Present]`.
///
/// 3DMigoto runs `[Present]` once per frame, and menu-driven mods use it to
/// derive the toggles that guard their `drawindexed` lines (`$yifu0`, `$hair1`,
/// `$shenti0`, …) from persistent selector variables (`$yifu`, `$hair`). Those
/// derived values are never written to `d3dx_user.ini`, so without this replay
/// they stay at their `[Constants]` default of `0` and the preview draws only
/// the always-on props instead of the outfit the game shows.
///
/// Only assignments that can be evaluated exactly are applied: a literal, or a
/// copy of another variable, inside the branch that is active under the current
/// state. Time-, cursor- and input-dependent expressions (and arithmetic) are
/// skipped so the preview stays a deterministic snapshot.
pub fn apply_present_assignments(lines: &[IniLine], state: &mut ToggleState) {
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("present") {
            continue;
        }

        let mut frames: Vec<Frame> = Vec::new();

        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            if text.is_empty() {
                continue;
            }

            let (word, rest) = split_word(text);
            match word.to_ascii_lowercase().as_str() {
                "if" => {
                    let taken = evaluate(rest, state).unwrap_or(false);
                    frames.push(Frame {
                        any_taken: taken,
                        active: taken,
                        unknown: false,
                    });
                    continue;
                }
                "elif" => {
                    if let Some(frame) = frames.last_mut() {
                        let taken = !frame.any_taken && evaluate(rest, state).unwrap_or(false);
                        frame.active = taken;
                        frame.any_taken |= taken;
                        frame.unknown = false;
                    }
                    continue;
                }
                "else" => {
                    // `else if $swapvar == 2` is an `elif` in disguise.
                    let condition = {
                        let trimmed =
                            rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                        trimmed
                            .strip_prefix("if")
                            .map(|condition| condition.trim_start())
                    };
                    if let Some(frame) = frames.last_mut() {
                        let taken = !frame.any_taken
                            && match condition {
                                Some(condition) => evaluate(condition, state).unwrap_or(false),
                                None => true,
                            };
                        frame.active = taken;
                        frame.any_taken |= taken;
                    }
                    continue;
                }
                "endif" => {
                    frames.pop();
                    continue;
                }
                _ => {}
            }

            if frames.iter().any(|frame| !frame.active) {
                continue;
            }

            let Some((lhs, value)) = split_assignment(text) else {
                continue;
            };
            let lhs = lhs.trim();
            if !lhs.starts_with('$') {
                // `post $active = 0` and other deferred writes are not part of
                // the state while the frame is being drawn.
                continue;
            }

            let name = normalize_var_name(lhs);
            if name.is_empty() {
                continue;
            }
            let Some(value) = simple_assignment_value(value, state) else {
                continue;
            };
            state.insert(name, value);
        }
    }
}

/// Evaluate the right-hand side of a `[Present]` assignment when it is a
/// literal or a copy of another variable. Returns `None` for values that need a
/// numeric expression parser (`$initFrame + 1`, `time - $ts`, …): guessing them
/// would make the preview less accurate, not more.
fn lookup_var<'a>(
    name: &str,
    state: &'a ToggleState,
    locals: Option<&'a HashMap<String, String>>,
) -> Option<&'a str> {
    locals
        .and_then(|map| map.get(name).map(String::as_str))
        .or_else(|| state.value(name))
}

fn normalize_var_name(raw: &str) -> String {
    raw.rsplit('$')
        .next()
        .unwrap_or(raw)
        .rsplit('\\')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn simple_assignment_value(value: &str, state: &ToggleState) -> Option<String> {
    simple_assignment_value_with(value, state, None)
}

fn simple_assignment_value_with(
    value: &str,
    state: &ToggleState,
    locals: Option<&HashMap<String, String>>,
) -> Option<String> {
    let value = value.trim();

    if let Some(rest) = value.strip_prefix('$') {
        let name = normalize_var_name(rest);
        return lookup_var(&name, state, locals).map(str::to_string);
    }

    if value.parse::<f64>().is_ok() {
        return Some(value.to_string());
    }

    let quoted = (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
        || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2);
    if quoted {
        return Some(value[1..value.len() - 1].to_string());
    }

    None
}

/// Walk every section's command list, follow `run = CommandList…` calls, and
/// record, with the saved values, which resources are used, which alternatives
/// are excluded, what texture each mesh component resolves to, and which
/// sub-draw ranges of an index buffer the game actually submits.
/// One INI's sections and their stripped settings: everything a harvest needs
/// that does not depend on the toggle state.
///
/// Splitting the file up costs a comment strip and an allocation per line, and
/// the preview re-harvests a file once per candidate value - hundreds of times
/// for a mod with many selectors. Preparing once and harvesting from that turns
/// the repeat cost from tens of seconds into milliseconds.
pub struct HarvestSource {
    sections: BTreeMap<String, Vec<String>>,
    /// Top-level sections that transitively contain at least one harvest-relevant
    /// binding, draw, hash, or handling rule. Pure slider/HUD/math command
    /// lists stay in `sections` for `run = …` calls without being walked at top
    /// level on every toggle probe.
    render_sections: Vec<String>,
    /// Precomputed compute-shader resource lineage (independent of toggle state).
    compute_sources: BTreeMap<String, Vec<String>>,
}

/// True when `key` (already lower-cased) binds an importer-scoped slot
/// (`Resource\ZZMI\Diffuse`, `Resource\GIMI\Diffuse`, `Resource\WWMI\D`,
/// `Resource\ZZMI\NormalMap`, ...).
fn importer_slot<'a>(key: &'a str) -> Option<&'a str> {
    let rest = key
        .strip_prefix("resource\\")
        .or_else(|| key.strip_prefix("resource/"))?;
    let (namespace, slot) = rest.split_once(['\\', '/'])?;
    (!namespace.trim().is_empty()).then_some(slot.trim())
}

fn is_importer_diffuse_slot(key: &str) -> bool {
    importer_slot(key).is_some_and(|slot| matches!(slot, "diffuse" | "d" | "albedo" | "basecolor"))
}

fn is_importer_normal_slot(key: &str) -> bool {
    importer_slot(key).is_some_and(|slot| matches!(slot, "normalmap" | "normal" | "nrm" | "n"))
}

/// True when a section draws a 2D screen-space UI overlay (`o0 = set_viewport bb`,
/// `draw = 4, 0`, `topology = triangle_strip` with no mesh/override bindings).
/// These are in-game toggle panels/help menus (like `k/1.ini` `[CustomShaderDraw]`),
/// never 3D character geometry, and must not pollute the harvest or leak UI flags
/// into preview toggles.
fn is_2d_overlay_section(name: &str, settings: &[String]) -> bool {
    if name == "present" {
        return true;
    }
    if !name.starts_with("customshader") {
        return false;
    }
    let mut has_viewport_bb = false;
    let mut has_quad_draw = false;
    let mut has_mesh_binding = false;
    for line in settings {
        let lower = line.to_ascii_lowercase();
        if lower.contains("set_viewport") && lower.contains("bb") {
            has_viewport_bb = true;
        }
        if lower.starts_with("draw") && !lower.starts_with("drawindexed") {
            if let Some((_, rhs)) = split_assignment(&lower) {
                let first = rhs.split(',').next().unwrap_or("").trim();
                if first == "4" || first == "3" || first == "6" {
                    has_quad_draw = true;
                }
            }
        }
        if let Some((key, _)) = split_assignment(&lower) {
            let key = key.trim();
            if matches!(key, "vb0" | "ib" | "hash") {
                has_mesh_binding = true;
            }
        }
    }
    !has_mesh_binding && (has_viewport_bb || has_quad_draw)
}

fn line_has_render_effect(text: &str) -> bool {
    let (word, _) = split_word(text);
    let lower = word.to_ascii_lowercase();
    if lower == DISABLED_DRAW_MARKER.to_ascii_lowercase() || lower == "drawindexed" {
        return true;
    }

    let Some((key, _)) = split_assignment(text) else {
        return false;
    };
    let key = key.trim().to_ascii_lowercase();
    matches!(key.as_str(), "hash" | "handling" | "this")
        || is_importer_diffuse_slot(&key)
        || is_importer_normal_slot(&key)
        || slot_kind(&key).is_some()
}

fn find_render_sections(sections: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut direct: HashSet<&str> = HashSet::new();
    let mut callers: HashMap<&str, Vec<&str>> = HashMap::new();
    let overlay: HashSet<&str> = sections
        .iter()
        .filter(|(name, settings)| is_2d_overlay_section(name, settings))
        .map(|(name, _)| name.as_str())
        .collect();

    for (name, settings) in sections {
        if overlay.contains(name.as_str()) {
            continue;
        }
        for text in settings {
            if line_has_render_effect(text) {
                direct.insert(name.as_str());
            }
            let (word, rest) = split_word(text);
            if word.eq_ignore_ascii_case("run") {
                let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                if let Some(target) = command_list_name(rest) {
                    if let Some((callee, _)) = sections.get_key_value(&target) {
                        if !overlay.contains(callee.as_str()) {
                            callers.entry(callee.as_str()).or_default().push(name.as_str());
                        }
                    }
                }
            }
        }
    }

    // Propagate backwards along `run = …` edges so any section that can reach a
    // render line is kept, while pure math/HUD command lists and `[Present]` /
    // 2D UI overlay shaders are skipped.
    let mut reaches_render: HashSet<&str> = direct.iter().copied().collect();
    let mut stack: Vec<&str> = direct.into_iter().collect();
    while let Some(node) = stack.pop() {
        if let Some(parents) = callers.get(node) {
            for &parent in parents {
                if !overlay.contains(parent) && reaches_render.insert(parent) {
                    stack.push(parent);
                }
            }
        }
    }

    sections
        .keys()
        .filter(|lower| {
            !lower.starts_with("resource")
                && !lower.starts_with("pool")
                && !lower.starts_with("key")
                && *lower != "constants"
                && !overlay.contains(lower.as_str())
                && reaches_render.contains(lower.as_str())
        })
        .cloned()
        .collect()
}

/// Split a file into the sections a harvest walks, once.
#[cfg(test)]
pub fn prepare(lines: &[IniLine]) -> HarvestSource {
    prepare_many(std::slice::from_ref(&lines))
}

/// Split multiple INI files of one mod into a merged [`HarvestSource`] so
/// cross-INI `run = CommandList…` calls and cross-INI compute-shader pipelines
/// resolve cleanly across files.
pub fn prepare_many(files: &[&[IniLine]]) -> HarvestSource {
    // Every section's stripped setting lines, indexed by lower-cased name, so
    // `run` calls resolve no matter the file order. A BTreeMap keeps the
    // evaluation order deterministic.
    let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for lines in files {
        for section in parser::sections(lines) {
            let lower = section.name.to_ascii_lowercase();
            let mut settings: Vec<String> = Vec::new();
            for index in section.header + 1..section.end {
                let raw = &lines[index].text;
                // `strip_comment` removes `;` and `；` comments but not `#`, so
                // test the raw line first: a whole-line commented draw must reach
                // the walker as a marker rather than being dropped or misparsed.
                if is_disabled_drawindexed(raw) {
                    settings.push(DISABLED_DRAW_MARKER.to_string());
                    continue;
                }
                let text = strip_comment(raw);
                if !text.is_empty() {
                    settings.push(text.to_string());
                }
            }
            sections.entry(lower).or_default().extend(settings);
        }
    }

    let render_sections = find_render_sections(&sections);
    let compute_sources = compute_written_sources(&sections);

    HarvestSource {
        sections,
        render_sections,
        compute_sources,
    }
}

/// Harvest one prepared file under a toggle state.
pub fn harvest_with(source: &HarvestSource, state: &ToggleState) -> Harvest {
    let sections = &source.sections;
    let mut out = Harvest::default();

    // The sections that drive mesh draws. Resource declarations, hotkeys,
    // constants and pure math/HUD command lists never bind meshes or textures.
    for lower in &source.render_sections {
        let Some(settings) = sections.get(lower) else {
            continue;
        };

        let mut run = SectionRun {
            section: lower.clone(),
            ..SectionRun::default()
        };
        let mut visited = HashSet::new();
        let mut locals = HashMap::new();
        walk(
            settings,
            state,
            &mut locals,
            sections,
            true,
            &mut visited,
            0,
            &mut run,
            &mut out,
        );
        fold(&run, &mut out);
    }

    // A draw can bind a buffer the mod's own compute shader fills:
    // `[ResourceLindBunnyPosed]` has no file, and `[CommandListLindBunnyCSPose]`
    // writes it (`cs-u0 = copy ResourceLindBunnyPosed`) from a file-backed input
    // (`cs-t1 = copy ResourceLindBunnyPosLind`). Only that input can be decoded,
    // so it counts as bound wherever the filled buffer does.
    // 3DMigoto merges every override that shares a `hash =`: a dump rebinds each
    // slot in its own section (the mesh INI's `…BodyA` binds the colour map, the
    // same-named section in the sibling INI binds the index buffer), and the game
    // calls them as one override. Hand a group's colour map to the sections that
    // draw its mesh without binding one themselves.
    out.share_hash_colours();

    out.compute_sources = source.compute_sources.clone();
    for (name, sources) in &out.compute_sources {
        if out.bound_positions.contains(name) {
            out.bound_positions.extend(sources.iter().cloned());
        }
        if out.active_positions.contains(name) {
            out.active_positions.extend(sources.iter().cloned());
        }
    }

    out
}

/// Harvest a file under a toggle state, preparing it on the way (the entry point
/// for callers that read a file once).
#[cfg(test)]
pub fn harvest(lines: &[IniLine], state: &ToggleState) -> Harvest {
    harvest_with(&prepare(lines), state)
}

impl Harvest {
    /// Hand each `hash =` group's colour maps to the draws of that group which
    /// bind none. The group is 3DMigoto's unit of override —
    /// `[TextureOverride…BodyA]` in the mesh INI carries `Resource\ZZMI\Diffuse`
    /// while the same-named section in the sibling INI carries `ib = …BodyAIB` —
    /// and without this the part renders with the neutral material. Call it once
    /// the whole mod is harvested: the slots are spread over its INI files.
    pub fn share_hash_colours(&mut self) {
    let mut shared: HashMap<String, String> = HashMap::new();
    for (section, hash) in &self.section_hashes {
        let Some(resources) = self.section_diffuse.get(section) else {
            continue;
        };
        // The *last* colour the group binds is the one in effect for the draws
        // the mod submits after its material swaps: a dump binds the outfit's
        // atlas after the captured predecessors, and the first binding would
        // paint the mesh with the wrong sheet.
        let Some(resource) = resources.last() else {
            continue;
        };
        let entry = shared.entry(hash.clone()).or_default();
        *entry = resource.clone();
    }
    if shared.is_empty() {
        return;
    }

    // A colour the mod binds in a branch the preview cannot evaluate is a better
    // guess than a sibling section's atlas: it is the mod's own answer for these
    // draws (`Resource119` = the captured original texture).
    let mut guessed: HashMap<String, String> = HashMap::new();
    for (section, resources) in &self.weak_diffuse {
        let Some(hash) = self.section_hashes.get(section) else {
            continue;
        };
        let Some(resource) = resources.first() else {
            continue;
        };
        guessed
            .entry(hash.clone())
            .or_insert_with(|| resource.clone());
    }

    // Every index buffer of the group draws with the group's colour, however the
    // slots were spread over the INIs: a dump binds the diffuse in the mesh INI
    // and the index buffer in a sibling one, and their sections even share a
    // name, so the per-section maps cannot tell them apart.
    let mut by_index: Vec<(String, String)> = Vec::new();
    for (section, indices) in &self.section_indices {
        let Some(hash) = self.section_hashes.get(section) else {
            continue;
        };
        for index in indices {
            by_index.push((index.clone(), hash.clone()));
        }
    }

    for (index, hash) in by_index {
        // The guess from an unevaluable branch wins here: it is the colour the
        // mod's own line names for these draws (`Resource119`, the game's
        // captured atlas). A deterministic sibling binding is only the fallback
        // — an outfit atlas painted over the game's mesh samples the wrong
        // sheet, which reads as holes and smears.
        let Some(resource) = guessed.get(&hash).or_else(|| shared.get(&hash)) else {
            continue;
        };
        let resource = resource.clone();

        self.index_texture
            .entry(index.clone())
            .or_insert_with(|| resource.clone());
        if let Some(ranges) = self.draws.get_mut(&index) {
            for range in ranges.iter_mut() {
                if range.texture.is_none() {
                    range.texture = Some(resource.clone());
                }
            }
        }
    }

    let updates: Vec<(String, String)> = self
        .section_hashes
        .iter()
        .filter(|(section, _)| !self.section_diffuse.contains_key(*section))
        .filter_map(|(section, hash)| {
            shared
                .get(hash)
                .map(|resource| (section.clone(), resource.clone()))
        })
        .collect();

    for (section, resource) in updates {
        self.section_diffuse
            .entry(section.clone())
            .or_default()
            .push(resource.clone());
        self.textures
            .entry(section.clone())
            .or_insert_with(|| resource.clone());

        for index in self.section_indices.get(&section).cloned().unwrap_or_default() {
            self.index_texture
                .entry(index.clone())
                .or_insert_with(|| resource.clone());
            if let Some(ranges) = self.draws.get_mut(&index) {
                for range in ranges.iter_mut() {
                    if range.texture.is_none() {
                        range.texture = Some(resource.clone());
                    }
                }
            }
        }
    }

    // Share normal maps across a `hash =` group the same way colour maps share,
    // so split overrides (mesh INI binds IB, sibling INI binds `NormalMap`) keep
    // their relief.
    let mut shared_normals: HashMap<String, String> = HashMap::new();
    for (section, hash) in &self.section_hashes {
        if let Some(resource) = self.section_normal.get(section).and_then(|list| list.last()) {
            shared_normals.insert(hash.clone(), resource.clone());
        }
    }
    if !shared_normals.is_empty() {
        for (section, indices) in &self.section_indices {
            let Some(hash) = self.section_hashes.get(section) else {
                continue;
            };
            let Some(normal) = shared_normals.get(hash) else {
                continue;
            };
            for index in indices {
                self.index_normal
                    .entry(index.clone())
                    .or_insert_with(|| normal.clone());
                if let Some(ranges) = self.draws.get_mut(index) {
                    for range in ranges.iter_mut() {
                        if range.normal.is_none() {
                            range.normal = Some(normal.clone());
                        }
                    }
                }
            }
        }
    }
}
}

/// Buffers a mod's own compute shader fills (`[Resource*Posed]`, `[Pool*Out*]`),
/// mapped to the file-backed position resources the shader reads them from.
///
/// Handles both `= copy Resource...` (pose/morph shaders) and `= ref Pool...[$idx]`
/// (ZZMS MergedSkeleton compute skinners like `Lindverne Lunabelle 1.0`, WWMI
/// shapekey/skin compute shaders, etc.). When a shader reads both a Position
/// buffer and a Blend buffer, only the position buffer(s) are recorded so Blend
/// files are never misclassified as positions.
fn compute_written_sources(
    sections: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, Vec<String>> {
    let file_backed = |name: &str| {
        sections
            .get(name)
            .map(|settings| settings.iter().any(|line| is_setting(line, "filename")))
            .unwrap_or(false)
    };
    let looks_like_position_file = |name: &str| {
        let lower_name = name.to_ascii_lowercase();
        if lower_name.contains("blend") || lower_name.contains("texcoord") || lower_name.contains("index") {
            return false;
        }
        if lower_name.contains("position") || lower_name.contains("pos") {
            return true;
        }
        sections
            .get(name)
            .is_some_and(|settings| {
                settings.iter().any(|line| {
                    if let Some((k, v)) = split_assignment(line) {
                        if k.trim().eq_ignore_ascii_case("filename") {
                            let vl = v.to_ascii_lowercase();
                            return vl.contains("position") || vl.contains("pos");
                        }
                    }
                    false
                })
            })
    };

    let mut aliases: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, _) in sections {
        // Only a resource or pool with no file of its own is filled by a shader.
        let is_buffer_section = name.starts_with("resource") || name.starts_with("pool");
        if !is_buffer_section || file_backed(name) {
            continue;
        }

        let mut sources: Vec<String> = Vec::new();
        for (writer, settings) in sections {
            if writer == name {
                continue;
            }
            let allocates = settings
                .iter()
                .any(|line| compute_ref_or_copy_target(line).as_deref() == Some(name.as_str()));
            if !allocates {
                continue;
            }
            let writer_inputs: Vec<String> = settings
                .iter()
                .filter_map(|line| compute_ref_or_copy_target(line))
                .filter(|source| source != name && file_backed(source))
                .collect();
            let pos_inputs: Vec<String> = writer_inputs
                .iter()
                .filter(|source| looks_like_position_file(source))
                .cloned()
                .collect();
            if !pos_inputs.is_empty() {
                sources.extend(pos_inputs);
            } else {
                sources.extend(writer_inputs);
            }
        }

        sources.sort();
        sources.dedup();
        if !sources.is_empty() {
            aliases.insert(name.clone(), sources);
        }
    }

    aliases
}

/// The resource or pool a `… = copy <target>` or `… = ref <target>[$idx]` line
/// references, lower-cased and with any `[...]` pool subscript stripped.
fn compute_ref_or_copy_target(line: &str) -> Option<String> {
    let (_, rhs) = split_assignment(line)?;
    let (word, rest) = split_word(rhs);
    if !word.eq_ignore_ascii_case("copy") && !word.eq_ignore_ascii_case("ref") {
        return None;
    }

    let raw = rest.split_whitespace().next()?;
    let stripped = strip_pool_subscript(raw).to_ascii_lowercase();
    if stripped.is_empty() || stripped == "null" {
        None
    } else {
        Some(stripped)
    }
}

/// Strip a trailing 3DMigoto pool subscript (`PoolZZMS_Out[$o0]` → `PoolZZMS_Out`).
fn strip_pool_subscript(token: &str) -> &str {
    match token.find('[') {
        Some(index) => token[..index].trim(),
        None => token.trim(),
    }
}

/// True when the line is the setting `name` (`filename = …`).
fn is_setting(line: &str, name: &str) -> bool {
    let (word, _) = split_word(line);
    word.eq_ignore_ascii_case(name)
}

#[derive(Debug, Default)]
struct SectionRun {
    /// (slot key, resource name, active) for every vb/ib/texture binding.
    mesh: Vec<(String, String, bool)>,
    /// `Resource\<IMPORTER>\Diffuse` targets resolved through `run` chains.
    diffuse: Vec<String>,
    /// `Resource\<IMPORTER>\NormalMap` or normal-role `ps-t*` targets.
    normal: Vec<String>,
    /// One active `drawindexed` line with the buffers/textures bound at that
    /// moment. Ranges must never be attributed to a different IB than the one
    /// the section had bound when it submitted the draw.
    draws: Vec<Draw>,
    /// Index buffers that had *any* `drawindexed` line, including lines inside
    /// branches the toggle state does not take. An IB in this set with no
    /// active ranges is a part the game submits no geometry for; it must not
    /// fall back to drawing the whole buffer.
    drawn_ibs: std::collections::BTreeSet<String>,
    /// Fileless backup resources that captured a live game slot earlier in this
    /// section (`ResourceZZMS_GameVb0 = ref vb0`). Rebinding them at the end of
    /// the section restores the game's original buffer and must NOT overwrite
    /// the mod's real `vb0` binding.
    saved_slot_backups: HashSet<String>,
    current_ib: Option<String>,
    current_position: Option<String>,
    /// `(slot, resource)` of the `vb1`–`vb7` bindings currently in effect.
    current_vertices: Vec<(String, String)>,
    current_diffuse: Option<String>,
    current_normal: Option<String>,
    /// Diffuse bound inside a branch whose condition the preview cannot
    /// evaluate: the game may take it, so it is used when no deterministic
    /// binding colours the draw (a dump captures the game's own atlas that way).
    weak_diffuse: Option<String>,
    current_ps0: Option<String>,
    /// (slot, resource) of the last active colour binding on a slot other than
    /// `ps-t0` — in ZZZ that is `ps-t3`, in GIMI/SRMI ORFix that is `ps-t1`.
    current_color: Option<(String, String)>,
    /// Modding Studio recolour pass currently in effect: the id of the last
    /// `run = CommandListMSColor_<id>` reached. Binding the next diffuse starts a
    /// new material, so the recolor is cleared there and a draw only carries the
    /// pass its own object ran (Dress, Dress2 and Heels share one atlas but are
    /// recoloured by different command lists).
    current_recolor: Option<String>,
    /// True when the last index binding was `ib = null`, so a draw submitted
    /// before a new index is bound draws nothing of ours.
    ib_cleared: bool,
    match_first: u32,
    section: String,
    /// `hash =` of this section, lower-cased. Groups every override 3DMigoto
    /// merges for one draw.
    hash: Option<String>,
    /// An active `handling = skip`: the game's original draw is suppressed.
    skip_original: bool,
    /// An active `drawindexed = auto`: the whole bound buffer is redrawn in
    /// place of the suppressed original.
    auto_draw: bool,
    /// Index buffers whose `drawindexed` line this section comments out. Kept
    /// apart from `drawn_ibs`: a commented draw only removes the part when the
    /// hash group is skipped (see `omits_index_draw`).
    disabled_ibs: std::collections::BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct Draw {
    ib: Option<String>,
    position: Option<String>,
    /// `(slot, resource)` of the `vb1`–`vb7` bindings in effect.
    vertices: Vec<(String, String)>,
    diffuse: Option<String>,
    normal: Option<String>,
    ps0: Option<String>,
    /// Colour texture bound to a non-`ps-t0` slot (ZZZ `ps-t3`, GIMI/SRMI ORFix `ps-t1`).
    color: Option<String>,
    /// Modding Studio recolour pass in effect at this draw (see
    /// [`DrawRange::recolor`]).
    recolor: Option<String>,
    count: u32,
    start: u32,
    base_vertex: i32,
    /// The index slot was explicitly cleared before this draw.
    ib_cleared: bool,
}

/// Evaluate an `if`/`elif`/`else if` condition during a section walk.
///
/// When `state` has `draw_type` seeded (live preview mode), engine-supplied
/// multi-pass guards behave the way a real frame executes:
/// - `VERTEX_COUNT == <N>` / `INDEX_COUNT == <N>` / `FIRST_INDEX == <N>`
///   matches the mesh override it guards (otherwise `DRAW_TYPE == 1 &&
///   VERTEX_COUNT == 8232` would fail closed and drop `vb0`).
/// - Pure engine `DRAW_TYPE` pass dispatches (`if DRAW_TYPE == 2 || DRAW_TYPE
///   == 4` ... `elif DRAW_TYPE == 1 ...`) run in separate passes of the same
///   frame in ZZZ/XXMI, so both passes execute unless gated by a user `$var`.
fn evaluate_for_walk(
    expr: &str,
    state: &ToggleState,
    locals: &HashMap<String, String>,
) -> (Option<bool>, bool) {
    let preview_mode = state.value("draw_type").is_some();
    if preview_mode {
        let tokens = tokenize(expr);
        let has_user_var = tokens.iter().any(|t| matches!(t, Token::Var(_)));
        let has_draw_type = tokens
            .iter()
            .any(|t| matches!(t, Token::Word(w) if w.eq_ignore_ascii_case("draw_type")));
        let has_count_guard = tokens.iter().any(|t| {
            matches!(
                t,
                Token::Word(w)
                    if w.eq_ignore_ascii_case("vertex_count")
                        || w.eq_ignore_ascii_case("index_count")
                        || w.eq_ignore_ascii_case("first_index")
                        || w.eq_ignore_ascii_case("first_vertex")
                        || w.eq_ignore_ascii_case("instance_count")
            )
        });
        if !has_user_var && has_draw_type {
            // Pure pass-dispatch (`DRAW_TYPE == 1`, `DRAW_TYPE == 2 || DRAW_TYPE == 4`,
            // `DRAW_TYPE == 1 && VERTEX_COUNT == 8232`): every draw pass runs during
            // a frame, so take it and mark it as a pass-dispatch so a sibling `elif
            // DRAW_TYPE == ...` pass can also run.
            return (Some(true), true);
        }
        if has_count_guard {
            let mut parser = ExprParser {
                tokens,
                index: 0,
                state,
                locals: Some(locals),
                pass_counts_match: true,
            };
            return (parser.parse_or(0).ok().flatten(), false);
        }
    }
    (evaluate_with(expr, state, Some(locals)).ok(), false)
}

/// Evaluate one section's command list under `gate` (the caller's active
/// state), following nested command lists and collecting bindings, resolved
/// diffuse indirections and active sub-draw ranges into `run`.
fn walk(
    settings: &[String],
    state: &ToggleState,
    locals: &mut HashMap<String, String>,
    sections: &BTreeMap<String, Vec<String>>,
    gate: bool,
    visited: &mut HashSet<String>,
    depth: usize,
    run: &mut SectionRun,
    out: &mut Harvest,
) {
    let mut frames: Vec<Frame> = Vec::new();
    let active = |frames: &[Frame]| gate && frames.iter().all(|frame| frame.active);

    for text in settings {
        let (word, rest) = split_word(text);

        match word.to_ascii_lowercase().as_str() {
            "if" => {
                let (evaluation, pass_dispatch) = evaluate_for_walk(rest, state, locals);
                let taken = evaluation.unwrap_or(false);
                frames.push(Frame {
                    any_taken: taken && !pass_dispatch,
                    active: taken,
                    unknown: evaluation.is_none(),
                });
                continue;
            }
            "elif" => {
                if let Some(frame) = frames.last_mut() {
                    let (evaluation, pass_dispatch) = evaluate_for_walk(rest, state, locals);
                    let taken = (pass_dispatch || !frame.any_taken) && evaluation.unwrap_or(false);
                    frame.active = taken;
                    if !pass_dispatch {
                        frame.any_taken |= taken;
                    }
                    frame.unknown |= evaluation.is_none();
                }
                continue;
            }
            "else" => {
                // `else if $swapvar == 2` chains: the branch must evaluate its
                // own condition, the same way `elif` does.
                let condition = {
                    let trimmed = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                    if trimmed.starts_with("if") {
                        Some(trimmed[2..].trim_start())
                    } else if trimmed.is_empty() {
                        None
                    } else {
                        None
                    }
                };
                if let Some(frame) = frames.last_mut() {
                    let (taken, pass_dispatch) = match condition {
                        Some(condition) => {
                            let (eval, pd) = evaluate_for_walk(condition, state, locals);
                            ((pd || !frame.any_taken) && eval.unwrap_or(false), pd)
                        }
                        None => (!frame.any_taken, false),
                    };
                    frame.active = taken;
                    if !pass_dispatch {
                        frame.any_taken |= taken;
                    }
                }
                continue;
            }
            "endif" => {
                frames.pop();
                continue;
            }
            "run" => {
                let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                if depth >= 12 || !active(&frames) {
                    continue;
                }
                let Some(target) = command_list_name(rest) else {
                    continue;
                };
                // `CommandListMSColor_<id>` is Modding Studio's recolour pass:
                // the mod runs the transform over the bound diffuse before the
                // draw, so the id marks this material as recoloured.
                if let Some(id) = ms_color_id(&target) {
                    run.current_recolor = Some(id);
                }
                // Cycle guard (active call stack, unwound after return) so a
                // shared helper command list called multiple times in one
                // section runs every time instead of being silently skipped
                // after its first invocation.
                if !visited.insert(target.clone()) {
                    continue;
                }
                if let Some(callee) = sections.get(&target) {
                    walk(
                        callee,
                        state,
                        locals,
                        sections,
                        true,
                        visited,
                        depth + 1,
                        run,
                        out,
                    );
                }
                visited.remove(&target);
                continue;
            }
            DISABLED_DRAW_MARKER => {
                // A whole-line comment `; drawindexed = ...` is the draw the
                // mod switched off. Record it without adding a range; the part
                // is only dropped when the hash group is skipped.
                if let Some(ib) = run.current_ib.clone() {
                    run.disabled_ibs.insert(ib);
                }
                continue;
            }
            "drawindexed" => {
                let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                if let Some(ib) = run.current_ib.clone() {
                    // Even a draw in a branch the toggles disable proves this
                    // IB is an explicit, range-driven part rather than an
                    // implicit `drawindexed = auto` buffer.
                    run.drawn_ibs.insert(ib);
                }
                if active(&frames) {
                    // `drawindexed = auto` redraws the whole bound buffer; it
                    // has no numeric range, but it *is* a submitted draw, so a
                    // skipped hash group that carries one must keep its part.
                    if rest.eq_ignore_ascii_case("auto") {
                        run.auto_draw = true;
                    } else if let Some((count, start, base_vertex)) =
                        parse_drawindexed(rest, state, locals)
                    {
                        run.draws.push(Draw {
                            ib: run.current_ib.clone(),
                            position: run.current_position.clone(),
                            vertices: run.current_vertices.clone(),
                            diffuse: run
                                .current_diffuse
                                .clone()
                                .or_else(|| run.weak_diffuse.clone()),
                            normal: run.current_normal.clone(),
                            ps0: run.current_ps0.clone(),
                            color: run
                                .current_color
                                .as_ref()
                                .map(|(_, resource)| resource.clone()),
                            recolor: run.current_recolor.clone(),
                            count,
                            start,
                            base_vertex,
                            ib_cleared: run.ib_cleared,
                        });
                    }
                }
                continue;
            }
            _ => {}
        }

        let Some((key, value)) = split_assignment(text) else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();

        // Section-local variable writes (`$ms_opacity_count = 10785`,
        // `local $count = 30`) feed subsequent `if` conditions and
        // `drawindexed = $ms_opacity_count, $ms_opacity_first, ...` calls in
        // the same section run; `post $...` is deferred until after the draw.
        let var_lhs = if key.starts_with('$') {
            Some(key.as_str())
        } else if let Some(after_local) = key.strip_prefix("local") {
            let trimmed = after_local.trim_start();
            (after_local.len() > trimmed.len() && trimmed.starts_with('$')).then_some(trimmed)
        } else {
            None
        };
        if let Some(lhs) = var_lhs {
            if active(&frames) {
                let name = normalize_var_name(lhs);
                if !name.is_empty() {
                    match simple_assignment_value_with(value, state, Some(locals)) {
                        Some(resolved) => {
                            locals.insert(name, resolved);
                        }
                        None => {
                            locals.remove(&name);
                        }
                    }
                }
            }
            continue;
        }

        // Capture of an original game slot into a scratch resource
        // (`ResourceZZMS_GameVb0 = ref vb0`, `ResourceSavedMatCap = ref ps-t7`):
        // remember it so restoring `vb0 = ref ResourceZZMS_GameVb0` after draws
        // never pollutes `bound_positions` or hijacks `index_position`.
        if key.starts_with("resource") && !key.contains('\\') && !key.contains('/') {
            let rhs_clean = {
                let (w, tail) = split_word(value.trim());
                if w.eq_ignore_ascii_case("ref") || w.eq_ignore_ascii_case("copy") {
                    tail.trim().to_ascii_lowercase()
                } else {
                    value.trim().to_ascii_lowercase()
                }
            };
            if slot_kind(&rhs_clean).is_some() {
                run.saved_slot_backups.insert(key.clone());
                continue;
            }
        }

        // `hash =` names the draw call this override replaces; `handling =
        // skip` suppresses that draw. 3DMigoto merges every override sharing a
        // hash into one group, so a skip on the group's `...IB` section removes
        // the original draw that a sibling `...A` section binds an IB for.
        if key == "hash" {
            if active(&frames) {
                let hash = value.trim().to_ascii_lowercase();
                if !hash.is_empty() && hash != "null" {
                    run.hash = Some(hash);
                }
            }
            continue;
        }
        if key == "handling" {
            if active(&frames) && value.trim().eq_ignore_ascii_case("skip") {
                run.skip_original = true;
            }
            continue;
        }

        // `Resource\<IMPORTER>\Diffuse = ref ResourceBody.Base`: each XXMI
        // importer's colour slot, resolved through `run` command lists. Also
        // accepts the short alias `D` (`Resource\ZZMI\D` on older importers).
        if is_importer_diffuse_slot(&key) {
            if active(&frames) {
                if let Some(resource) = resource_name(value) {
                    run.diffuse.push(resource.clone());
                    run.current_diffuse = Some(resource.clone());
                    // A new colour map starts a new material; whatever recolour
                    // the previous object ran belongs to that one.
                    run.current_recolor = None;
                    out.active.insert(resource);
                }
            } else if frames.iter().any(|frame| frame.unknown) && run.weak_diffuse.is_none() {
                // The branch rests on shader state the preview cannot evaluate
                // (`if !$\SlotFix\is_outline_shader && vs != 8940.22`): the game
                // takes it, so remember its colour as the guess for draws that
                // bind nothing else.
                run.weak_diffuse = resource_name(value);
            }
            continue;
        }

        // `Resource\<IMPORTER>\NormalMap = ref ResourceBodyNormalMap`
        if is_importer_normal_slot(&key) {
            if active(&frames) {
                if let Some(resource) = resource_name(value) {
                    if !looks_like_null_texture(&resource) {
                        run.normal.push(resource.clone());
                        run.current_normal = Some(resource.clone());
                        out.active.insert(resource);
                    }
                }
            }
            continue;
        }

        if key == "match_first_index" {
            if let Ok(first) = value.trim().parse::<u32>() {
                run.match_first = first;
            }
            continue;
        }

        // `this = ResourceBody.Diffuse` replaces the texture the game matched.
        // It is the shader-dump/Anby convention for colour maps and never
        // appears on an `ib`/`vb0` line, so record it as the section's texture.
        if key == "this" {
            if let Some(resource) = resource_name(value) {
                if active(&frames) {
                    match super::roles::role_of_name(&resource) {
                        Some(super::roles::Role::Normal) => {
                            run.normal.push(resource.clone());
                            run.current_normal = Some(resource.clone());
                        }
                        Some(super::roles::Role::Data) => {}
                        _ => {
                            run.current_ps0 = Some(resource.clone());
                        }
                    }
                    out.active.insert(resource);
                }
            }
            continue;
        }

        if slot_kind(&key).is_none() {
            continue;
        }
        let Some(resource) = resource_name(value) else {
            // `ib = null` / `vb0 = null` explicitly unbinds the slot. Clear the
            // running binding so a later `drawindexed` in the same section is
            // not attributed to the previous mesh (a disabled part would
            // otherwise inherit its sibling's geometry).
            if active(&frames) && clears_binding(value) {
                match slot_kind(&key) {
                    Some(Slot::Position) => run.current_position = None,
                    Some(Slot::Index) => {
                        run.current_ib = None;
                        run.ib_cleared = true;
                    }
                    Some(Slot::Vertex) => {
                        run.current_vertices.retain(|(slot, _)| slot != &key);
                    }
                    Some(Slot::Texture) => {
                        if key == "ps-t0" {
                            run.current_ps0 = None;
                        } else if run
                            .current_color
                            .as_ref()
                            .is_some_and(|(slot, _)| *slot == key)
                        {
                            run.current_color = None;
                        }
                    }
                    _ => {}
                }
                out.cleared.insert(key.clone());
            }
            continue;
        };

        // Ignore post-draw restoration of a game slot backup (`vb0 = ref
        // ResourceZZMS_GameVb0`) so it never displaces the real mesh VB.
        if run.saved_slot_backups.contains(&resource) {
            continue;
        }

        let effective = active(&frames);
        if effective {
            out.active.insert(resource.clone());
            match slot_kind(&key) {
                Some(Slot::Position) => run.current_position = Some(resource.clone()),
                Some(Slot::Index) => {
                    run.current_ib = Some(resource.clone());
                    run.ib_cleared = false;
                }
                Some(Slot::Vertex) => {
                    run.current_vertices.retain(|(slot, _)| slot != &key);
                    run.current_vertices.push((key.clone(), resource.clone()));
                }
                Some(Slot::Texture) => {
                    let role = super::roles::binding_role(&key, &resource);
                    if matches!(role, Some(super::roles::Role::Normal)) {
                        if !looks_like_null_texture(&resource) {
                            run.normal.push(resource.clone());
                            run.current_normal = Some(resource.clone());
                        }
                        if key == "ps-t0" {
                            run.current_ps0 = None;
                        } else if run
                            .current_color
                            .as_ref()
                            .is_some_and(|(slot, _)| *slot == key)
                        {
                            run.current_color = None;
                        }
                    } else if matches!(role, Some(super::roles::Role::Data))
                        || looks_like_null_texture(&resource)
                    {
                        if key == "ps-t0" {
                            run.current_ps0 = None;
                        } else if run
                            .current_color
                            .as_ref()
                            .is_some_and(|(slot, _)| *slot == key)
                        {
                            run.current_color = None;
                        }
                    } else if key == "ps-t0" {
                        run.current_ps0 = Some(resource.clone());
                    } else {
                        run.current_color = Some((key.clone(), resource.clone()));
                    }
                }
                _ => {}
            }
        } else {
            out.inactive.insert(resource.clone());
        }
        run.mesh.push((key, resource, effective));
    }
}

/// Fold one evaluated section into the harvest.
fn fold(run: &SectionRun, out: &mut Harvest) {
    let mut positions: Vec<(&str, bool)> = Vec::new();
    let mut indexes: Vec<(&str, bool)> = Vec::new();
    let mut textures: Vec<(&str, &str, bool)> = Vec::new();

    for (key, resource, active) in &run.mesh {
        match slot_kind(key) {
            Some(Slot::Position) => positions.push((resource.as_str(), *active)),
            Some(Slot::Index) => indexes.push((resource.as_str(), *active)),
            Some(Slot::Texture) => textures.push((key.as_str(), resource.as_str(), *active)),
            Some(Slot::Vertex) => {}
            None => {}
        }
    }

    // Any binding line — even one inside a false branch — proves the INI knows
    // how to submit that resource. The preview uses this to tell a
    // declared-but-never-bound part (e.g. Pulchra Body2, whose position and
    // index overrides are commented out) from a live one.
    for (resource, active) in &positions {
        out.bound_positions.insert((*resource).to_string());
        if *active {
            out.active_positions.insert((*resource).to_string());
        }
    }
    for (resource, active) in &indexes {
        out.bound_indices.insert((*resource).to_string());
        if *active {
            out.active_indices.insert((*resource).to_string());
        }
    }

    // Record the draw-call group (`hash =`) and whether this section suppresses
    // the group's original draw. A hash shared by an `...IB` section
    // (`handling = skip`, maybe `drawindexed = auto`) and an `...A` section
    // (`ib = Resource...`) is one group in 3DMigoto.
    if let Some(hash) = &run.hash {
        out.section_hashes.insert(run.section.clone(), hash.clone());
        if run.skip_original {
            out.skipped_hashes.insert(hash.clone());
        }
        if run.auto_draw {
            out.auto_draw_hashes.insert(hash.clone());
        }
    } else if run.skip_original {
        out.skipped_sections.insert(run.section.clone());
    }

    // Sections that comment out a draw for an index buffer. Kept separate from
    // the submitted ranges: the part is only dropped when this section's hash
    // group is skipped and submits no `auto` draw (S11's bag, Soukaku's mask).
    for ib in &run.disabled_ibs {
        out.disabled_draw_sections
            .entry(ib.clone())
            .or_default()
            .insert(run.section.clone());
    }

    // A real variant toggle: the game draws exactly one of the alternatives a
    // section binds, so the others are excluded. Bindings without an active
    // sibling (unevaluable `DRAW_TYPE` frames, textures of dead sections) stay
    // renderable.
    if positions.iter().any(|(_, active)| *active) {
        for (resource, active) in &positions {
            if !*active {
                out.excluded.insert((*resource).to_string());
            }
        }
    }

    // The texture this section paints itself with. The resolved game diffuse
    // slot wins (it carries the colour/variant logic), then a colour-role
    // `ps-t0` or `this =`, then the last active non-data texture binding
    // (`ps-t1` in GIMI/SRMI ORFix, `ps-t3` in ZZZ).
    let texture: Option<String> = run
        .diffuse
        .first()
        .cloned()
        .or_else(|| run.weak_diffuse.clone())
        .or_else(|| run.current_ps0.clone())
        .or_else(|| {
            let bound: Vec<(&str, &str)> = textures
                .iter()
                .filter(|(_, _, active)| *active)
                .map(|(key, resource, _)| (*key, *resource))
                .collect();
            if bound.is_empty() {
                return None;
            }
            if let Some((_, resource)) = bound.iter().find(|(key, resource)| {
                *key == "ps-t0"
                    && !super::roles::binding_role(key, resource)
                        .is_some_and(super::roles::Role::is_data)
                    && !looks_like_null_texture(resource)
            }) {
                return Some((*resource).to_string());
            }
            bound
                .iter()
                .rev()
                .find(|(slot, resource)| {
                    !super::roles::binding_role(slot, resource)
                        .is_some_and(super::roles::Role::is_data)
                        && !looks_like_null_texture(resource)
                })
                .map(|(_, resource)| (*resource).to_string())
        })
        .filter(|resource| !looks_like_null_texture(resource) && !is_data_texture_name(resource));

    let section_normal_map: Option<String> = run
        .normal
        .last()
        .cloned()
        .filter(|resource| !looks_like_null_texture(resource));
    if !run.normal.is_empty() {
        let entry = out.section_normal.entry(run.section.clone()).or_default();
        for nrm in &run.normal {
            if !entry.contains(nrm) {
                entry.push(nrm.clone());
            }
        }
    }

    // A section may draw several IB/VB pairs one after another (Yuzuha draws
    // skin, then swaps to the outfit buffer). Attribute every range to the IB
    // and VB that were bound when that specific draw was submitted.
    // Every index buffer this section binds, whether it submits an explicit
    // `drawindexed` or relies on `drawindexed = auto`: the colour a sibling
    // section of the same `hash =` group binds is what paints those draws.
    let bound_indices: Vec<String> = indexes
        .iter()
        .filter(|(_, active)| *active)
        .map(|(resource, _)| (*resource).to_string())
        .collect();
    if !bound_indices.is_empty() {
        let entry = out.section_indices.entry(run.section.clone()).or_default();
        for index in bound_indices {
            if !entry.contains(&index) {
                entry.push(index);
            }
        }
    }

    if let Some(colour) = &run.weak_diffuse {
        let entry = out.weak_diffuse.entry(run.section.clone()).or_default();
        if !entry.contains(colour) {
            entry.push(colour.clone());
        }
    }

    // What this section binds itself: the colour maps it resolved and the index
    // buffers it submits. Both are shared with the rest of its `hash =` group.
    if !run.diffuse.is_empty() || texture.is_some() {
        let entry = out.section_diffuse.entry(run.section.clone()).or_default();
        entry.extend(run.diffuse.iter().cloned());
        if let Some(texture) = &texture {
            if !entry.contains(texture) {
                entry.push(texture.clone());
            }
        }
    }

    let active_index: Option<&str> = indexes
        .iter()
        .find(|(_, active)| *active)
        .map(|(resource, _)| *resource);
    let active_position: Option<&str> = {
        let mut active = positions.iter().filter(|(_, active)| *active);
        match (active.next(), active.next()) {
            (Some((resource, _)), None) => Some(*resource),
            _ => None,
        }
    };

    for ib in &run.drawn_ibs {
        out.draws.entry(ib.clone()).or_default();
    }

    for draw in &run.draws {
        // A draw submitted after `ib = null` binds no index buffer; do not let
        // it fall back to the section's first active index and clone its
        // geometry onto a disabled part.
        if draw.ib.is_none() && draw.ib_cleared {
            continue;
        }
        let Some(ib) = draw.ib.as_deref().or(active_index) else {
            continue;
        };
        // The colour map bound at this specific draw: an explicit diffuse, a
        // non-data `this`/`ps-t0` target, a non-data `ps-tN` colour binding
        // (such as GIMI/SRMI ORFix `ps-t1` or ZZZ `ps-t3`), then the section's
        // resolved colour. Never let a data map on `ps-t0` short-circuit `color`.
        let is_colour = |resource: &String| {
            !looks_like_null_texture(resource) && !is_data_texture_name(resource)
        };
        let draw_texture = draw
            .diffuse
            .as_ref()
            .filter(|r| is_colour(r))
            .or_else(|| draw.ps0.as_ref().filter(|r| is_colour(r)))
            .or_else(|| draw.color.as_ref().filter(|r| is_colour(r)))
            .or_else(|| texture.as_ref().filter(|r| is_colour(r)))
            .cloned();
        let draw_normal = draw
            .normal
            .clone()
            .or_else(|| section_normal_map.clone())
            .filter(|resource| !looks_like_null_texture(resource));
        out.draws
            .entry(ib.to_string())
            .or_default()
            .push(DrawRange {
                count: draw.count,
                start: draw.start,
                base_vertex: draw.base_vertex,
                texture: draw_texture.clone(),
                normal: draw_normal.clone(),
                // The transform applies to the colour map the game shades with,
                // so it travels with the range only when there is one.
                recolor: draw_texture.as_ref().and(draw.recolor.clone()),
            });
        out.index_first
            .entry(ib.to_string())
            .or_insert(run.match_first);

        if let Some(position) = draw.position.as_deref().or(active_position) {
            out.index_position
                .entry(ib.to_string())
                .or_insert_with(|| position.to_string());

            let vertices = out
                .position_vertices
                .entry(position.to_string())
                .or_default();
            for binding in &draw.vertices {
                if !vertices.contains(binding) {
                    vertices.push(binding.clone());
                }
            }
        }
        if let Some(texture) = draw_texture.as_deref() {
            out.index_texture
                .entry(ib.to_string())
                .or_insert_with(|| texture.to_string());
            out.index_texture_section
                .entry(ib.to_string())
                .or_insert_with(|| run.section.clone());
        }
        if let Some(normal) = draw_normal.as_deref() {
            out.index_normal
                .entry(ib.to_string())
                .or_insert_with(|| normal.to_string());
        }
    }

    // Sections that only rebind an IB (`TextureOverrideNekomataHairA`) rely on
    // the game's `drawindexed = auto`: the whole buffer is the draw. Record
    // their bindings so the loader can render them even without explicit
    // ranges, and so `match_first_index` grouping still applies.
    for (resource, active) in &indexes {
        if !*active {
            continue;
        }
        out.index_first
            .entry((*resource).to_string())
            .or_insert(run.match_first);
        if let Some(position) = active_position {
            // Only a section with a single IB can lend its lone `vb0` to that
            // IB. A section that swaps several IBs (body A/B, skin/outfit)
            // binds the last VB for the last draw; borrowing it for the first
            // buffer pairs body geometry with legs/outfit positions.
            let index_count = indexes.iter().filter(|(_, active)| *active).count();
            if index_count == 1 {
                out.index_position
                    .entry((*resource).to_string())
                    .or_insert_with(|| position.to_string());
            }
        }
        if let Some(texture) = &texture {
            out.index_texture
                .entry((*resource).to_string())
                .or_insert_with(|| texture.clone());
            out.index_texture_section
                .entry((*resource).to_string())
                .or_insert_with(|| run.section.clone());
        }
        if let Some(normal) = &section_normal_map {
            out.index_normal
                .entry((*resource).to_string())
                .or_insert_with(|| normal.clone());
        }
    }

    // Remember which texture this override supplies, even for texture-only
    // sections (`TextureOverride…Diffuse`). The loader matches it to a mesh
    // component by section name.
    if let Some(texture) = &texture {
        if !run.section.is_empty() {
            out.named_textures
                .insert(run.section.clone(), texture.clone());
        }
    }

    // Direct association: the position drawn by this section.
    if let Some(texture) = &texture {
        for (resource, active) in &positions {
            if *active {
                out.textures
                    .entry((*resource).to_string())
                    .or_insert_with(|| texture.clone());
            }
        }
    }

    // Loose association facts for every mesh resource this section couples
    // with the texture: neighbour sections that bind only
    // `ib = ResourceAriaKFCTopAIB` get their colours from `run` chains here.
    if let Some(texture) = &texture {
        for (resource, _) in positions.iter().chain(indexes.iter()) {
            let link = ((*resource).to_string(), texture.clone());
            if !out.links.contains(&link) {
                out.links.push(link);
            }
        }
    }
}

/// A 1×1 placeholder texture that disables a slot. 3DMigoto mods declare these
/// (`ResourceNullTexture`) and bind them to unused `ps-tN` slots; they carry no
/// colour and must not be mistaken for a diffuse map.
fn looks_like_null_texture(resource: &str) -> bool {
    resource.to_ascii_lowercase().contains("null")
}

/// Menu art a mod binds for its own on-screen UI. Rebinding it changes what the
/// menu looks like, never what the character renders, so it must not make a
/// menu flag look like a mesh control (the slot menu's `$menu`, `$oiled`,
/// `$nails` all rebind `ps-t100` art this way).
fn looks_like_ui_texture(resource: &str) -> bool {
    [
        "menuitem",
        "menubg",
        "menu.",
        "renderimage",
        "imagetorender",
        "panelicon",
        "panel_icon",
        "panelbg",
        "helpmenu",
        "helpimage",
        "overlay",
        "uipanel",
        "toggleui",
        "togglemenu",
        "credit",
        "preview",
        "slotitem",
        "slotbg",
        "slider",
        "cursor",
        "hover",
    ]
    .iter()
    .any(|marker| resource.to_ascii_lowercase().contains(marker))
}

/// True when a texture name marks it as data (normal/light/material/fx/sheen/…),
/// so it is never a colour source.
pub(crate) fn is_data_texture_name(name: &str) -> bool {
    super::roles::role_of_name(name).is_some_and(super::roles::Role::is_data)
}

fn parse_drawindexed_arg(
    token: &str,
    state: &ToggleState,
    locals: &HashMap<String, String>,
) -> Option<u32> {
    let trimmed = token.trim();
    if let Some(rest) = trimmed.strip_prefix('$') {
        let name = normalize_var_name(rest);
        let raw = lookup_var(&name, state, Some(locals))?;
        return raw.trim().parse::<u32>().ok().or_else(|| {
            let number = raw.trim().parse::<f64>().ok()?;
            (number.is_finite()
                && number >= 0.0
                && number.fract() == 0.0
                && number <= u32::MAX as f64)
                .then_some(number as u32)
        });
    }
    trimmed.parse::<u32>().ok()
}

fn parse_drawindexed_signed_arg(
    token: &str,
    state: &ToggleState,
    locals: &HashMap<String, String>,
) -> Option<i32> {
    let trimmed = token.trim();
    if let Some(rest) = trimmed.strip_prefix('$') {
        let name = normalize_var_name(rest);
        let raw = lookup_var(&name, state, Some(locals))?;
        return raw.trim().parse::<i32>().ok().or_else(|| {
            let number = raw.trim().parse::<f64>().ok()?;
            (number.is_finite()
                && number.fract() == 0.0
                && number >= i32::MIN as f64
                && number <= i32::MAX as f64)
                .then_some(number as i32)
        });
    }
    trimmed.parse::<i32>().ok()
}

/// `drawindexed = 7173, 0, 0` or `drawindexed = $ms_opacity_count, $ms_opacity_first, 60000`
/// → `Some((count, start, base_vertex))`. Lines like `drawindexed = auto` do
/// not parse and are ignored.
fn parse_drawindexed(
    rest: &str,
    state: &ToggleState,
    locals: &HashMap<String, String>,
) -> Option<(u32, u32, i32)> {
    let mut parts = rest.split(',');
    let count = parse_drawindexed_arg(parts.next()?, state, locals)?;
    if count == 0 {
        return None;
    }
    let start = parts
        .next()
        .and_then(|value| parse_drawindexed_arg(value, state, locals))
        .unwrap_or(0);
    let base_vertex = parts
        .next()
        .and_then(|value| parse_drawindexed_signed_arg(value, state, locals))
        .unwrap_or(0);

    Some((count, start, base_vertex))
}

/// `run = CommandListBodyADiffuse` → `commandlistbodyadiffuse`. `null` clears
/// nothing here and is not a section call.
///
/// 3DMigoto allows `run` to target any section, not only names that start with
/// `CommandList`. Seed's outfit passes are named
/// `CustomShaderTransparency_*`; rejecting them drops the cloth ranges while
/// keeping the skin ranges, so the preview shows a nude body. The caller
/// already checks the section table, so unknown targets are harmless.
fn command_list_name(value: &str) -> Option<String> {
    let cleaned = value.split(',').next().unwrap_or(value);
    let cleaned = cleaned.trim().trim_matches('"').trim();
    let lower = cleaned.to_ascii_lowercase();
    if lower.is_empty() || lower == "null" {
        return None;
    }

    Some(lower)
}

/// `CommandListMSColor_<32 hex>` (Modding Studio's recolour pass) → its id. The
/// name is already lower-cased by [`command_list_name`]; anything that is not a
/// 32-hex suffix (`CommandListMSColorStartup`, a `_reset`/`_save` sibling) is not
/// a transform and yields `None`.
fn ms_color_id(target: &str) -> Option<String> {
    let id = target.strip_prefix("commandlistmscolor_")?;
    if id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(id.to_string())
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Position,
    Vertex,
    Index,
    Texture,
}

/// Classify a binding key: `vb0` positions the mesh, `vb1`-`vb7` carry
/// normal/tangent/texcoord/color/blend data (WWMI uses `vb4` for texcoords),
/// `ib` indexes it, texture slots paint it.
fn slot_kind(key: &str) -> Option<Slot> {
    match key {
        "vb0" => Some(Slot::Position),
        "vb1" | "vb2" | "vb3" | "vb4" | "vb5" | "vb6" | "vb7" => Some(Slot::Vertex),
        "ib" => Some(Slot::Index),
        key if key.starts_with("ps-t") || key.starts_with("vs-t") => Some(Slot::Texture),
        _ => None,
    }
}

struct Frame {
    /// A branch of this `if` chain has already matched.
    any_taken: bool,
    /// The current branch runs.
    active: bool,
    /// The condition rests on state the preview cannot evaluate (`vs !=
    /// 8940.22`, the outline-shader slots). A binding inside such a branch is a
    /// guess: it is kept as a fallback for when nothing else colours the draw.
    unknown: bool,
}

/// Remove a trailing `;` comment from a settings line.
fn strip_comment(line: &str) -> &str {
    let cut = line.find([';', '；']).unwrap_or(line.len());
    line[..cut].trim()
}

/// True when the whole line is a comment that disables a `drawindexed` call:
/// `; drawindexed = 9123, 0, 0`, `# drawindexed = 3`, `；drawindexed = 3`.
/// The ini parser keeps comments, so the raw text still carries the command;
/// the preview honours it only when the section's hash group is skipped.
fn is_disabled_drawindexed(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(body) = trimmed
        .strip_prefix(';')
        .or_else(|| trimmed.strip_prefix('#'))
        .or_else(|| trimmed.strip_prefix('；'))
    else {
        return false;
    };

    body.trim_start()
        .split(|character: char| character.is_whitespace() || character == '=')
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("drawindexed"))
}

fn split_assignment(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(';') {
        return None;
    }

    let (key, rest) = trimmed.split_once('=')?;
    let key = key.trim();
    if key.is_empty() {
        return None;
    }

    let value = rest.split(';').next().unwrap_or(rest).trim();
    Some((key, value))
}

fn split_word(text: &str) -> (&str, &str) {
    match text.find(char::is_whitespace) {
        Some(at) => (&text[..at], text[at..].trim()),
        None => (text, ""),
    }
}

/// True when a binding value clears its slot (`ib = null`, `vb0 = ref null`).
fn clears_binding(value: &str) -> bool {
    let mut name = value.trim();
    let (word, tail) = split_word(name);
    if word.eq_ignore_ascii_case("ref") || word.eq_ignore_ascii_case("copy") {
        name = tail;
    }
    let last = name
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .next_back()
        .unwrap_or("");
    last.eq_ignore_ascii_case("null")
}

/// `vb0 = ResourceEllenHair`, `ps-t0 = ref ResourceBody.Base`, or
/// `vb0 = ref PoolZZMS_Out_c0975bbf[$zzms_o0]` → normalized lower-case section
/// name: a leading `ref`/`copy` prefix and trailing `[...]` pool subscript are
/// stripped before reading the target.
fn resource_name(value: &str) -> Option<String> {
    let mut name = value.trim();
    let (word, tail) = split_word(name);
    if word.eq_ignore_ascii_case("ref") || word.eq_ignore_ascii_case("copy") {
        name = tail;
    }

    let segments: Vec<&str> = name
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    let last = strip_pool_subscript(segments.last()?);

    if last.is_empty() || last.eq_ignore_ascii_case("null") {
        return None;
    }

    let lower = last.to_ascii_lowercase();
    let is_resource = segments
        .iter()
        .any(|segment| segment.eq_ignore_ascii_case("resource") || segment.eq_ignore_ascii_case("pool"))
        || lower.starts_with("resource")
        || lower.starts_with("pool");
    if !is_resource {
        return None;
    }

    Some(lower)
}

#[derive(Debug, Clone)]
enum Token {
    Var(String),
    Number(f64),
    Text(String),
    /// A bare name: `DRAW_TYPE`, `active`, `vs`, `cursor_showing`. 3DMigoto
    /// reads these from the same store as `$variables`, so the parser looks the
    /// name up there and only stays undecided when nothing defines it.
    Word(String),
    Op(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Number(f64),
    Text(String),
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Value::Number(number) => *number != 0.0,
            Value::Text(text) => !text.is_empty() && text != "0",
        }
    }

    fn as_text(&self) -> String {
        match self {
            Value::Number(number) => number.to_string(),
            Value::Text(text) => text.clone(),
        }
    }
}

fn tokenize(expr: &str) -> Vec<Token> {
    let chars: Vec<char> = expr.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;

    while index < chars.len() {
        let current = chars[index];

        if current.is_whitespace() || current == ',' {
            index += 1;
            continue;
        }

        if current == '$' {
            index += 1;
            let start = index;
            while index < chars.len()
                && !chars[index].is_whitespace()
                && !"()!<>=&|,".contains(chars[index])
            {
                index += 1;
            }
            let raw: String = chars[start..index].iter().collect();
            let name = raw
                .rsplit('\\')
                .next()
                .unwrap_or(&raw)
                .trim()
                .to_ascii_lowercase();
            tokens.push(Token::Var(name));
            continue;
        }

        if current == '"' || current == '\'' {
            index += 1;
            let start = index;
            while index < chars.len() && chars[index] != current {
                index += 1;
            }
            tokens.push(Token::Text(chars[start..index].iter().collect()));
            index += 1;
            continue;
        }

        if current == '(' || current == ')' {
            tokens.push(Token::Op(current.to_string()));
            index += 1;
            continue;
        }

        if "!<>=&|".contains(current) {
            let pair: String = chars[index..(index + 2).min(chars.len())].iter().collect();
            let two = ["==", "!=", ">=", "<=", "&&", "||"];
            if two.contains(&pair.as_str()) {
                tokens.push(Token::Op(pair));
                index += 2;
                continue;
            }
            if current == '&' || current == '|' {
                tokens.push(Token::Op(
                    if current == '&' { "&&" } else { "||" }.to_string(),
                ));
            } else {
                tokens.push(Token::Op(current.to_string()));
            }
            index += 1;
            continue;
        }

        let start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !"()!<>=&|,".contains(chars[index])
        {
            index += 1;
        }
        let raw: String = chars[start..index].iter().collect();

        match raw.parse::<f64>() {
            Ok(number) => tokens.push(Token::Number(number)),
            Err(_) => tokens.push(Token::Word(raw)),
        }
    }

    tokens
}

/// Deepest `!` / `(` nesting the condition parser accepts. Real mod conditions
/// nest a handful of levels; without a bound a single INI line of `!` or `(`
/// recurses until the stack overflows, and the release profile aborts on that.
const MAX_CONDITION_DEPTH: usize = 64;

/// Why a condition could not be evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionError {
    /// The expression nests deeper than [`MAX_CONDITION_DEPTH`].
    TooDeep,
    /// The expression uses syntax this parser cannot decide, such as an unknown
    /// system value (`DRAW_TYPE`) where a value was expected.
    Undecided,
}

/// Evaluate one `if` expression. `Ok` is a decided branch; `Err` means the
/// expression could not be evaluated, and callers fail open (treat the branch
/// as taken) so a preview never loses parts because of an expression this
/// parser does not understand.
pub fn evaluate(expr: &str, state: &ToggleState) -> Result<bool, ConditionError> {
    evaluate_with(expr, state, None)
}

fn evaluate_with(
    expr: &str,
    state: &ToggleState,
    locals: Option<&HashMap<String, String>>,
) -> Result<bool, ConditionError> {
    let tokens = tokenize(expr);
    if tokens.is_empty() {
        return Err(ConditionError::Undecided);
    }

    let mut parser = ExprParser {
        tokens,
        index: 0,
        state,
        locals,
        pass_counts_match: false,
    };
    parser.parse_or(0)?.ok_or(ConditionError::Undecided)
}

struct ExprParser<'a> {
    tokens: Vec<Token>,
    index: usize,
    state: &'a ToggleState,
    locals: Option<&'a HashMap<String, String>>,
    /// True during section walks in preview mode: engine draw-call counters
    /// (`VERTEX_COUNT`, `INDEX_COUNT`, `FIRST_INDEX`, `FIRST_VERTEX`,
    /// `INSTANCE_COUNT`) match their numeric guards instead of failing closed.
    pass_counts_match: bool,
}

impl ExprParser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn take(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.index).cloned();
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn take_op(&mut self, wanted: &str) -> bool {
        match self.peek() {
            Some(Token::Op(op)) if op == wanted => {
                self.index += 1;
                true
            }
            _ => false,
        }
    }

    fn parse_or(&mut self, depth: usize) -> Result<Option<bool>, ConditionError> {
        let mut value = self.parse_and(depth)?;

        while self.take_op("||") {
            let right = self.parse_and(depth)?;
            value = match (value, right) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            };
        }

        Ok(value)
    }

    fn parse_and(&mut self, depth: usize) -> Result<Option<bool>, ConditionError> {
        let mut value = self.parse_unary(depth)?;

        while self.take_op("&&") {
            let right = self.parse_unary(depth)?;
            value = match (value, right) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            };
        }

        Ok(value)
    }

    fn parse_unary(&mut self, depth: usize) -> Result<Option<bool>, ConditionError> {
        if depth >= MAX_CONDITION_DEPTH {
            return Err(ConditionError::TooDeep);
        }

        if self.take_op("!") {
            return Ok(self.parse_unary(depth + 1)?.map(|value| !value));
        }

        if self.take_op("(") {
            let value = self.parse_or(depth + 1)?;
            self.take_op(")");
            return Ok(value);
        }

        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<Option<bool>, ConditionError> {
        let is_count_word = |token: Option<&Token>| {
            matches!(
                token,
                Some(Token::Word(w))
                    if w.eq_ignore_ascii_case("vertex_count")
                        || w.eq_ignore_ascii_case("index_count")
                        || w.eq_ignore_ascii_case("first_index")
                        || w.eq_ignore_ascii_case("first_vertex")
                        || w.eq_ignore_ascii_case("instance_count")
            )
        };
        if self.pass_counts_match && is_count_word(self.peek()) {
            self.index += 1;
            if let Some(Token::Op(op)) = self.peek().cloned() {
                if ["==", "!=", ">=", "<=", ">", "<"].contains(&op.as_str()) {
                    self.index += 1;
                    let _ = self.parse_operand()?;
                    return Ok(Some(true));
                }
            }
            return Ok(Some(true));
        }

        let Some(left) = self.parse_operand()? else {
            return Ok(None);
        };
        let Some(Token::Op(op)) = self.peek().cloned() else {
            return Ok(Some(left.truthy()));
        };

        if !["==", "!=", ">=", "<=", ">", "<"].contains(&op.as_str()) {
            return Ok(Some(left.truthy()));
        }

        self.index += 1;
        if self.pass_counts_match && is_count_word(self.peek()) {
            self.index += 1;
            return Ok(Some(true));
        }
        let Some(right) = self.parse_operand()? else {
            return Ok(None);
        };

        Ok(Some(match (left, right) {
            (Value::Number(a), Value::Number(b)) => match op.as_str() {
                "==" => a == b,
                "!=" => a != b,
                ">" => a > b,
                "<" => a < b,
                ">=" => a >= b,
                _ => a <= b,
            },
            (left, right) => {
                let a = left.as_text().to_ascii_lowercase();
                let b = right.as_text().to_ascii_lowercase();
                match op.as_str() {
                    "==" => a == b,
                    "!=" => a != b,
                    ">" => a > b,
                    "<" => a < b,
                    ">=" => a >= b,
                    _ => a <= b,
                }
            }
        }))
    }

    fn parse_operand(&mut self) -> Result<Option<Value>, ConditionError> {
        match self.take() {
            Some(Token::Number(number)) => Ok(Some(Value::Number(number))),
            Some(Token::Text(text)) => Ok(Some(Value::Text(text))),
            Some(Token::Var(name)) => {
                // A variable with no saved value and no `[Constants]` default
                // is treated as off (0), so `if $var == 1` branches are not
                // taken by default and the preview does not render every
                // variant just because a setting is missing from the INI.
                let raw = lookup_var(&name, self.state, self.locals).unwrap_or("0");
                match raw.parse::<f64>() {
                    Ok(number) => Ok(Some(Value::Number(number))),
                    Err(_) => Ok(Some(Value::Text(raw.to_string()))),
                }
            }
            Some(Token::Word(name)) => {
                // `DRAW_TYPE == 1` / `active == 1`: 3DMigoto exposes the system
                // values in the same store the `$` variables live in, and the
                // preview seeds the ones it knows (`draw_type`, `active`). A
                // name nothing defines stays undecided, so the caller fails
                // open rather than inventing a value.
                match lookup_var(&name.to_ascii_lowercase(), self.state, self.locals) {
                    Some(raw) => match raw.parse::<f64>() {
                        Ok(number) => Ok(Some(Value::Number(number))),
                        Err(_) => Ok(Some(Value::Text(raw.to_string()))),
                    },
                    None => Ok(None),
                }
            }
            // Operators and a missing operand are undecided.
            Some(Token::Op(_)) | None => Ok(None),
        }
    }
}

/// True when a `[Key*]` section binds a mouse button (`LBUTTON`, `RBUTTON`,
/// `MBUTTON`, `VK_LBUTTON`, …) used for dragging/clicking 2D overlay panels,
/// rather than a keyboard mod toggle.
fn is_mouse_button_key_section(lines: &[IniLine], section: &parser::SectionSpan) -> bool {
    for index in section.header + 1..section.end {
        let Some((lhs, rhs)) = split_assignment(strip_comment(&lines[index].text)) else {
            continue;
        };
        if !lhs.trim().eq_ignore_ascii_case("key") {
            continue;
        }
        let upper = rhs.trim().to_ascii_uppercase();
        if upper.split_whitespace().any(|tok| {
            matches!(
                tok,
                "LBUTTON"
                    | "RBUTTON"
                    | "MBUTTON"
                    | "VK_LBUTTON"
                    | "VK_RBUTTON"
                    | "VK_MBUTTON"
                    | "XBUTTON1"
                    | "XBUTTON2"
                    | "VK_XBUTTON1"
                    | "VK_XBUTTON2"
            )
        }) {
            return true;
        }
    }
    false
}

/// Variables a `[Key*]` section binds to a key: the `$name = ...` option list
/// written inside the section (or any assignment 3DMigoto key types use).
/// Mouse-capture keys (`LBUTTON` etc. for 2D UI panels) are excluded.
pub fn key_toggle_variables(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in parser::sections(lines) {
        if !section.name.to_ascii_lowercase().starts_with("key") {
            continue;
        }
        if is_mouse_button_key_section(lines, &section) {
            continue;
        }
        for index in section.header + 1..section.end {
            let Some((lhs, _)) = split_assignment(&lines[index].text) else {
                continue;
            };
            if !lhs.trim().starts_with('$') {
                continue;
            }
            let variable = normalize_var_name(lhs);
            if !variable.is_empty() {
                names.insert(variable);
            }
        }
    }
    names
}

/// Variables a mod's own slot menu drives, which no `[Key*]` section mentions:
/// an assignment whose right-hand side reads the variable it assigns
/// (`$jacket = 1 - $jacket`, `$page = $page + 1`).
///
/// `[Present]` is deliberately skipped here: per-frame animation timers and
/// fade counters (`$fade = $fade + 1`, `$minimizeAnim = $minimizeAnim + 1`,
/// `$clickAge = $clickAge + 1`) live in `[Present]`, whereas actual menu click
/// handlers live in `[CommandList*]` sections (`CommandListClick`,
/// `CommandListClickedSlot`).
pub fn self_toggled_variables(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in parser::sections(lines) {
        if section.name.eq_ignore_ascii_case("present") {
            continue;
        }
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            let Some((lhs, rhs)) = split_assignment(&text) else {
                continue;
            };
            // `[Constants]` writes `global persist $var = ...` under any number
            // of leading keywords; the tail after the last `$` / `\` is the name.
            if !lhs.contains('$') {
                continue;
            }
            let variable = normalize_var_name(lhs);
            if variable.is_empty() {
                continue;
            }
            if reads_variable(rhs, &variable) {
                names.insert(variable);
            }
        }
    }
    names
}

/// Variables the user's own keys flip: every non-mouse `[Key*]` section, plus
/// every command list those keys `run` (transitively), across one or more INIs.
#[cfg(test)]
pub fn key_run_variables(lines: &[IniLine]) -> BTreeSet<String> {
    key_run_variables_many(std::slice::from_ref(&lines))
}

pub fn key_run_variables_many(files: &[&[IniLine]]) -> BTreeSet<String> {
    let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut key_roots: Vec<String> = Vec::new();
    for lines in files {
        for section in parser::sections(lines) {
            let lower = section.name.to_ascii_lowercase();
            let is_key = lower.starts_with("key");
            if is_key && is_mouse_button_key_section(lines, &section) {
                continue;
            }
            let settings: Vec<String> = (section.header + 1..section.end)
                .map(|index| strip_comment(&lines[index].text).to_string())
                .filter(|text| !text.is_empty())
                .collect();
            sections.entry(lower.clone()).or_default().extend(settings);
            if is_key {
                key_roots.push(lower);
            }
        }
    }

    let mut pending: Vec<String> = key_roots;
    let mut visited: HashSet<String> = HashSet::new();
    let mut names: BTreeSet<String> = BTreeSet::new();

    while let Some(section) = pending.pop() {
        if !visited.insert(section.clone()) {
            continue;
        }
        let Some(settings) = sections.get(&section) else {
            continue;
        };

        for text in settings {
            let (word, rest) = split_word(text);
            if word.eq_ignore_ascii_case("run") {
                let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                if let Some(target) = command_list_name(rest) {
                    pending.push(target.to_ascii_lowercase());
                }
                continue;
            }

            let Some((lhs, rhs)) = split_assignment(text) else {
                continue;
            };
            // Only a write with a value flips anything; `$x` alone just reads.
            if rhs.trim().is_empty() || !lhs.contains('$') {
                continue;
            }

            let variable = normalize_var_name(lhs);
            if !variable.is_empty() {
                names.insert(variable);
            }
        }
    }

    names
}

/// True when `expression` reads `$name` (with or without a `\namespace\` prefix)
/// as a whole variable rather than as the prefix of a longer one (`$page` must
/// not match `$pagecount`).
fn reads_variable(expression: &str, name: &str) -> bool {
    tokenize(expression)
        .into_iter()
        .any(|token| matches!(token, Token::Var(var) if var == name))
}

/// Variable names used as operands inside `if` / `elif` / `else if`
/// conditions. Only these can gate a binding, so only these can change what
/// the preview draws.
pub fn condition_variables(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in parser::sections(lines) {
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            if text.is_empty() {
                continue;
            }
            let (word, rest) = split_word(text);
            match word.to_ascii_lowercase().as_str() {
                "if" | "elif" => collect_condition_vars(rest, &mut names),
                "else" => {
                    let condition = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                    if let Some(condition) = condition.strip_prefix("if") {
                        collect_condition_vars(condition, &mut names);
                    }
                }
                _ => {}
            }
        }
    }
    names
}

fn collect_condition_vars(expr: &str, out: &mut BTreeSet<String>) {
    for token in tokenize(expr) {
        if let Token::Var(name) = token {
            if !name.is_empty() {
                out.insert(name);
            }
        }
    }
}

/// Numeric literal values observed for one variable: `$name = <n>` assignments
/// (in `[Constants]`, `[Key*]` option lists, `[Present]`, ...) and
/// `$name == <n>` / `$name != <n>` comparisons in `if` conditions. Values are
/// normalized (`1.0` → `1`) and sorted, so the same constant written two ways
/// collapses to one option.
pub fn candidate_values(lines: &[IniLine], name: &str) -> BTreeSet<String> {
    let mut values = BTreeSet::new();
    for section in parser::sections(lines) {
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            if text.is_empty() {
                continue;
            }
            let (word, rest) = split_word(text);
            match word.to_ascii_lowercase().as_str() {
                "if" | "elif" => collect_compared_values(rest, name, &mut values),
                "else" => {
                    let condition = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                    if let Some(condition) = condition.strip_prefix("if") {
                        collect_compared_values(condition, name, &mut values);
                    }
                }
                _ => {
                    let Some((lhs, value)) = split_assignment(text) else {
                        continue;
                    };
                    let lhs = lhs.trim();
                    // `[Constants]` writes `global persist $var = n`; every
                    // other section writes the bare `$var = n`.
                    if !lhs.contains('$') {
                        continue;
                    }
                    let variable = normalize_var_name(lhs);
                    if variable == name {
                        // `[Key*]` option lists write `$var = 0, 1, 2`; a
                        // single assignment writes just the one value.
                        for part in value.split(',') {
                            if let Some(number) = normalize_number(part) {
                                values.insert(number);
                            }
                        }
                    }
                }
            }
        }
    }
    values
}

fn collect_compared_values(expr: &str, name: &str, out: &mut BTreeSet<String>) {
    let tokens = tokenize(expr);
    for window in tokens.windows(3) {
        if let [Token::Var(variable), Token::Op(op), Token::Number(number)] = window {
            if variable == name && matches!(op.as_str(), "==" | "!=" | ">=" | "<=" | ">" | "<") {
                out.insert(format_number(*number));
            }
        }
    }
}

/// Harvest human-readable toggle labels written in comment headers directly
/// above click-handler or `[Key*]` blocks — e.g. `k/1.ini`'s
/// `; Row 1: alt 5 - panties variant` right above `$\lindverne_lunabelle\swapkey0`.
pub fn comment_toggle_labels(lines: &[IniLine]) -> HashMap<String, String> {
    let mut labels = HashMap::new();
    let mut pending_label: Option<(usize, String)> = None;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.text.trim();
        if trimmed.is_empty() {
            pending_label = None;
            continue;
        }
        if let Some(body) = trimmed.strip_prefix(';').or_else(|| trimmed.strip_prefix('#')) {
            let body = body.trim();
            // Match `; Row 1: alt 5 - panties variant` or `; alt 5 - skirt`
            if let Some((_, desc)) = body.rsplit_once(" - ") {
                let desc = desc.trim();
                if !desc.is_empty() && desc.len() <= 40 && !desc.contains('=') && !desc.contains('$') {
                    pending_label = Some((idx, title_case_label(desc)));
                }
            }
            continue;
        }

        if let Some((comment_idx, ref label)) = pending_label {
            if idx.saturating_sub(comment_idx) > 8 {
                pending_label = None;
                continue;
            }
            let code = strip_comment(trimmed).trim();
            let lower = code.to_ascii_lowercase();
            if lower.starts_with("if ")
                || lower.starts_with("elif ")
                || lower.starts_with("else")
                || lower.starts_with("endif")
            {
                continue;
            }
            if let Some((lhs, rhs)) = split_assignment(code) {
                let lhs = lhs.trim();
                if lhs.starts_with('$') && !rhs.trim().is_empty() {
                    let var = normalize_var_name(lhs);
                    if !var.is_empty() && !var.starts_with("rowstate") && var != "cy" {
                        labels.entry(var).or_insert_with(|| label.clone());
                        pending_label = None;
                    }
                }
            }
        }
    }

    labels
}

fn title_case_label(raw: &str) -> String {
    raw.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `1.0` / `"1"` → `Some("1")`; anything non-numeric → `None`.
fn normalize_number(value: &str) -> Option<String> {
    let trimmed = value.trim().trim_matches('"').trim_matches('\'');
    trimmed.parse::<f64>().ok().map(format_number)
}

/// Normalize a numeric literal (`1.0` → `1`); `None` when it is not a number.
/// Exposed so the preview can test whether a toggle's live value is discrete.
pub fn numeric_literal(value: &str) -> Option<String> {
    normalize_number(value)
}

fn format_number(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{}", number as i64)
    } else {
        number.to_string()
    }
}

/// Canonical fingerprint of everything a toggle can change about the rendered
/// 3D model: active position/index buffers, resolved colour maps, and active
/// `drawindexed` ranges (with their colour map and recolour pass).
///
/// Data maps (normal / light / material / fx / sheen / mask / glow / …), 1×1
/// null placeholders, 2D UI panel art, and non-visual `vb1`/`vb2`/`vb3`
/// blend/skinning-only swaps are excluded so ONLY toggles that visibly change
/// the 3D model earn a preview control.
#[cfg(test)]
pub fn harvest_signature(harvest: &Harvest) -> Vec<String> {
    harvest_signature_for_resources(harvest, None)
}

/// Like [`harvest_signature`], optionally restricting position/index/texture
/// names to resources that actually exist as file-backed (or compute-sourced)
/// mesh/texture resources in the mod.
pub fn harvest_signature_for_resources(
    harvest: &Harvest,
    known_resources: Option<&HashSet<String>>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(
        harvest.active_positions.len()
            + harvest.active_indices.len()
            + harvest.textures.len()
            + harvest.index_texture.len()
            + harvest.named_textures.len()
            + harvest.draws.len(),
    );

    let hidden = |resource: &str| {
        is_data_texture_name(resource)
            || looks_like_null_texture(resource)
            || looks_like_ui_texture(resource)
    };
    let is_known = |resource: &str| match known_resources {
        Some(set) => {
            set.contains(resource)
                || harvest
                    .compute_sources
                    .get(resource)
                    .is_some_and(|sources| sources.iter().any(|s| set.contains(s)))
        }
        None => true,
    };

    for pos in &harvest.active_positions {
        if !hidden(pos) && is_known(pos) {
            out.push(format!("p:{pos}"));
        }
    }
    for ib in &harvest.active_indices {
        if !hidden(ib) && is_known(ib) {
            out.push(format!("ib:{ib}"));
        }
    }
    for (position, texture) in &harvest.textures {
        if !hidden(texture) && is_known(texture) {
            out.push(format!("t:{position}:{texture}"));
        }
    }
    for (index, texture) in &harvest.index_texture {
        if !hidden(texture) && is_known(texture) {
            out.push(format!("i:{index}:{texture}"));
        }
    }
    for (section, texture) in &harvest.named_textures {
        if !hidden(texture) && is_known(texture) {
            out.push(format!("n:{section}:{texture}"));
        }
    }
    for (index, ranges) in &harvest.draws {
        if !is_known(index) {
            continue;
        }
        for range in ranges {
            let texture = range
                .texture
                .as_deref()
                .filter(|texture| !hidden(texture) && is_known(texture))
                .unwrap_or("");
            out.push(format!(
                "d:{index}:{}:{}:{}:{texture}:{}",
                range.count,
                range.start,
                range.base_vertex,
                range.recolor.as_deref().unwrap_or("")
            ));
        }
    }

    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer the mod's compute shader fills has no file: the geometry the
    /// preview decodes is the file the shader reads (`Sunbringer Lindverne
    /// Bunny`, whose body is drawn from a `…Posed` copy of `…PosLind`).
    #[test]
    fn a_compute_filled_buffer_binds_the_file_it_copies_from() {
        let lines = parser::split_lines(
            "[TextureOverrideBodyPosition]\r\n\
             hash = 9d012702\r\n\
             run = CommandListCSPose\r\n\
             \r\n\
             [CommandListCSPose]\r\n\
             cs-t1 = copy ResourceBodyPosLind\r\n\
             cs-u0 = copy ResourceBodyPosed\r\n\
             run = CustomShaderCSPose\r\n\
             ResourceBodyPosed = copy cs-u0\r\n\
             cs-t1 = null\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = c0975bbf\r\n\
             vb0 = ResourceBodyPosed\r\n\
             vb1 = ResourceBodyTexcoord\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             \r\n\
             [ResourceBodyPosed]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             array = 8\r\n\
             \r\n\
             [ResourceBodyPosLind]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             filename = Buffer/BodyPos_Lind.buf\r\n\
             \r\n\
             [ResourceBodyTexcoord]\r\n\
             type = Buffer\r\n\
             stride = 20\r\n\
             filename = Buffer/BodyTexcoord.buf\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R32_UINT\r\n\
             filename = Buffer/BodyIB.buf\r\n",
        );

        let harvest = harvest(&lines, &state(&[]));
        assert!(harvest.bound_positions.contains("resourcebodyposed"));
        assert!(
            harvest.bound_positions.contains("resourcebodyposlind"),
            "{:?}",
            harvest.bound_positions
        );
        // The shader's other inputs are not positions, and the copy slot itself
        // is not a resource.
        assert!(!harvest.bound_positions.contains("cs-u0"));
    }

    /// ZZMI's importer splits one override over several INIs: the mesh INI binds
    /// the index buffer, the same-named section in the colour INI binds
    /// `Resource\ZZMI\Diffuse`. 3DMigoto merges them by `hash =`, so the preview
    /// must paint the mesh with that colour instead of the neutral material.
    #[test]
    fn a_hash_group_shares_its_colour_with_the_ini_that_draws_the_mesh() {
        let mesh = parser::split_lines(
            "[TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [ResourceBodyAIB]\r\n\
             filename = BodyA.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n",
        );
        let colours = parser::split_lines(
            "[TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceBodyDiffuse\r\n\
             run = CommandList\\ZZMI\\SetTextures\r\n\
             \r\n\
             [ResourceBodyDiffuse]\r\n\
             filename = Body.dds\r\n",
        );

        let mut merged = harvest(&mesh, &state(&[]));
        merged.absorb(harvest(&colours, &state(&[])));
        merged.share_hash_colours();

        assert_eq!(
            merged.texture_for_index("ResourceBodyAIB"),
            Some("resourcebodydiffuse")
        );
        let ranges = merged.draws_for("ResourceBodyAIB").expect("ranges");
        assert!(ranges
            .iter()
            .all(|range| range.texture.as_deref() == Some("resourcebodydiffuse")));
    }

    /// A dump colours the game's own mesh under a condition only the game can
    /// answer (`if !$\SlotFix\is_outline_shader && vs != 8940.22`). The preview
    /// cannot evaluate it, so the colour is kept as a guess and used where a
    /// draw binds nothing else — without it the body renders with a sibling
    /// section's atlas, which samples the wrong sheet over the model.
    #[test]
    fn a_colour_under_an_unevaluable_condition_is_kept_as_a_guess() {
        let lines = parser::split_lines(
            "[TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceCaptured\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             if (!$\\SlotFix\\is_outline_shader) && (vs != 8940.22)\r\n\
             \tResource\\ZZMI\\Diffuse = ref ResourceCaptured\r\n\
             \tib = ResourceBodyAIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             endif\r\n",
        );

        let mut merged = harvest(&lines, &state(&[]));
        merged.share_hash_colours();

        // The group's colour reaches the index buffer either way: bound plainly
        // or guessed from the branch the game would take.
        assert_eq!(
            merged.texture_for_index("ResourceBodyAIB"),
            Some("resourcecaptured")
        );
    }

    /// The user's keys flip a value either directly (`$x = 0, 1`) or through a
    /// command list they run, and both count. A value only `[Present]` or a
    /// command list no key reaches writes is game state, not a control.
    #[test]
    fn keys_and_the_command_lists_they_run_declare_the_controls() {
        let lines = parser::split_lines(
            "[Constants]\r\n\
             global persist $dress = 0\r\n\
             global persist $bear = 0\r\n\
             \r\n\
             [KeyDress]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $dress = 0, 1\r\n\
             run = CommandListCycle\r\n\
             \r\n\
             [CommandListCycle]\r\n\
             $sleeve = 1\r\n\
             $dress = 0\r\n\
             run = CommandListNested\r\n\
             \r\n\
             [CommandListNested]\r\n\
             $collar = 1\r\n\
             \r\n\
             [CommandListSetBear]\r\n\
             $bear = 1\r\n\
             \r\n\
             [Present]\r\n\
             post $mc_visible = 0\r\n",
        );

        let names = key_run_variables(&lines);
        assert!(names.contains("dress"), "{names:?}");
        // A command list the key runs, and one *that* list runs, both count.
        assert!(names.contains("sleeve"), "{names:?}");
        assert!(names.contains("collar"), "{names:?}");
        // No key reaches these: a game-state flag and the menu's own state.
        assert!(!names.contains("bear"), "{names:?}");
        assert!(!names.contains("mc_visible"), "{names:?}");
    }

    #[test]
    fn refuses_a_condition_nested_past_the_depth_bound() {
        let state = state(&[]);

        // `!` and `(` are the only shapes that recurse; a line of either used
        // to overflow the stack (confirmed: STATUS_STACK_OVERFLOW before this
        // bound existed).
        let deep_not = format!("{}1", "!".repeat(100_000));
        assert_eq!(evaluate(&deep_not, &state), Err(ConditionError::TooDeep));

        let deep_parens = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
        assert_eq!(evaluate(&deep_parens, &state), Err(ConditionError::TooDeep));

        // One level short of the bound still parses (62 negations of `1` = true).
        let under_bound = format!("{}1", "!".repeat(MAX_CONDITION_DEPTH - 2));
        assert_eq!(evaluate(&under_bound, &state), Ok(true));

        // Real nesting still parses.
        assert_eq!(evaluate("!(($a == 1 && $b == 0))", &state), Ok(true));
    }

    fn state(pairs: &[(&str, &str)]) -> ToggleState {
        let mut state = ToggleState::default();
        for (name, value) in pairs {
            state.insert(name.to_string(), value.to_string());
        }
        state
    }

    fn lines(text: &str) -> Vec<IniLine> {
        parser::split_lines(text)
    }

    fn range(count: u32, start: u32) -> DrawRange {
        DrawRange {
            count,
            start,
            base_vertex: 0,
            texture: None,
            normal: None,
            recolor: None,
        }
    }

    #[test]
    fn carries_the_modding_studio_recolour_of_each_draw() {
        // Modding Studio wraps every object in a `CommandListMSColor_<id>` call.
        // Dress, Dress2 and Heels can share one atlas and differ only by the
        // pass, so the id has to travel with the draw itself.
        let ini = lines(
            "[CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa]\r\n\
             ResourceMSColorTarget = null\r\n\
             [TextureOverrideEldredaBodyA]\r\n\
             ib = ResourceEldredaBodyAIB\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceMSDiffuseDress\r\n\
             run = CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n\
             drawindexed = 3, 0, 60000\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceMSDiffuseHeels\r\n\
             run = CommandListMSColor_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\r\n\
             drawindexed = 3, 0, 70000\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceMSDiffuseBody\r\n\
             drawindexed = 3, 0, 80000\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest
            .draws
            .get("resourceeldredabodyaib")
            .expect("draw ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(
            ranges[0].recolor.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            ranges[1].recolor.as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        // Binding the next diffuse starts a new material: the previous object's
        // recolour must not leak onto the body's own draw.
        assert_eq!(ranges[2].recolor, None);

        // Only the transform itself carries an id; the tool's menu, reset and
        // save siblings are ordinary command lists.
        assert_eq!(ms_color_id("commandlistmscolorstartup"), None);
        assert_eq!(
            ms_color_id("commandlistmscolor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_reset"),
            None
        );
    }

    #[test]
    fn collects_variables_used_in_conditions() {
        let ini = lines(
            "[CommandListBody]\r\n\
             if $swapkey == 1\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             elif $color != 0\r\n\
             \tvb0 = ResourceBodyTint\r\n\
             endif\r\n\
             [CommandListHair]\r\n\
             else if $hair == 2\r\n\
             \tvb0 = ResourceHairAlt\r\n\
             endif\r\n",
        );

        let names = condition_variables(&ini);
        assert!(names.contains("swapkey"));
        assert!(names.contains("color"));
        assert!(names.contains("hair"));
        // `ResourceBodyAlt` is a binding target, not a condition operand.
        assert!(!names.contains("resourcebodyalt"));
    }

    #[test]
    fn collects_numeric_candidate_values_from_assignments_and_comparisons() {
        let ini = lines(
            "[Constants]\r\n\
             global persist $swapkey = 0\r\n\
             global $mode = 2.0\r\n\
             [KeyToggle]\r\n\
             key = VK_1\r\n\
             type = toggle\r\n\
             $swapkey = 1\r\n\
             $swapkey = 2\r\n\
             $name = \"hair\"\r\n\
             [TextureOverrideBody]\r\n\
             if $swapkey == 3\r\n\
             \tvb0 = ResourceBodyPos3\r\n\
             endif\r\n",
        );

        assert_eq!(
            candidate_values(&ini, "swapkey"),
            ["0", "1", "2", "3"].iter().map(|v| v.to_string()).collect()
        );
        // Fractional and quoted values normalize; only numbers count.
        assert_eq!(
            candidate_values(&ini, "mode"),
            ["2".to_string()].into_iter().collect()
        );
        assert!(candidate_values(&ini, "name").is_empty());
    }

    #[test]
    fn only_key_sections_declare_toggle_variables() {
        let ini = lines(
            "[Constants]\r\n\
             global persist $shoes = 0\r\n\
             global persist $bear = 0\r\n\
             [KeyShoes]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $shoes = 0, 1\r\n\
             [TextureOverrideBear]\r\n\
             if $bear == 1\r\n\
             \tvb0 = ResourceBear\r\n\
             endif\r\n\
             [KeyHair]\r\n\
             key = VK_2\r\n\
             type = cycle\r\n\
             $hair = 0, 1\r\n\
             $hair = 2\r\n",
        );

        let declared = key_toggle_variables(&ini);
        assert!(declared.contains("shoes"));
        assert!(declared.contains("hair"));
        // `[Constants]` persistence and a condition-only flag are not controls.
        assert!(!declared.contains("bear"));
    }

    #[test]
    fn self_toggled_variables_reads_the_slot_menu_idiom() {
        let ini = lines(
            "[Constants]\r\n\
             global persist $jacket = 1\r\n\
             global persist $pagecount = 3\r\n\
             global $bear = 0\r\n\
             [CommandListClickedSlot]\r\n\
             $jacket = 1 - $jacket\r\n\
             $pagecount = $pagecount + 0\r\n\
             $bear = 1\r\n\
             [CommandListDimensions]\r\n\
             $width = $pagecount + 1\r\n\
             $page = $pagecount + 1\r\n",
        );

        let driven = self_toggled_variables(&ini);
        assert!(driven.contains("jacket"));
        assert!(driven.contains("pagecount"));
        // Assigned from another variable's value, not from itself.
        assert!(!driven.contains("width"));
        // Assigned a literal: a flag the mod derives, not a control.
        assert!(!driven.contains("bear"));
        // `$page` must not match the `$pagecount` on the right-hand side: a
        // name is read whole, never as a prefix of a longer variable.
        assert!(!driven.contains("page"));
    }

    #[test]
    fn writes_a_persisted_toggle_in_the_loaders_namespace() {
        let key = user_config_key("Sunna RaceQueen", "resources\\Sunna.ini", None, "$jacket");
        assert_eq!(key, "$\\mods\\sunna racequeen\\resources\\sunna.ini\\jacket");

        let content = "; header\n[Constants]\n$\\mods\\other\\x.ini\\jacket = 1\n";
        let updated = write_user_value(&content, &key, "0").expect("changed");
        assert!(updated.contains("; header"), "keeps comments");
        assert!(
            updated.contains("$\\mods\\other\\x.ini\\jacket = 1"),
            "keeps another mod's value"
        );
        assert!(
            updated.contains(&format!("{key} = 0")),
            "adds the value under [Constants]"
        );

        // Writing the same value again is a no-op, so a save does not rewrite
        // the file for nothing.
        assert!(write_user_value(&updated, &key, "0").is_none());

        // An existing line is replaced in place, whatever its spacing.
        let again = write_user_value(&updated, &key, "1").expect("changed");
        assert!(again.contains(&format!("{key} = 1")));
        assert!(!again.contains(&format!("{key} = 0")));
    }

    #[test]
    fn a_declared_namespace_replaces_the_deployed_path_in_the_key() {
        // `Robin.ini` ships an author's absolute path as its namespace. The
        // loader keys its persisted variables under that name, so a value
        // written under the mod's deployed path reaches the game never.
        let ini = lines(
            "namespace = C:\\Drive\\MIHOYO\\Mods\\_BBB Project_by_LHQ70\\Robin_Tsukuyomi\r\n\
             \r\n\
             [Constants]\r\n\
             global persist $acc = 0\r\n",
        );
        assert_eq!(
            namespace_of(&ini).as_deref(),
            Some("C:\\Drive\\MIHOYO\\Mods\\_BBB Project_by_LHQ70\\Robin_Tsukuyomi")
        );
        assert_eq!(
            user_config_key("Robin_tsukuyomi", "Robin.ini", namespace_of(&ini).as_deref(), "$acc"),
            "$\\c:\\drive\\mihoyo\\mods\\_bbb project_by_lhq70\\robin_tsukuyomi\\acc"
        );

        // A mod without one keeps the deployed-path form.
        let plain = lines("[Constants]\r\nglobal persist $acc = 0\r\n");
        assert_eq!(namespace_of(&plain), None);
        assert_eq!(
            user_config_key("Robin_tsukuyomi", "Robin.ini", namespace_of(&plain).as_deref(), "$acc"),
            "$\\mods\\robin_tsukuyomi\\robin.ini\\acc"
        );
    }

    #[test]
    fn finds_the_ini_that_declares_a_constant() {
        let declaring = lines(
            "[Constants]\r\n\
             global persist $jacket = 1\r\n",
        );
        let other = lines(
            "[Constants]\r\n\
             global persist $hat = 0\r\n",
        );
        assert!(declares_constant(&declaring, "jacket"));
        assert!(declares_constant(&declaring, "$Jacket"));
        assert!(!declares_constant(&other, "jacket"));
    }

    #[test]
    fn harvest_signature_tracks_which_variant_is_drawn() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if $swapkey == 0\r\n\
             \tvb0 = ResourceBodyBase\r\n\
             \tib = ResourceBodyBaseIB\r\n\
             \tdrawindexed = 30, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             \tib = ResourceBodyAltIB\r\n\
             \tdrawindexed = 60, 0, 0\r\n\
             endif\r\n",
        );

        let base = harvest(&ini, &state(&[("swapkey", "0")]));
        let alt = harvest(&ini, &state(&[("swapkey", "1")]));
        assert_ne!(harvest_signature(&base), harvest_signature(&alt));

        // A variable nothing on screen depends on leaves the fingerprint alone.
        let other = harvest(&ini, &state(&[("swapkey", "0"), ("unused", "1")]));
        assert_eq!(harvest_signature(&base), harvest_signature(&other));
    }

    #[test]
    fn collects_comma_separated_option_lists() {
        let ini = lines(
            "[KeyCycle]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $swapkey = 0, 1, 2\r\n",
        );

        assert_eq!(
            candidate_values(&ini, "swapkey"),
            ["0", "1", "2"].iter().map(|v| v.to_string()).collect()
        );
    }

    #[test]
    fn harvest_signature_ignores_data_map_only_changes() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ps-t0 = ResourceBodyDiffuse\r\n\
             if $glow == 1\r\n\
             \tps-t9 = ResourceBodyNormalMap\r\n\
             endif\r\n",
        );

        let base = harvest(&ini, &state(&[("glow", "0")]));
        let glow = harvest(&ini, &state(&[("glow", "1")]));
        // The normal map is bound on an active path but never rendered.
        assert!(glow.active.contains("resourcebodynormalmap"));
        assert_eq!(harvest_signature(&base), harvest_signature(&glow));
    }

    #[test]
    fn harvest_signature_tracks_a_colour_map_swap() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             if $color == 0\r\n\
             \tps-t0 = ResourceBodyDiffuseA\r\n\
             else\r\n\
             \tps-t0 = ResourceBodyDiffuseB\r\n\
             endif\r\n",
        );

        let a = harvest(&ini, &state(&[("color", "0")]));
        let b = harvest(&ini, &state(&[("color", "1")]));
        assert_ne!(harvest_signature(&a), harvest_signature(&b));
    }

    #[test]
    fn set_overrides_any_existing_value() {
        let mut state = state(&[("swapkey", "0")]);
        state.set("SwapKey", "2");
        assert_eq!(state.value("swapkey"), Some("2"));
    }

    #[test]
    fn evaluates_simple_comparisons() {
        let saved = state(&[("swapkey", "1")]);

        assert_eq!(evaluate("$swapkey == 1", &saved), Ok(true));
        assert_eq!(evaluate("$swapkey != 1", &saved), Ok(false));
        assert_eq!(evaluate("$swapkey", &saved), Ok(true));
        // A variable with no saved value defaults to off (0).
        assert_eq!(evaluate("$missing == 1", &saved), Ok(false));
        // A bare name nothing defines stays undecided.
        assert_eq!(
            evaluate("DRAW_TYPE == 1", &saved),
            Err(ConditionError::Undecided)
        );
        // The same comparison decides once the state carries the system value,
        // which is how a dump's `if DRAW_TYPE == 1` branch is picked.
        let seeded = state(&[("draw_type", "1")]);
        assert_eq!(evaluate("DRAW_TYPE == 1", &seeded), Ok(true));
        assert_eq!(evaluate("DRAW_TYPE == 2 || DRAW_TYPE == 4", &seeded), Ok(false));
    }

    #[test]
    fn evaluates_boolean_operators() {
        let state = state(&[("a", "1"), ("b", "0")]);

        assert_eq!(evaluate("$a == 1 && $b == 0", &state), Ok(true));
        assert_eq!(evaluate("$a == 2 || $b == 0", &state), Ok(true));
        assert_eq!(evaluate("$a == 1 && $b == 1", &state), Ok(false));
        assert_eq!(evaluate("!$b", &state), Ok(true));
    }

    #[test]
    fn replays_present_derived_toggles() {
        // A menu-driven mod: the persistent selectors have defaults, but the
        // `drawindexed` guards are only set by `[Present]`.
        let ini = lines(
            "[Constants]\r\n\
             global persist $outfit = 1\r\n\
             global persist $sleeves = 0\r\n\
             global persist $sleeves_on = 0\r\n\
             global persist $sleeves_off = 0\r\n\
             \r\n\
             [Present]\r\n\
             if $outfit == 1\r\n\
             \t$sleeves_on = 1\r\n\
             \t$sleeves_off = 0\r\n\
             elif $outfit == 2\r\n\
             \t$sleeves_on = 0\r\n\
             \t$sleeves_off = 1\r\n\
             endif\r\n\
             if $sleeves == 0\r\n\
             \t$sleeves_on = 0\r\n\
             endif\r\n\
             $dt = time - $ts\r\n\
             post $outfit = 0\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             ib = ResourceBody\r\n\
             drawindexed = 3, 0, 0\r\n\
             if $sleeves_off == 1\r\n\
             \tdrawindexed = 6, 3, 0\r\n\
             endif\r\n",
        );

        let mut state = ToggleState::default();
        collect_defaults(&ini, &mut state);
        apply_present_assignments(&ini, &mut state);

        assert_eq!(state.value("sleeves_on"), Some("0"));
        assert_eq!(state.value("sleeves_off"), Some("0"));
        // `post` writes happen after the frame; they must not leak in.
        assert_eq!(state.value("outfit"), Some("1"));
        // Time arithmetic is not guessed.
        assert_eq!(state.value("dt"), None);

        let harvested = harvest(&ini, &state);
        let ranges = harvested.draws_for("resourcebody").expect("draw ranges");
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].count, 3);
    }

    #[test]
    fn hides_resources_only_bound_in_false_branches() {
        let state = state(&[("swapkey", "0")]);
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyBase\r\n\
             ps-t0 = ResourceBodyBaseDiffuse\r\n\
             if $swapkey == 1\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             \tps-t0 = ResourceBodyAltDiffuse\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        assert!(harvest.active.contains("resourcebodybase"));
        assert!(harvest.inactive.contains("resourcebodyalt"));
        assert!(harvest.hides("ResourceBodyAlt"));
        assert!(!harvest.hides("ResourceBodyBase"));
        assert_eq!(
            harvest.texture_for("ResourceBodyBase"),
            Some("resourcebodybasediffuse")
        );
    }

    #[test]
    fn evaluates_else_if_chains() {
        let state = state(&[("swapvar", "3")]);
        let ini = lines(
            "[CommandListPosition]\r\n\
             if $swapvar == 0\r\n\
             \tvb0 = ResourceBodyPos0\r\n\
             else if $swapvar == 1\r\n\
             \tvb0 = ResourceBodyPos1\r\n\
             else if $swapvar == 3\r\n\
             \tvb0 = ResourceBodyPos3\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosElse\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        assert!(harvest.active.contains("resourcebodypos3"));
        assert!(harvest.hides("ResourceBodyPos0"));
        assert!(harvest.hides("ResourceBodyPos1"));
        // The tail `else` is never reached because the third branch matched.
        assert!(!harvest.active.contains("resourcebodyposelse"));
    }

    #[test]
    fn keeps_parts_when_the_variant_condition_is_unevaluable() {
        let state = state(&[("swapkey", "0")]);
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if DRAW_TYPE == 2\r\n\
             \tvb1 = ResourceBodyTexcoord\r\n\
             elif DRAW_TYPE == 1\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        // `DRAW_TYPE` is a system value: the branch is unknown, so the
        // bindings sit in `inactive` but are never excluded.
        assert!(harvest.inactive.contains("resourcebodyalt"));
        assert!(!harvest.excluded.contains("resourcebodyalt"));
        assert!(!harvest.hides("ResourceBodyAlt"));
    }

    #[test]
    fn links_index_sections_to_the_resolved_diffuse() {
        let state = state(&[("color", "0")]);
        let ini = lines(
            "[CommandListBodyDiffuse]\r\n\
             if $color == 0\r\n\
             \tResource\\ZZMI\\Diffuse = ref ResourceBody.Base\r\n\
             endif\r\n\
             [TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyAIB\r\n\
             run = CommandListBodyDiffuse\r\n",
        );

        let harvest = harvest(&ini, &state);
        assert!(harvest.links.contains(&(
            "resourcebodyaib".to_string(),
            "resourcebody.base".to_string()
        )));
    }

    #[test]
    fn resolves_the_zzmi_short_diffuse_alias() {
        let ini = lines(
            "[TextureOverrideBellelegsA]\r\n\
             ib = ResourceBellelegsAIB\r\n\
             Resource\\ZZMI\\D = ref ResourceBellebodyADiffuse\r\n\
             run = CommandListBellelegsdraw\r\n\
             [CommandListBellelegsdraw]\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceBellelegsAIB"),
            Some("resourcebellebodyadiffuse")
        );
    }

    #[test]
    fn treats_a_null_placeholder_as_no_colour() {
        // Ye binds a 1×1 `ResourceNullTexture` to the unused `ps-t9` glow slot in
        // the mesh INI while the same section name gets its real diffuse from the
        // texture-only INI. The placeholder must not be recorded, or it would
        // overwrite the good diffuse when the two harvests are merged.
        let texture_only = lines(
            "[TextureOverride马尾A]\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceDiffuseB\r\n",
        );
        let mesh = lines(
            "[TextureOverride马尾A]\r\n\
             ib = Resource马尾AIB\r\n\
             ps-t9 = ResourceNullTexture\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let mut merged = harvest(&texture_only, &ToggleState::default());
        merged.absorb(harvest(&mesh, &ToggleState::default()));

        assert_eq!(
            merged
                .named_textures
                .get("textureoverride马尾a")
                .map(String::as_str),
            Some("resourcediffuseb")
        );
        // A lone placeholder never becomes an index colour either.
        assert_eq!(merged.texture_for_index("Resource马尾AIB"), None);
    }

    #[test]
    fn records_the_section_that_supplied_each_index_colour_map() {
        let ini = lines(
            "[TextureOverride981]\r\n\
             ib = Resource981AIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             [TextureOverrideD800]\r\n\
             vb0 = ResourceD800Position\r\n\
             ib = ResourceD800AIB\r\n\
             ps-t0 = ResourceD800Diffuse\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceD800AIB"),
            Some("resourced800diffuse")
        );
        assert_eq!(
            harvest
                .index_texture_section
                .get("resourced800aib")
                .map(String::as_str),
            Some("textureoverrided800")
        );
        // A section with no texture binding must not claim one.
        assert_eq!(harvest.texture_for_index("Resource981AIB"), None);
    }

    #[test]
    fn picks_the_last_colour_binding_on_any_texture_slot() {
        let ini = lines(
            // Seed binds its diffuse on `ps-t3` and rebinds it per sub-draw;
            // the final active binding is the colour the game paints with.
            "[TextureOverrideSeedBody]\r\n\
             ib = ResourceSeedBodyIB\r\n\
             ps-t3 = ResourceSeedSwimsuit3\r\n\
             ps-t3 = ResourceSeedSwimsuit4\r\n\
             ps-t4 = ResourceSeedBodyNormal\r\n\
             ps-t5 = ResourceSeedBodyLight\r\n\
             drawindexed = 3, 0, 0\r\n\
             [TextureOverrideSeedHair]\r\n\
             ib = ResourceSeedHairIB\r\n\
             ps-t4 = ResourceSeedHairNormal\r\n\
             ps-t5 = ResourceSeedHairLight\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceSeedBodyIB"),
            Some("resourceseedswimsuit4")
        );
        // A lone data map is never a colour source.
        assert_eq!(harvest.texture_for_index("ResourceSeedHairIB"), None);
    }

    /// Coolnny names its material map `ResourceBodyMaterial` (no `Map`
    /// suffix) and binds all four maps of a sub-draw on `ps-t[Filter…]` slots.
    /// Counting the material map as the colour painted every part with it.
    #[test]
    fn a_material_map_without_the_map_suffix_is_not_a_colour() {
        let ini = lines(
            "[TextureOverrideDracaeneDressB]\r\n\
             ib = ResourceDracaeneDressBIB\r\n\
             ps-t[FilterDracaeneDressBDiffuse] = ref ResourceBodyDiffuse\r\n\
             ps-t[FilterDracaeneDressBNormalMap] = ref ResourceBodyNormal\r\n\
             ps-t[FilterDracaeneDressBLightMap] = ref ResourceBodyLight\r\n\
             ps-t[FilterDracaeneDressBMaterialMap] = ref ResourceBodyMaterial\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceDracaeneDressBIB"),
            Some("resourcebodydiffuse")
        );
    }

    /// A colour sheet whose name also says "material" stays colour: only the
    /// kind word decides, which is what keeps `ResourceBodyMaterial` a data map
    /// while `ResourceBodyMaterialDiffuse` remains the sheet.
    #[test]
    fn a_colour_sheet_named_after_material_stays_colour() {
        let ini = lines(
            "[TextureOverrideSheet]\r\n\
             ib = ResourceSheetIB\r\n\
             ps-t2 = ResourceBodyMaterialDiffuse\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceSheetIB"),
            Some("resourcebodymaterialdiffuse")
        );
    }

    #[test]
    fn records_the_colour_map_bound_at_each_draw() {
        // A merged mod draws the third-party hair, then switches to a captured
        // game texture for the cape draw, then switches back. Each range must
        // carry the texture that was bound when it was submitted.
        let ini = lines(
            "[TextureOverrideHair]\r\n\
             ib = ResourceHairAIB\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceHairDiffuse\r\n\
             drawindexed = 100, 0, 0\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceOGHairDiffuse\r\n\
             drawindexed = 50, 100, 0\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceHairDiffuse\r\n\
             drawindexed = 25, 150, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest.draws_for("ResourceHairAIB").expect("ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0].texture.as_deref(), Some("resourcehairdiffuse"));
        assert_eq!(ranges[1].texture.as_deref(), Some("resourceoghairdiffuse"));
        assert_eq!(ranges[2].texture.as_deref(), Some("resourcehairdiffuse"));
    }

    #[test]
    fn records_the_ps_t3_colour_bound_at_each_draw() {
        // Seed swaps `ps-t3` between sub-draws: the scooter is painted with
        // `che.dds`, then the body with `body.dds`. Each range must keep the
        // map that was bound when it was submitted instead of inheriting the
        // section's final binding.
        let ini = lines(
            "[TextureOverrideVehicle]\r\n\
             ib = ResourceVehicleIB\r\n\
             ps-t3 = ResourceCheDiffuse\r\n\
             drawindexed = 19425, 561612, 0\r\n\
             ps-t3 = ResourceBodyDiffuse\r\n\
             ps-t4 = ResourceBodyNormal\r\n\
             drawindexed = 503742, 0, 0\r\n\
             drawindexed = 57870, 503742, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest.draws_for("ResourceVehicleIB").expect("ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0].texture.as_deref(), Some("resourcechediffuse"));
        assert_eq!(ranges[1].texture.as_deref(), Some("resourcebodydiffuse"));
        assert_eq!(ranges[2].texture.as_deref(), Some("resourcebodydiffuse"));
    }

    #[test]
    fn follows_run_targets_without_a_commandlist_prefix() {
        // Seed submits its cloth ranges from `CustomShaderTransparency_*`
        // sections. Only accepting `CommandList*` targets silently dropped
        // every outfit draw while keeping the body's skin draws.
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             ib = ResourceBodyIB\r\n\
             ps-t3 = ResourceBodyDiffuse\r\n\
             drawindexed = 3, 0, 0\r\n\
             run = CustomShaderTransparency_14\r\n\
             [CustomShaderTransparency_14]\r\n\
             blend = ADD BLEND_FACTOR INV_BLEND_FACTOR\r\n\
             handling = skip\r\n\
             drawindexed = 25884, 973287, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest.draws_for("ResourceBodyIB").expect("ranges");
        assert!(ranges
            .iter()
            .any(|range| range.count == 25884 && range.start == 973287));
    }

    #[test]
    fn collects_draw_ranges_from_active_drawindexed_lines() {
        let state = state(&[("apron", "0"), ("leotard", "1")]);
        let ini = lines(
            "[TextureOverrideTop]\r\n\
             hash = abc\r\n\
             ib = ResourceTopIB\r\n\
             if $apron == 0\r\n\
             \tdrawindexed = 7173, 0, 0\r\n\
             endif\r\n\
             if $leotard == 0\r\n\
             \tdrawindexed = 42390, 57801, 0\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        assert_eq!(
            harvest.draws_for("ResourceTopIB"),
            Some(&[range(7173, 0)][..])
        );
    }

    #[test]
    fn an_ib_whose_draws_are_all_disabled_has_no_ranges() {
        let state = state(&[("apron", "0")]);
        let ini = lines(
            "[TextureOverrideTop]\r\n\
             hash = abc\r\n\
             ib = ResourceTopIB\r\n\
             if $apron == 1\r\n\
             \tdrawindexed = 7173, 0, 0\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        // Explicitly empty, not `None`: `None` means "no drawindexed at all,
        // draw the whole buffer", which would show the disabled variant.
        assert_eq!(harvest.draws_for("ResourceTopIB"), Some(&[][..]));
    }

    #[test]
    fn reads_resource_names_with_transfer_prefixes() {
        assert_eq!(
            resource_name("ref ResourceBody.Base"),
            Some("resourcebody.base".to_string())
        );
        assert_eq!(
            resource_name("copy ResourceTop.Position"),
            Some("resourcetop.position".to_string())
        );
        assert_eq!(
            resource_name("ResourcePlain"),
            Some("resourceplain".to_string())
        );
        assert_eq!(resource_name("null"), None);
    }

    #[test]
    fn reads_saved_values_from_the_user_config_namespace() {
        let dir = std::env::temp_dir().join(format!("zzmm-toggle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        std::fs::write(
            dir.join("d3dx_user.ini"),
            "; AUTOMATICALLY GENERATED FILE\r\n[Constants]\r\n\
             $\\mods\\ellen swimsuit\\mod.ini\\swapkey = 2\r\n\
             $\\mods\\other mod\\mod.ini\\swapkey = 0\r\n",
        )
        .expect("write user config");

        let state = read_toggle_state(&[dir.clone()], "Ellen Swimsuit", &[]);
        assert!(state.from_user_config);
        assert_eq!(state.value("swapkey"), Some("2"));

        // A value keyed under the mod's declared namespace is this mod's, even
        // though the folder name never appears in the key.
        std::fs::write(
            dir.join("d3dx_user.ini"),
            "; AUTOMATICALLY GENERATED FILE\r\n[Constants]\r\n\
             $\\c:\\drive\\mihoyo\\mods\\_bbb project_by_lhq70\\robin_tsukuyomi\\acc = 1\r\n\
             $\\some other namespace\\acc = 3\r\n",
        )
        .expect("write user config");
        let state = read_toggle_state(
            &[dir.clone()],
            "Robin_tsukuyomi",
            &["C:\\Drive\\MIHOYO\\Mods\\_BBB Project_by_LHQ70\\Robin_Tsukuyomi".to_string()],
        );
        assert_eq!(state.value("acc"), Some("1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tracks_bound_resources_and_clears_null_index_slots() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = null\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = ResourceBodyBIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());

        // A resource on any binding line is "bound"; a declared-only resource
        // would be absent.
        assert!(harvest.bound_positions.contains("resourcebodyposition"));
        assert!(harvest.bound_indices.contains("resourcebodyaib"));
        assert!(harvest.bound_indices.contains("resourcebodybib"));
        assert!(harvest.cleared.contains("ib"));

        // The draw between `ib = null` and the next binding belongs to no IB,
        // so it must not clone BodyAIB's ranges.
        assert_eq!(
            harvest.draws_for("ResourceBodyAIB"),
            Some(&[range(3, 0)][..])
        );
        assert_eq!(
            harvest.draws_for("ResourceBodyBIB"),
            Some(&[range(3, 0)][..])
        );
    }

    #[test]
    fn omits_only_commented_draws_whose_hash_is_skipped() {
        // S11 shape: the replacement draws for B and C are commented out and
        // the shared hash sets `handling = skip`, so the game draws only A.
        let skipped = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let skipped_harvest = harvest(&skipped, &ToggleState::default());
        assert!(skipped_harvest.omits_index_draw("ResourceBodyBIB"));
        // A live draw is never an omission, commented or not.
        assert!(!skipped_harvest.omits_index_draw("ResourceBodyAIB"));
        assert!(skipped_harvest
            .disabled_draw_sections
            .contains_key("resourcebodybib"));

        // `#` is a comment prefix too; it must disable the draw the same way.
        let hash_comment = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             # drawindexed = 9123, 0, 0\r\n",
        );
        let hash_comment_harvest = harvest(&hash_comment, &ToggleState::default());
        assert!(hash_comment_harvest.omits_index_draw("ResourceBodyBIB"));

        // Without `handling = skip` the game still submits the draw, so a
        // commented line keeps the whole-buffer fallback.
        let not_skipped = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let not_skipped_harvest = harvest(&not_skipped, &ToggleState::default());
        assert!(!not_skipped_harvest.omits_index_draw("ResourceBodyBIB"));

        // `drawindexed = auto` redraws the whole bound buffer, so the group
        // does submit the part even though its hash is skipped.
        let auto = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             drawindexed = auto\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let auto_harvest = harvest(&auto, &ToggleState::default());
        assert!(!auto_harvest.omits_index_draw("ResourceBodyBIB"));

        // A skipped hash with no commented draw at all fails open.
        let no_comment = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n",
        );
        let no_comment_harvest = harvest(&no_comment, &ToggleState::default());
        assert!(!no_comment_harvest.omits_index_draw("ResourceBodyBIB"));

        // A `handling = skip` inside a branch the saved state does not take
        // leaves the original draw in place, so the part is kept.
        let conditional = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             if $hide == 1\r\n\
             handling = skip\r\n\
             endif\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let state = state(&[("hide", "0")]);
        let conditional_harvest = harvest(&conditional, &state);
        assert!(!conditional_harvest.omits_index_draw("ResourceBodyBIB"));
    }

    #[test]
    fn matches_bound_aliases_by_component_core() {
        let bound: HashSet<String> = ["resourceoutfitvb".to_string()].into_iter().collect();
        assert!(binds_like(&bound, "ResourceOutfitPosition"));
        assert!(!binds_like(&bound, "ResourceHairPosition"));

        // An unparseable alias fails open so no part is ever lost.
        let unparseable: HashSet<String> =
            ["resourceposition981".to_string()].into_iter().collect();
        assert!(binds_like(&unparseable, "Resource981"));
    }

    #[test]
    fn resolves_diffuse_slots_for_other_importers() {
        let ini = lines(
            "[TextureOverrideWWMI]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyIB\r\n\
             Resource\\WWMI\\Diffuse = ref ResourceBodyDiffuse\r\n\
             drawindexed = 30, 0, 0\r\n",
        );
        let harvested = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvested.texture_for_index("ResourceBodyIB"),
            Some("resourcebodydiffuse")
        );
    }

    #[test]
    fn resolves_section_variable_arguments_in_drawindexed() {
        // Modding Studio opacity rewrites `drawindexed = N, S, 0` into
        // `$ms_opacity_count = N` / `$ms_opacity_first = S` / `drawindexed = $ms_opacity_count, $ms_opacity_first, 0`.
        // Inactive branches must not overwrite the variables, and `post $...`
        // must not mutate state while the section runs.
        let ini = lines(
            "[Constants]\r\n\
             global $ms_opacity_count = 0\r\n\
             global $ms_opacity_first = 0\r\n\
             global $toggle = 0\r\n\
             \r\n\
             [CommandListSetSecond]\r\n\
             local $next_count = 60\r\n\
             $ms_opacity_count = $next_count\r\n\
             $ms_opacity_first = 30\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             ib = ResourceBodyAIB\r\n\
             $ms_opacity_count = 30\r\n\
             $ms_opacity_first = 0\r\n\
             drawindexed = $ms_opacity_count, $ms_opacity_first, 0\r\n\
             if $toggle == 1\r\n\
             $ms_opacity_count = 999\r\n\
             drawindexed = $ms_opacity_count, $ms_opacity_first, 0\r\n\
             endif\r\n\
             run = CommandListSetSecond\r\n\
             post $ms_opacity_count = 0\r\n\
             if $ms_opacity_count == 60\r\n\
             drawindexed = $ms_opacity_count, $ms_opacity_first, 0\r\n\
             endif\r\n",
        );
        let mut defaults = ToggleState::default();
        collect_defaults(&ini, &mut defaults);
        let harvested = harvest(&ini, &defaults);
        let ranges = harvested
            .draws_for("ResourceBodyAIB")
            .expect("variable drawindexed ranges");
        assert_eq!(ranges.len(), 2);
        assert_eq!((ranges[0].count, ranges[0].start), (30, 0));
        assert_eq!((ranges[1].count, ranges[1].start), (60, 30));
    }
}
