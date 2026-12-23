use super::*;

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
    /// Vertex stride declared on a compute-shader output buffer (e.g.
    /// `[Resource608]` `stride = 40`), mapped to the file-backed input position
    /// buffer (`[Resource642]` declared `R32_UINT stride = 4`).
    compute_strides: BTreeMap<String, usize>,
    /// Compute-shader morph specs (`rest + delta * weights -> output`).
    morph_specs: Vec<ComputeMorphSpec>,
    /// `[CustomShader*]` sections that set `cull = front` (inverted-hull
    /// outline/rim shells that re-draw the whole body inverted and must not be
    /// stacked as duplicate front-facing geometry in the preview).
    front_culled_shaders: HashSet<String>,
    /// `[CustomShader*]` sections that render translucent/sheer passes
    /// (`depth_write_mask = zero`, non-front-culled, non-2D-overlay).
    translucent_shaders: HashSet<String>,
    /// Colour/normal/light/material bindings a command list inherits from the
    /// section that calls it, for fallback walks when a caller branch was
    /// unevaluable.
    command_contexts: HashMap<String, (Option<String>, Option<String>, Option<String>, Option<String>)>,
}

/// True when `key` (already lower-cased) binds an importer-scoped slot
/// (`Resource\ZZMI\Diffuse`, `Resource\GIMI\Diffuse`, `Resource\WWMI\D`,
/// `Resource\ZZMI\NormalMap`, ...). Excludes `ShaderFixes` 2D help/overlay
/// slots (`Resource\ShaderFixes\help.ini\...`).
pub(super) fn importer_slot<'a>(key: &'a str) -> Option<&'a str> {
    let rest = key
        .strip_prefix("resource\\")
        .or_else(|| key.strip_prefix("resource/"))?;
    let (namespace, slot) = rest.split_once(['\\', '/'])?;
    let ns = namespace.trim();
    if ns.is_empty() || ns.eq_ignore_ascii_case("shaderfixes") {
        return None;
    }
    Some(slot.trim())
}

pub(super) fn is_importer_diffuse_slot(key: &str) -> bool {
    importer_slot(key).is_some_and(|slot| matches!(slot, "diffuse" | "d" | "albedo" | "basecolor"))
}

pub(super) fn is_importer_normal_slot(key: &str) -> bool {
    importer_slot(key).is_some_and(|slot| matches!(slot, "normalmap" | "normal" | "nrm" | "n"))
}

pub(super) fn is_importer_lightmap_slot(key: &str) -> bool {
    importer_slot(key).is_some_and(|slot| matches!(slot, "lightmap" | "light" | "lm"))
}

pub(super) fn is_importer_materialmap_slot(key: &str) -> bool {
    importer_slot(key).is_some_and(|slot| {
        matches!(
            slot,
            "materialmap" | "material" | "mm" | "orm" | "arm" | "mrao" | "metalmap"
        )
    })
}

/// True when a `[CustomShader*]` draws an inverted-hull outline/rim shell
/// (`cull = front`), which re-submits the body mesh flipped inside-out.
pub(super) fn is_front_culled_shader(name: &str, settings: &[String]) -> bool {
    if !name.starts_with("customshader") {
        return false;
    }
    settings.iter().any(|line| {
        split_assignment(line).is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("cull") && v.trim().eq_ignore_ascii_case("front")
        })
    })
}

/// True when a `[CustomShader*]` disables depth writes (`depth_write_mask = ZERO`)
/// for translucent/sheer cloth passes without being an inverted-hull outline or
/// 2D screen overlay.
pub(super) fn is_translucent_shader(name: &str, settings: &[String]) -> bool {
    if !name.starts_with("customshader")
        || is_2d_overlay_section(name, settings)
        || is_front_culled_shader(name, settings)
    {
        return false;
    }
    settings.iter().any(|line| {
        split_assignment(line).is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("depth_write_mask")
                && (v.trim().eq_ignore_ascii_case("zero") || v.trim() == "0")
        })
    })
}

