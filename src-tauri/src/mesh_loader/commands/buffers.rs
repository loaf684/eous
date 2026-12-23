use super::*;

/// Decode one IEEE-754 binary16 half-float into `f32`.
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let mant = u32::from(bits & 0x03FF);
    let out_bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e = 127 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 0x1F {
        sign | 0x7F80_0000 | (mant << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (mant << 13)
    };
    f32::from_bits(out_bits)
}

/// Apply compute-shader vertex morph deltas (`rest + delta * weights -> output`,
/// e.g. Lindverne Silver Tide's `s004.hlsl` bra/bikini/body-size morphs) when
/// a `[CustomShader*]` reads this position buffer in `cs-t0` and an
/// `R16G16B16A16_FLOAT` delta buffer in `cs-t1` with exact channel multiplicity.
pub(super) fn apply_compute_morphs(
    root: &Path,
    buffers: &[IniResource],
    position: &IniResource,
    vertices: &mut [[f32; 3]],
    harvest: &Harvest,
    state: &ToggleState,
) {
    if vertices.is_empty() || harvest.morph_specs.is_empty() {
        return;
    }
    let pos_lower = position.section.to_ascii_lowercase();
    let vcount = vertices.len();

    for spec in &harvest.morph_specs {
        if spec.rest_buffer != pos_lower {
            continue;
        }
        let Some(delta_res) = buffers
            .iter()
            .find(|buf| buf.section.eq_ignore_ascii_case(&spec.delta_buffer))
        else {
            continue;
        };
        let is_f16x4 = delta_res
            .format
            .as_deref()
            .is_some_and(|fmt| fmt.to_ascii_uppercase().contains("R16G16B16A16_FLOAT"))
            || delta_res.stride == Some(8);
        if !is_f16x4 {
            continue;
        }
        let Some(delta_path) = resolve_file(root, delta_res) else {
            continue;
        };
        let Ok(delta_bytes) = read_limited(&delta_path) else {
            continue;
        };
        if delta_bytes.len() % (vcount * 8) != 0 {
            continue;
        }
        let channels = delta_bytes.len() / (vcount * 8);
        if channels == 0 || channels > 8 {
            continue;
        }

        let mut base = [0.0f32; 4];
        for (slot, expr) in spec.weight_exprs.iter().enumerate() {
            if let Some(expr) = expr.as_deref() {
                if let Some(val) = variants::eval_numeric_expr(expr, state, None) {
                    base[slot] = (val as f32).clamp(0.0, 1.0);
                }
            }
        }
        let mut weights = [0.0f32; 8];
        for k in 0..channels.min(4) {
            weights[k] = base[k];
        }
        if channels == 5 {
            // 5th channel in 4-parameter body morphs (s004.hlsl) is `z * x`.
            weights[4] = base[2] * base[0];
        }
        if weights[..channels].iter().all(|&w| w.abs() < 1e-6) {
            continue;
        }

        let stride_bytes = channels * 8;
        for (i, pos) in vertices.iter_mut().enumerate() {
            let v_off = i * stride_bytes;
            for (k, &weight) in weights[..channels].iter().enumerate() {
                if weight.abs() < 1e-6 {
                    continue;
                }
                let off = v_off + k * 8;
                let dx = f16_to_f32(u16::from_le_bytes([delta_bytes[off], delta_bytes[off + 1]]));
                let dy =
                    f16_to_f32(u16::from_le_bytes([delta_bytes[off + 2], delta_bytes[off + 3]]));
                let dz =
                    f16_to_f32(u16::from_le_bytes([delta_bytes[off + 4], delta_bytes[off + 5]]));
                if dx.is_finite() && dy.is_finite() && dz.is_finite() {
                    pos[0] += dx * weight;
                    pos[1] += dy * weight;
                    pos[2] += dz * weight;
                }
            }
        }
        // Apply only the first matching morph pass per position buffer.
        break;
    }
}