/// True when a section draws a 2D screen-space UI overlay (`o0 = set_viewport bb`,
/// `draw = 4, 0`, `topology = triangle_strip` with no mesh/override bindings).
/// These are in-game toggle panels/help menus (like `k/1.ini` `[CustomShaderDraw]`),
/// never 3D character geometry, and must not pollute the harvest or leak UI flags
/// into preview toggles.
pub(super) fn is_2d_overlay_section(name: &str, settings: &[String]) -> bool {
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

pub(super) fn line_has_render_effect(text: &str) -> bool {
    let (word, _) = split_word(text);
    let lower = word.to_ascii_lowercase();
    if lower == DISABLED_DRAW_MARKER.to_ascii_lowercase()
        || lower == "drawindexed"
        || lower == "drawindexedinstanced"
    {
        return true;
    }

    let Some((key, _)) = split_assignment(text) else {
        return false;
    };
    let key = key.trim().to_ascii_lowercase();
    matches!(key.as_str(), "hash" | "handling" | "this")
        || is_importer_diffuse_slot(&key)
        || is_importer_normal_slot(&key)
        || is_importer_lightmap_slot(&key)
        || is_importer_materialmap_slot(&key)
        || slot_kind(&key).is_some()
}

pub(super) fn find_render_sections(sections: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut direct: HashSet<&str> = HashSet::new();
    let mut callers: HashMap<&str, Vec<&str>> = HashMap::new();
    let overlay: HashSet<&str> = sections
        .iter()
        .filter(|(name, settings)| {
            is_2d_overlay_section(name, settings) || is_front_culled_shader(name, settings)
        })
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
    let compute_strides = compute_source_strides(&sections, &compute_sources);
    let morph_specs = compute_morph_specs(&sections);
    let front_culled_shaders: HashSet<String> = sections
        .iter()
        .filter(|(name, settings)| is_front_culled_shader(name, settings))
        .map(|(name, _)| name.clone())
        .collect();
    let translucent_shaders: HashSet<String> = sections
        .iter()
        .filter(|(name, settings)| is_translucent_shader(name, settings))
        .map(|(name, _)| name.clone())
        .collect();
    let command_contexts = collect_command_contexts(&sections);

    HarvestSource {
        sections,
        render_sections,
        compute_sources,
        compute_strides,
        morph_specs,
        front_culled_shaders,
        translucent_shaders,
        command_contexts,
    }
}

/// Inherit a real vertex stride (>= 12 bytes) from a compute shader's output
/// `RWBuffer` onto the file-backed input buffer it reads (which mods often
/// declare as `R32_UINT stride = 4` so HLSL can index raw uint words).
fn compute_source_strides(
    sections: &BTreeMap<String, Vec<String>>,
    compute_sources: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for (output, inputs) in compute_sources {
        let stride = sections.get(output).and_then(|settings| {
            settings.iter().find_map(|line| {
                let (k, v) = split_assignment(line)?;
                if k.trim().eq_ignore_ascii_case("stride") {
                    v.trim().parse::<usize>().ok().filter(|&s| s >= 12)
                } else {
                    None
                }
            })
        });
        let Some(stride) = stride else {
            continue;
        };
        for input in inputs {
            out.entry(input.clone()).or_insert(stride);
        }
    }
    out
}

/// Extract compute-shader vertex morph passes (`rest + delta * weights -> output`)
/// from `[CustomShader*]` sections that bind `cs`, `cs-t0`, `cs-t1`, `cs-u0`
/// and write `xN`/`yN`/`zN`/`wN` shader constants before `dispatch`.
fn compute_morph_specs(sections: &BTreeMap<String, Vec<String>>) -> Vec<ComputeMorphSpec> {
    let mut specs = Vec::new();
    for (name, settings) in sections {
        if !name.starts_with("customshader") {
            continue;
        }
        let has_cs = settings.iter().any(|line| is_setting(line, "cs"));
        if !has_cs {
            continue;
        }
        let mut rest: Option<String> = None;
        let mut delta: Option<String> = None;
        let mut output: Option<String> = None;
        let mut regs: BTreeMap<u32, [Option<String>; 4]> = BTreeMap::new();

        for line in settings {
            let (word, _) = split_word(line);
            if word.eq_ignore_ascii_case("dispatch") {
                break;
            }
            let Some((lhs, rhs)) = split_assignment(line) else {
                continue;
            };
            let key = lhs.trim().to_ascii_lowercase();
            match key.as_str() {
                "cs-t0" => {
                    if let Some(target) = compute_ref_or_copy_target(line) {
                        rest = Some(target);
                    }
                }
                "cs-t1" => {
                    if let Some(target) = compute_ref_or_copy_target(line) {
                        delta = Some(target);
                    }
                }
                "cs-u0" => {
                    if let Some(target) = compute_ref_or_copy_target(line) {
                        output = Some(target);
                    }
                }
                _ => {
                    if key.len() >= 2 {
                        let lane = match key.as_bytes()[0] {
                            b'x' => Some(0usize),
                            b'y' => Some(1usize),
                            b'z' => Some(2usize),
                            b'w' => Some(3usize),
                            _ => None,
                        };
                        if let (Some(lane), Ok(reg)) = (lane, key[1..].parse::<u32>()) {
                            let val = rhs.trim();
                            if !val.is_empty() {
                                regs.entry(reg).or_insert([None, None, None, None])[lane] =
                                    Some(val.to_string());
                            }
                        }
                    }
                }
            }
        }

        let (Some(rest_buffer), Some(delta_buffer), Some(output_buffer)) = (rest, delta, output)
        else {
            continue;
        };
        if rest_buffer == delta_buffer || rest_buffer == output_buffer {
            continue;
        }
        let Some((_, weight_exprs)) = regs
            .into_iter()
            .max_by_key(|(_, lanes)| lanes.iter().filter(|l| l.is_some()).count())
        else {
            continue;
        };
        if weight_exprs.iter().all(Option::is_none) {
            continue;
        }
        specs.push(ComputeMorphSpec {
            output_buffer,
            rest_buffer,
            delta_buffer,
            weight_exprs,
        });
    }
    specs
}

/// Scan every section in order, following `run = CommandList…` calls even
/// through branches the preview cannot evaluate, and remember the colour/normal
/// bindings in effect when each command list is invoked. Top-level walks of
/// helper command lists use them as their starting context so a draw inside a
/// helper keeps the material its caller bound.
fn collect_command_contexts(
    sections: &BTreeMap<String, Vec<String>>,
) -> HashMap<String, (Option<String>, Option<String>, Option<String>, Option<String>)> {
    fn scan(
        settings: &[String],
        sections: &BTreeMap<String, Vec<String>>,
        diffuse: &mut Option<String>,
        normal: &mut Option<String>,
        lightmap: &mut Option<String>,
        materialmap: &mut Option<String>,
        out: &mut HashMap<String, (Option<String>, Option<String>, Option<String>, Option<String>)>,
        stack: &mut HashSet<String>,
    ) {
        for text in settings {
            let (word, rest) = split_word(text);
            if word.eq_ignore_ascii_case("run") {
                let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                let Some(target) = command_list_name(rest) else {
                    continue;
                };
                if let Some(callee) = sections.get(&target) {
                    if !stack.insert(target.clone()) {
                        continue;
                    }
                    if diffuse.is_some()
                        || normal.is_some()
                        || lightmap.is_some()
                        || materialmap.is_some()
                    {
                        let entry = out.entry(target.clone()).or_insert((None, None, None, None));
                        if entry.0.is_none() && diffuse.is_some() {
                            entry.0 = diffuse.clone();
                        }
                        if entry.1.is_none() && normal.is_some() {
                            entry.1 = normal.clone();
                        }
                        if entry.2.is_none() && lightmap.is_some() {
                            entry.2 = lightmap.clone();
                        }
                        if entry.3.is_none() && materialmap.is_some() {
                            entry.3 = materialmap.clone();
                        }
                    }
                    scan(
                        callee,
                        sections,
                        diffuse,
                        normal,
                        lightmap,
                        materialmap,
                        out,
                        stack,
                    );
                    stack.remove(&target);
                }
                continue;
            }
            let Some((key, value)) = split_assignment(text) else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            if is_importer_diffuse_slot(&key) {
                if let Some(resource) = resource_name(value) {
                    *diffuse = Some(resource);
                } else if clears_binding(value) {
                    *diffuse = None;
                }
            } else if is_importer_normal_slot(&key) {
                if let Some(resource) = resource_name(value) {
                    *normal = Some(resource);
                } else if clears_binding(value) {
                    *normal = None;
                }
            } else if is_importer_lightmap_slot(&key) {
                if let Some(resource) = resource_name(value) {
                    *lightmap = Some(resource);
                } else if clears_binding(value) {
                    *lightmap = None;
                }
            } else if is_importer_materialmap_slot(&key) {
                if let Some(resource) = resource_name(value) {
                    *materialmap = Some(resource);
                } else if clears_binding(value) {
                    *materialmap = None;
                }
            }
        }
    }

    let mut out: HashMap<String, (Option<String>, Option<String>, Option<String>, Option<String>)> =
        HashMap::new();
    for (name, settings) in sections {
        let mut diffuse = None;
        let mut normal = None;
        let mut lightmap = None;
        let mut materialmap = None;
        let mut stack = HashSet::new();
        stack.insert(name.clone());
        scan(
            settings,
            sections,
            &mut diffuse,
            &mut normal,
            &mut lightmap,
            &mut materialmap,
            &mut out,
            &mut stack,
        );
    }
    out
}

/// Harvest one prepared file under a toggle state.
pub fn harvest_with(source: &HarvestSource, state: &ToggleState) -> Harvest {
    let sections = &source.sections;
    let mut out = Harvest::default();

    // First walk real Direct3D override entry points (`[TextureOverride*]` and
    // `[ShaderOverride*]`), recording which helper command lists / custom
    // shaders they invoked and which ones sat only inside branches that were
    // decisively false. That prevents a helper command list (such as a dissolve
    // transition helper like Lindverne's `CommandList620..623`) from running a
    // second time at top level without its caller's guards, while still walking
    // orphan helpers and helpers gated behind unevaluable engine expressions.
    let is_override_entry = |name: &str| {
        name.starts_with("textureoverride") || name.starts_with("shaderoverride")
    };
    let mut reached_from_override: HashSet<String> = HashSet::new();
    let mut decided_skipped_from_override: HashSet<String> = HashSet::new();
    let mut unknown_gated_from_override: HashSet<String> = HashSet::new();

    for lower in source
        .render_sections
        .iter()
        .filter(|name| is_override_entry(name))
    {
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
            source,
            true,
            &mut visited,
            0,
            &mut run,
            &mut out,
            Some((
                &mut reached_from_override,
                &mut decided_skipped_from_override,
                &mut unknown_gated_from_override,
            )),
        );
        fold(&run, &mut out);
    }

    // Fallback walk for render sections that are NOT override entries: run only
    // orphan helpers (no override caller at all) or helpers whose override
    // caller was blocked by an unevaluable (`unknown`) expression.
    for lower in source
        .render_sections
        .iter()
        .filter(|name| !is_override_entry(name))
    {
        if reached_from_override.contains(lower) {
            continue;
        }
        if decided_skipped_from_override.contains(lower)
            && !unknown_gated_from_override.contains(lower)
        {
            continue;
        }
        let Some(settings) = sections.get(lower) else {
            continue;
        };

        let seeded = source.command_contexts.get(lower);
        let mut run = SectionRun {
            section: lower.clone(),
            current_diffuse: seeded.and_then(|context| context.0.clone()),
            current_normal: seeded.and_then(|context| context.1.clone()),
            current_lightmap: seeded.and_then(|context| context.2.clone()),
            current_materialmap: seeded.and_then(|context| context.3.clone()),
            current_opacity: source.translucent_shaders.contains(lower).then_some(0.58),
            ..SectionRun::default()
        };
        let mut visited = HashSet::new();
        let mut locals = HashMap::new();
        walk(
            settings,
            state,
            &mut locals,
            source,
            true,
            &mut visited,
            0,
            &mut run,
            &mut out,
            None,
        );
        fold(&run, &mut out);
    }

    // 3DMigoto merges every override that shares a `hash =`: a dump rebinds each
    // slot in its own section (the mesh INI's `…BodyA` binds the colour map, the
    // same-named section in the sibling INI binds the index buffer), and the game
    // calls them as one override. Hand a group's colour map to the sections that
    // draw its mesh without binding one themselves.
    out.share_hash_colours();

    out.compute_sources = source.compute_sources.clone();
    out.compute_strides = source.compute_strides.clone();
    out.morph_specs = source.morph_specs.clone();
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
    }

    // Only draws that a split sibling meant to colour inherit the hash group's
    // colour. A draw made after `SetTextures` with no mod colour bound (e.g.
    // Lindverne's face shell drawn before the body atlas is bound) deliberately
    // keeps the game's original texture; painting it with a sibling's atlas
    // samples the wrong sheet. Ranges from a different `hash =` group never
    // inherit another group's colour either.
    for ranges in self.draws.values_mut() {
        for range in ranges.iter_mut() {
            if range.texture.is_some() || range.explicit_untextured {
                continue;
            }
            let Some(hash) = range.source_hash.as_deref() else {
                continue;
            };
            if let Some(resource) = guessed.get(hash).or_else(|| shared.get(hash)) {
                range.texture = Some(resource.clone());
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
            }
        }
        for ranges in self.draws.values_mut() {
            for range in ranges.iter_mut() {
                if range.normal.is_some() || range.explicit_untextured {
                    continue;
                }
                let Some(hash) = range.source_hash.as_deref() else {
                    continue;
                };
                if let Some(normal) = shared_normals.get(hash) {
                    range.normal = Some(normal.clone());
                }
            }
        }
    }

    // Share explicitly bound LightMap and MaterialMap resources across each
    // `hash =` group as well.
    let mut shared_lightmaps: BTreeMap<String, String> = BTreeMap::new();
    let mut shared_materialmaps: BTreeMap<String, String> = BTreeMap::new();
    for (section, hash) in &self.section_hashes {
        if let Some(resource) = self.section_lightmap.get(section).and_then(|list| list.last()) {
            shared_lightmaps.insert(hash.clone(), resource.clone());
        }
        if let Some(resource) = self
            .section_materialmap
            .get(section)
            .and_then(|list| list.last())
        {
            shared_materialmaps.insert(hash.clone(), resource.clone());
        }
    }
    if !shared_lightmaps.is_empty() || !shared_materialmaps.is_empty() {
        for (section, indices) in &self.section_indices {
            let Some(hash) = self.section_hashes.get(section) else {
                continue;
            };
            if let Some(lm) = shared_lightmaps.get(hash) {
                for index in indices {
                    self.index_lightmap
                        .entry(index.clone())
                        .or_insert_with(|| lm.clone());
                }
            }
            if let Some(mm) = shared_materialmaps.get(hash) {
                for index in indices {
                    self.index_materialmap
                        .entry(index.clone())
                        .or_insert_with(|| mm.clone());
                }
            }
        }
        for ranges in self.draws.values_mut() {
            for range in ranges.iter_mut() {
                if range.explicit_untextured {
                    continue;
                }
                let Some(hash) = range.source_hash.as_deref() else {
                    continue;
                };
                if range.light_map.is_none() {
                    if let Some(lm) = shared_lightmaps.get(hash) {
                        range.light_map = Some(lm.clone());
                    }
                }
                if range.material_map.is_none() {
                    if let Some(mm) = shared_materialmaps.get(hash) {
                        range.material_map = Some(mm.clone());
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
pub(super) fn compute_written_sources(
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

    // Resources bound as `ib`/`vb1`+ can never be the position a compute
    // shader poses. Lindverne's numeric buffers read `cs-t`/`gs-t` exactly
    // like positions do, so without this
    // its `ib`-bound index buffers, its `vb1` texcoord and its `vb2` blend
    // stream were all decoded as hundreds of thousands of bogus position
    // vertices - the preview spun on "Decoding mesh buffers" for minutes.
    let mut index_bound: HashSet<String> = HashSet::new();
    let mut data_bound: HashSet<String> = HashSet::new();
    for settings in sections.values() {
        for line in settings {
            let Some((key, value)) = split_assignment(line) else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            if key == "ib" {
                if let Some(resource) = resource_name(value) {
                    index_bound.insert(resource);
                }
            } else if matches!(key.as_str(), "vb1" | "vb2" | "vb3" | "vb4" | "vb5" | "vb6" | "vb7") {
                if let Some(resource) = resource_name(value) {
                    data_bound.insert(resource);
                }
            }
        }
    }
    // A declared `R32_UINT` format does NOT make a buffer an index here:
    // pose shaders read their position file as a structured buffer whose
    // element format is the shader's view (`Resource642` = b007, 72681
    // stride-40 positions declared R32_UINT stride 4). Only an actual `ib`
    // binding proves the mod submits the buffer as indices.
    let index_like = |name: &str| index_bound.contains(name);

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
                .filter_map(|line| {
                    // Only shader-visible buffer reads feed a posed position:
                    // `cs-t`/`gs-t` compute and geometry inputs and a direct
                    // `vb0`. `ps-t` texture binds and `vb1`+ data streams feed
                    // colouring and skinning, never the geometry.
                    let (key, _) = split_assignment(line)?;
                    let key = key.trim().to_ascii_lowercase();
                    if !(key.starts_with("cs-t") || key.starts_with("gs-t") || key == "vb0") {
                        return None;
                    }
                    compute_ref_or_copy_target(line)
                })
                .filter(|source| {
                    source != name
                        && file_backed(source)
                        && !index_like(source)
                        && !data_bound.contains(source)
                })
                .collect();
            let pos_inputs: Vec<String> = writer_inputs
                .iter()
                .filter(|source| looks_like_position_file(source))
                .cloned()
                .collect();
            if !pos_inputs.is_empty() {
                sources.extend(pos_inputs);
                continue;
            }
            // No input names itself a position (Lindverne's buffers are
            // `b007`/`b009`/…): the pose shader reads its positions from
            // slot 0 by convention (`cs-t0` in both of its writers), while
            // the other slots feed skin weights and blend data the merged
            // index ranges were never built against. Taking every input as
            // a position decoded each of them against the posed buffer's
            // 72681-vertex ranges and produced degenerate parts.
            let slot0_inputs: Vec<String> = settings
                .iter()
                .filter_map(|line| {
                    let (key, _) = split_assignment(line)?;
                    let key = key.trim().to_ascii_lowercase();
                    if !(key == "cs-t0" || key == "gs-t0" || key == "vb0") {
                        return None;
                    }
                    compute_ref_or_copy_target(line)
                })
                .filter(|source| {
                    source != name
                        && file_backed(source)
                        && !index_like(source)
                        && !data_bound.contains(source)
                })
                .collect();
            if !slot0_inputs.is_empty() {
                sources.extend(slot0_inputs);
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
pub(super) fn compute_ref_or_copy_target(line: &str) -> Option<String> {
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
pub(super) fn strip_pool_subscript(token: &str) -> &str {
    match token.find('[') {
        Some(index) => token[..index].trim(),
        None => token.trim(),
    }
}

/// True when the line is the setting `name` (`filename = …`).
pub(super) fn is_setting(line: &str, name: &str) -> bool {
    let (word, _) = split_word(line);
    word.eq_ignore_ascii_case(name)
}

#[derive(Debug, Default)]
pub(super) struct SectionRun {
    /// (slot key, resource name, active) for every vb/ib/texture binding.
    mesh: Vec<(String, String, bool)>,
    /// `Resource\<IMPORTER>\Diffuse` targets resolved through `run` chains.
    diffuse: Vec<String>,
    /// `Resource\<IMPORTER>\NormalMap` or normal-role `ps-t*` targets.
    normal: Vec<String>,
    /// `Resource\<IMPORTER>\LightMap` targets.
    lightmap: Vec<String>,
    /// `Resource\<IMPORTER>\MaterialMap` targets.
    materialmap: Vec<String>,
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
    current_lightmap: Option<String>,
    current_materialmap: Option<String>,
    /// Opacity inherited from an enclosing translucent `[CustomShader*]`
    /// (`depth_write_mask = ZERO`), applied to draws that have no explicit
    /// TTLib opacity.
    current_opacity: Option<f32>,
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
    /// The importer's `SetTextures` helper ran in this command sequence.
    textures_committed: bool,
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
pub(super) struct Draw {
    ib: Option<String>,
    position: Option<String>,
    /// `(slot, resource)` of the `vb1`–`vb7` bindings in effect.
    vertices: Vec<(String, String)>,
    diffuse: Option<String>,
    normal: Option<String>,
    light_map: Option<String>,
    material_map: Option<String>,
    ps0: Option<String>,
    /// Colour texture bound to a non-`ps-t0` slot (ZZZ `ps-t3`, GIMI/SRMI ORFix `ps-t1`).
    color: Option<String>,
    /// Modding Studio recolour pass in effect at this draw (see
    /// [`DrawRange::recolor`]).
    recolor: Option<String>,
    count: u32,
    start: u32,
    base_vertex: i32,
    /// Draw transparency from the TTLib API (`0 < α < 1`), `None` for opaque.
    opacity: Option<f32>,
    /// `hash =` in effect when the draw was submitted.
    hash: Option<String>,
    /// True when the draw was made after an importer `SetTextures` call with no
    /// mod colour bound (the game's original texture).
    explicit_untextured: bool,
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
pub(super) fn evaluate_for_walk(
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
pub(super) fn walk(
    settings: &[String],
    state: &ToggleState,
    locals: &mut HashMap<String, String>,
    source: &HarvestSource,
    gate: bool,
    visited: &mut HashSet<String>,
    depth: usize,
    run: &mut SectionRun,
    out: &mut Harvest,
    mut tracker: Option<(
        &mut HashSet<String>,
        &mut HashSet<String>,
        &mut HashSet<String>,
    )>,
) {
    let sections = &source.sections;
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
                let Some(target) = command_list_name(rest) else {
                    continue;
                };
                if !active(&frames) {
                    if let Some((_, skipped, unknown_gated)) = tracker.as_mut() {
                        if sections.contains_key(&target) {
                            if frames.iter().any(|frame| !frame.active && frame.unknown) {
                                unknown_gated.insert(target);
                            } else {
                                skipped.insert(target);
                            }
                        }
                    }
                    continue;
                }
                if depth >= 12 {
                    continue;
                }
                // Inverted-hull outline/rim shaders (`cull = front`) re-draw the
                // body inverted and must not be stacked on top of the preview.
                if source.front_culled_shaders.contains(&target) {
                    if let Some((reached, _, _)) = tracker.as_mut() {
                        reached.insert(target);
                    }
                    continue;
                }
                // `CommandListMSColor_<id>` is Modding Studio's recolour pass:
                // the mod runs the transform over the bound diffuse before the
                // draw, so the id marks this material as recoloured.
                if let Some(id) = ms_color_id(&target) {
                    run.current_recolor = Some(id);
                }
                if let Some(callee) = sections.get(&target) {
                    if let Some((reached, _, _)) = tracker.as_mut() {
                        reached.insert(target.clone());
                    }
                    // Cycle guard (active call stack, unwound after return) so
                    // a shared helper command list called multiple times in one
                    // section runs every time instead of being silently skipped
                    // after its first invocation.
                    if !visited.insert(target.clone()) {
                        continue;
                    }
                    let prev_opacity = run.current_opacity;
                    if source.translucent_shaders.contains(&target) && run.current_opacity.is_none()
                    {
                        run.current_opacity = Some(0.58);
                    }
                    let sub_tracker = tracker
                        .as_mut()
                        .map(|(r, s, u)| (&mut **r, &mut **s, &mut **u));
                    walk(
                        callee,
                        state,
                        locals,
                        source,
                        true,
                        visited,
                        depth + 1,
                        run,
                        out,
                        sub_tracker,
                    );
                    run.current_opacity = prev_opacity;
                    visited.remove(&target);
                } else if target.replace('/', "\\").ends_with("\\settextures")
                    || target.replace('/', "\\") == "commandlistsettextures"
                {
                    // The importer's `SetTextures` helper lives in `Core/`. It
                    // commits the aliases bound so far and clears them, so a
                    // draw submitted later in this override with no diffuse
                    // bound keeps the game's original texture.
                    run.textures_committed = true;
                } else if is_ttl_draw_target(&target) {
                    // The mod calls the loader's TTLib transparency library
                    // (`run = CommandList\TTL\Draw`), which lives in `Core/`
                    // and is not part of the mod's INI set. Its public draw
                    // API is `$\TTL\_1/_2/_3` (count, start, base vertex) and
                    // `$\TTL\alpha` (opacity); without this shim the dress
                    // range disappears whenever transparency is enabled.
                    if let Some((count, start, base_vertex, opacity)) =
                        ttl_draw_args(state, locals)
                    {
                        if let Some(ib) = run.current_ib.clone() {
                            run.drawn_ibs.insert(ib.clone());
                            run.draws.push(Draw {
                                ib: Some(ib),
                                position: run.current_position.clone(),
                                vertices: run.current_vertices.clone(),
                                diffuse: run
                                    .current_diffuse
                                    .clone()
                                    .or_else(|| run.weak_diffuse.clone()),
                                normal: run.current_normal.clone(),
                                light_map: run.current_lightmap.clone(),
                                material_map: run.current_materialmap.clone(),
                                ps0: run.current_ps0.clone(),
                                color: run
                                    .current_color
                                    .as_ref()
                                    .map(|(_, resource)| resource.clone()),
                                recolor: run.current_recolor.clone(),
                                count,
                                start,
                                base_vertex,
                                opacity: opacity.or(run.current_opacity),
                                hash: run.hash.clone(),
                                explicit_untextured: run.textures_committed
                                    && run.current_diffuse.is_none()
                                    && run.weak_diffuse.is_none()
                                    && run.current_ps0.is_none()
                                    && run.current_color.is_none(),
                                ib_cleared: run.ib_cleared,
                            });
                        }
                    }
                }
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
            "drawindexed" | "drawindexedinstanced" => {
                let instanced = word.eq_ignore_ascii_case("drawindexedinstanced");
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
                    } else if let Some((count, start, base_vertex)) = if instanced {
                        parse_drawindexed_instanced(rest, state, locals)
                    } else {
                        parse_drawindexed(rest, state, locals)
                    } {
                        run.draws.push(Draw {
                            ib: run.current_ib.clone(),
                            position: run.current_position.clone(),
                            vertices: run.current_vertices.clone(),
                            diffuse: run
                                .current_diffuse
                                .clone()
                                .or_else(|| run.weak_diffuse.clone()),
                            normal: run.current_normal.clone(),
                            light_map: run.current_lightmap.clone(),
                            material_map: run.current_materialmap.clone(),
                            ps0: run.current_ps0.clone(),
                            color: run
                                .current_color
                                .as_ref()
                                .map(|(_, resource)| resource.clone()),
                            recolor: run.current_recolor.clone(),
                            count,
                            start,
                            base_vertex,
                            opacity: run.current_opacity,
                            hash: run.hash.clone(),
                            explicit_untextured: run.textures_committed
                                && run.current_diffuse.is_none()
                                && run.weak_diffuse.is_none()
                                && run.current_ps0.is_none()
                                && run.current_color.is_none(),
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

        if is_importer_lightmap_slot(&key) {
            if active(&frames) {
                if let Some(resource) = resource_name(value) {
                    if !looks_like_null_texture(&resource) {
                        run.lightmap.push(resource.clone());
                        run.current_lightmap = Some(resource.clone());
                        out.active.insert(resource);
                    }
                }
            }
            continue;
        }

        if is_importer_materialmap_slot(&key) {
            if active(&frames) {
                if let Some(resource) = resource_name(value) {
                    if !looks_like_null_texture(&resource) {
                        run.materialmap.push(resource.clone());
                        run.current_materialmap = Some(resource.clone());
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
pub(super) fn fold(run: &SectionRun, out: &mut Harvest) {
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
    let section_light_map: Option<String> = run
        .lightmap
        .last()
        .cloned()
        .filter(|resource| !looks_like_null_texture(resource));
    if !run.lightmap.is_empty() {
        let entry = out.section_lightmap.entry(run.section.clone()).or_default();
        for lm in &run.lightmap {
            if !entry.contains(lm) {
                entry.push(lm.clone());
            }
        }
    }
    let section_material_map: Option<String> = run
        .materialmap
        .last()
        .cloned()
        .filter(|resource| !looks_like_null_texture(resource));
    if !run.materialmap.is_empty() {
        let entry = out
            .section_materialmap
            .entry(run.section.clone())
            .or_default();
        for mm in &run.materialmap {
            if !entry.contains(mm) {
                entry.push(mm.clone());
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
            .cloned();
        let draw_normal = draw
            .normal
            .clone()
            .filter(|resource| !looks_like_null_texture(resource));
        let draw_lightmap = draw
            .light_map
            .clone()
            .filter(|resource| !looks_like_null_texture(resource));
        let draw_materialmap = draw
            .material_map
            .clone()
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
                light_map: draw_lightmap.clone(),
                material_map: draw_materialmap.clone(),
                // The transform applies to the colour map the game shades with,
                // so it travels with the range only when there is one.
                recolor: draw_texture.as_ref().and(draw.recolor.clone()),
                opacity: draw.opacity,
                source_hash: draw.hash.clone(),
                source_section: Some(run.section.clone()),
                explicit_untextured: draw.explicit_untextured,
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
        if let Some(lm) = draw_lightmap.as_deref() {
            out.index_lightmap
                .entry(ib.to_string())
                .or_insert_with(|| lm.to_string());
        }
        if let Some(mm) = draw_materialmap.as_deref() {
            out.index_materialmap
                .entry(ib.to_string())
                .or_insert_with(|| mm.to_string());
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
        if let Some(lm) = &section_light_map {
            out.index_lightmap
                .entry((*resource).to_string())
                .or_insert_with(|| lm.clone());
        }
        if let Some(mm) = &section_material_map {
            out.index_materialmap
                .entry((*resource).to_string())
                .or_insert_with(|| mm.clone());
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
pub(super) fn looks_like_null_texture(resource: &str) -> bool {
    resource.to_ascii_lowercase().contains("null")
}

/// Menu art a mod binds for its own on-screen UI. Rebinding it changes what the
/// menu looks like, never what the character renders, so it must not make a
/// menu flag look like a mesh control (the slot menu's `$menu`, `$oiled`,
/// `$nails` all rebind `ps-t100` art this way).
pub(super) fn looks_like_ui_texture(resource: &str) -> bool {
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

pub(super) fn parse_drawindexed_arg(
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

pub(super) fn parse_drawindexed_signed_arg(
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
pub(super) fn parse_drawindexed(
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

/// D3D11 `drawindexedinstanced = count, instanceCount, start, base_vertex,
/// firstInstance` → `Some((count, start, base_vertex))`. The second argument is
/// the instance count (not the start index): Dracaene's dress draws
/// `$dress_index_count, 1, $dress_first_index, 0, 0`. `auto` and a zero
/// instance count submit nothing parseable and are ignored.
pub(super) fn parse_drawindexed_instanced(
    rest: &str,
    state: &ToggleState,
    locals: &HashMap<String, String>,
) -> Option<(u32, u32, i32)> {
    let mut parts = rest.split(',');
    let count = parse_drawindexed_arg(parts.next()?, state, locals)?;
    if count == 0 {
        return None;
    }
    if let Some(instances) = parts.next().and_then(|value| parse_drawindexed_arg(value, state, locals)) {
        if instances == 0 {
            return None;
        }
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

/// True when `target` (from [`command_list_name`]) names one of the TTLib
/// transparency draw entry points (`CommandList\TTL\Draw`, `.D`,
/// `.Transparency`, `.T`). The library's INI sits in `Core/`, outside the mod
/// folder the preview reads, so its draws are synthesised by the caller.
pub(super) fn is_ttl_draw_target(target: &str) -> bool {
    let normalized = target.replace('/', "\\");
    let Some(entry) = normalized.strip_prefix("commandlist\\ttl\\") else {
        return false;
    };
    matches!(entry, "draw" | "d" | "transparency" | "t")
}

/// The draw arguments TTLib's public API reads: `$\TTL\_1` count, `$\TTL\_2`
/// start, `$\TTL\_3` base vertex, `$\TTL\alpha` opacity. Values set earlier in
/// the same command list live in `locals`; a missing alpha uses TTLib's own
/// default of 0.5.
pub(super) fn ttl_draw_args(
    state: &ToggleState,
    locals: &HashMap<String, String>,
) -> Option<(u32, u32, i32, Option<f32>)> {
    let raw = |name: &str| lookup_var(name, state, Some(locals)).map(str::trim);
    let parse_uint = |name: &str| -> Option<u32> {
        let value = raw(name)?.parse::<f64>().ok()?;
        (value.is_finite() && value >= 0.0 && value.fract() == 0.0 && value <= u32::MAX as f64)
            .then_some(value as u32)
    };
    let count = parse_uint("_1")?;
    if count == 0 {
        return None;
    }
    let start = parse_uint("_2").unwrap_or(0);
    let base_vertex = raw("_3").and_then(|value| value.parse::<i32>().ok()).unwrap_or(0);
    let alpha = raw("alpha")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .map(|value| (value as f32).clamp(0.0, 1.0))
        .unwrap_or(0.5);
    let opacity = (alpha < 0.999).then_some(alpha);
    Some((count, start, base_vertex, opacity))
}

/// `run = CommandListBodyADiffuse` → `commandlistbodyadiffuse`. `null` clears
/// nothing here and is not a section call.
///
/// 3DMigoto allows `run` to target any section, not only names that start with
/// `CommandList`. Seed's outfit passes are named
/// `CustomShaderTransparency_*`; rejecting them drops the cloth ranges while
/// keeping the skin ranges, so the preview shows a nude body. The caller
/// already checks the section table, so unknown targets are harmless.
pub(super) fn command_list_name(value: &str) -> Option<String> {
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
pub(super) fn ms_color_id(target: &str) -> Option<String> {
    let id = target.strip_prefix("commandlistmscolor_")?;
    if id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(id.to_string())
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Slot {
    Position,
    Vertex,
    Index,
    Texture,
}

/// Classify a binding key: `vb0` positions the mesh, `vb1`-`vb7` carry
/// normal/tangent/texcoord/color/blend data (WWMI uses `vb4` for texcoords),
/// `ib` indexes it, texture slots paint it.
pub(super) fn slot_kind(key: &str) -> Option<Slot> {
    match key {
        "vb0" => Some(Slot::Position),
        "vb1" | "vb2" | "vb3" | "vb4" | "vb5" | "vb6" | "vb7" => Some(Slot::Vertex),
        "ib" => Some(Slot::Index),
        key if key.starts_with("ps-t") || key.starts_with("vs-t") => Some(Slot::Texture),
        _ => None,
    }
}

pub(super) struct Frame {
    /// A branch of this `if` chain has already matched.
    pub(super) any_taken: bool,
    /// The current branch runs.
    pub(super) active: bool,
    /// The condition rests on state the preview cannot evaluate (`vs !=
    /// 8940.22`, the outline-shader slots). A binding inside such a branch is a
    /// guess: it is kept as a fallback for when nothing else colours the draw.
    pub(super) unknown: bool,
}

/// Remove a trailing `;` comment from a settings line.
pub(super) fn strip_comment(line: &str) -> &str {
    let cut = line.find([';', '；']).unwrap_or(line.len());
    line[..cut].trim()
}

/// True when the whole line is a comment that disables a `drawindexed` call:
/// `; drawindexed = 9123, 0, 0`, `# drawindexed = 3`, `；drawindexed = 3`.
/// The ini parser keeps comments, so the raw text still carries the command;
/// the preview honours it only when the section's hash group is skipped.
pub(super) fn is_disabled_drawindexed(line: &str) -> bool {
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

pub(super) fn split_assignment(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(';') {
        return None;
    }

    let head = trimmed
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    if matches!(
        head.to_ascii_lowercase().as_str(),
        "if" | "elif" | "else" | "endif"
    ) {
        return None;
    }

    let pos = trimmed.find('=')?;
    let bytes = trimmed.as_bytes();
    if pos > 0 && matches!(bytes[pos - 1], b'!' | b'>' | b'<' | b'=') {
        return None;
    }
    if bytes.get(pos + 1) == Some(&b'=') {
        return None;
    }

    let key = trimmed[..pos].trim();
    if key.is_empty() {
        return None;
    }

    let rest = &trimmed[pos + 1..];
    let value = rest.split(';').next().unwrap_or(rest).trim();
    Some((key, value))
}

pub(super) fn split_word(text: &str) -> (&str, &str) {
    match text.find(char::is_whitespace) {
        Some(at) => (&text[..at], text[at..].trim()),
        None => (text, ""),
    }
}

/// True when a binding value clears its slot (`ib = null`, `vb0 = ref null`).
pub(super) fn clears_binding(value: &str) -> bool {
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
pub(super) fn resource_name(value: &str) -> Option<String> {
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