pub(super) fn part_label(resource: &IniResource) -> String {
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
pub(super) fn find_sibling(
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

pub(super) struct RenderPiece {
    pub(super) label: String,
    pub(super) indices: Vec<u32>,
    pub(super) index_resource: Option<IniResource>,
    /// Colour-map resource bound for this specific sub-draw range. `None` keeps
    /// the section-level matching for pieces that were not split by texture.
    pub(super) texture: Option<String>,
    /// Normal-map resource bound for this specific sub-draw range, if any.
    pub(super) normal: Option<String>,
    /// Light-map resource bound for this specific sub-draw range, if any.
    pub(super) light_map: Option<String>,
    /// Material-map resource bound for this specific sub-draw range, if any.
    pub(super) material_map: Option<String>,
    /// The Modding Studio recolour the range's colour map goes through, already
    /// resolved from the mod's constants. Two ranges with the same colour map
    /// and the same transform are one material.
    pub(super) recolor: Option<RecolorSpec>,
    /// Draw transparency from the TTLib API, `None` for opaque.
    pub(super) opacity: Option<f32>,
    /// True when `texture` is the material bound at this draw range itself, so
    /// `None` means the draw deliberately used the game's original texture
    /// rather than "the mod declares no diffuse for this component".
    pub(super) texture_authoritative: bool,
}

pub(super) struct IndexPlan {
    pub(super) resource: IniResource,
    pub(super) ranges: Option<Vec<variants::DrawRange>>,
}

/// Size and highest index of one index buffer, read once per preview. A dump
/// binds its index buffers in sections that carry no `vb0` at all (the section
/// only skips the game's draw and runs command lists), so the data is the only
/// evidence of which mesh a buffer draws.
#[derive(Debug, Clone, Copy)]
pub(super) struct IndexMetrics {
    /// How many indices the file holds.
    pub(super) entries: u32,
    /// The highest index in it: the position must have more vertices than this.
    pub(super) max_index: u32,
}

/// Read an index buffer's size and highest index, caching the raw bytes so the
/// piece builder never hits disk a second time for the same file.
pub(super) fn read_index_metrics_cached(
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

/// Match a sibling texture map (normal, lightmap, materialmap) for one part:
/// picks the candidate whose file name shares the longest prefix with the names
/// the part is known by (stripping any leading `Resource` section prefix and
/// punctuation so `Resource-c0975bbf-64986-0-DiffuseMap` matches
/// `c0975bbf-64986-0-NormalMap`, `…-LightMap`, and `…-MaterialMap`).
pub(super) fn pick_sibling_map(
    candidates: &[(String, PathBuf)],
    names: &[&str],
    allow_single_fallback: bool,
) -> Option<String> {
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

    if best.is_none() && allow_single_fallback && candidates.len() == 1 {
        return Some(candidates[0].1.to_string_lossy().to_string());
    }

    best.map(|(_, path)| path)
}

pub(super) fn pick_normal_map(candidates: &[(String, PathBuf)], names: &[&str]) -> Option<String> {
    pick_sibling_map(candidates, names, true)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct TriangleEdgeStats {
    pub(super) p50: f32,
    pub(super) p95: f32,
    pub(super) diag: f32,
}

pub(super) fn triangle_edge_stats(
    vertices: &[[f32; 3]],
    indices: &[u32],
) -> Option<TriangleEdgeStats> {
    const EDGE_SAMPLE: usize = 20_000;

    let triangles = indices.len() / 3;
    if triangles == 0 || vertices.is_empty() {
        return None;
    }

    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for vertex in vertices {
        for axis in 0..3 {
            min[axis] = min[axis].min(vertex[axis]);
            max[axis] = max[axis].max(vertex[axis]);
        }
    }
    let diag = ((max[0] - min[0]).powi(2)
        + (max[1] - min[1]).powi(2)
        + (max[2] - min[2]).powi(2))
    .sqrt();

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
    let p50 = edges[edges.len() / 2];
    let p95 = edges[(edges.len() * 95) / 100];
    Some(TriangleEdgeStats { p50, p95, diag })
}

pub(super) fn vertex_distance(a: &[f32; 3], b: &[f32; 3]) -> f32 {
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
pub(super) fn same_size_texcoords(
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
pub(super) fn texcoord_from_draw(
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
pub(super) fn index_fits_position(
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
pub(super) fn select_index_plan(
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
                    // in the command list walked on its own; merge the facts
                    // each walk knows (colour map, opacity, source hash).
                    if kept.texture.is_none() && range.texture.is_some() {
                        *kept = range.clone();
                    } else if kept.opacity.is_none() && range.opacity.is_some() {
                        kept.opacity = range.opacity;
                    }
                    if kept.source_hash.is_none() && range.source_hash.is_some() {
                        kept.source_hash = range.source_hash.clone();
                        kept.source_section = range.source_section.clone();
                    }
                    kept.explicit_untextured |= range.explicit_untextured;
                }
                unique
            });
            IndexPlan { resource, ranges }
        })
        .collect()
}

pub(super) fn index_belongs(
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
pub(super) fn same_draw_ranges(a: Option<&[variants::DrawRange]>, b: Option<&[variants::DrawRange]>) -> bool {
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

pub(super) fn index_rank(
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
pub(super) fn same_variant(left: &IniResource, right: &IniResource) -> bool {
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

pub(super) fn resolve_indices(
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


/// Normalise `folder.join(name)` and require the result to stay inside `root`.
/// `.` and `..` components are resolved lexically, so a declared
/// `..\textures\body\Blue.dds` is accepted when it stays under the mod folder
/// and refused the moment it climbs above it. Absolute and rooted paths are
/// only accepted when they already point inside `root`. Returns the normalised
/// path; the caller still checks that it is a real, symlink-confined file.
pub(super) fn path_inside(root: &Path, folder: &Path, name: &str) -> Option<PathBuf> {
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
pub(super) fn confined_file(root: &Path, candidate: &Path) -> Option<PathBuf> {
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
pub(super) fn resolve_file(root: &Path, resource: &IniResource) -> Option<PathBuf> {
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

pub(super) fn dedupe_resources_by_path(root: &Path, resources: &mut Vec<IniResource>) {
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
pub(super) fn propagate_file_layout_hints(root: &Path, buffers: &mut [IniResource]) {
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

pub(super) fn find_by_name(dir: &Path, wanted: &str, depth: usize) -> Option<PathBuf> {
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

pub(super) fn read_limited(path: &Path) -> AppResult<Vec<u8>> {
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

