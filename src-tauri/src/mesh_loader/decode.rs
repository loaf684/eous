/// Position buffer strides across all XXMI games: Unity/ZZZ/GIMI/SRMI ship
/// 40-byte vertices (`pos + norm + tangent`), WWMI/EFMI ship 12/16/8-byte
/// position streams, and HI3/interleaved exports can use 24–64-byte strides.
const POSITION_STRIDES: &[usize] = &[40, 36, 32, 24, 20, 16, 12, 28, 44, 48, 52, 56, 64];
/// Texcoord buffer strides across all XXMI games: ZZZ ships 20/36/48-byte
/// texcoord streams (with leading COLOR), GIMI/SRMI/HIMI ship 8/12/16/20/24,
/// WWMI/EFMI ship 4/8/16/20, and sentinel/merged exports use 28/32/40+.
const TEXCOORD_STRIDES: &[usize] = &[20, 36, 24, 28, 16, 32, 8, 40, 12, 48, 44, 4, 52, 56, 64];

const MAX_VERTICES: usize = 1_500_000;

fn read_f32(bytes: &[u8], offset: usize) -> f32 {
    bytes
        .get(offset..offset + 4)
        .map(|slice| f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

/// Little-endian IEEE 754 binary16 → f32.
fn read_hf32(bytes: &[u8], offset: usize) -> f32 {
    let Some(&lo) = bytes.get(offset) else {
        return 0.0;
    };
    let Some(&hi) = bytes.get(offset + 1) else {
        return 0.0;
    };
    let bits = u16::from_le_bytes([lo, hi]) as u32;

    let sign = (bits & 0x8000) << 16;
    let exponent = bits & 0x7C00;
    let mantissa = bits & 0x03FF;

    if exponent == 0x7C00 {
        // Infinity / NaN keeps NaN semantics in the f32 mapping.
        return f32::from_bits(sign | 0x7F80_0000 | (mantissa << 13));
    }

    if exponent == 0 {
        if mantissa == 0 {
            return f32::from_bits(sign);
        }
        let value = (mantissa as f32) * 2f32.powi(-24);
        return if bits & 0x8000 != 0 { -value } else { value };
    }

    let biased = ((exponent >> 10) as i32) - 15 + 127;
    f32::from_bits(sign | ((biased as u32) << 23) | (mantissa << 13))
}

fn read_snorm16(bytes: &[u8], offset: usize) -> f32 {
    let Some(&lo) = bytes.get(offset) else {
        return 0.0;
    };
    let Some(&hi) = bytes.get(offset + 1) else {
        return 0.0;
    };
    let raw = i16::from_le_bytes([lo, hi]);
    (f32::from(raw) / 32767.0).clamp(-1.0, 1.0)
}

fn read_unorm16(bytes: &[u8], offset: usize) -> f32 {
    let Some(&lo) = bytes.get(offset) else {
        return 0.0;
    };
    let Some(&hi) = bytes.get(offset + 1) else {
        return 0.0;
    };
    let raw = u16::from_le_bytes([lo, hi]);
    f32::from(raw) / 65535.0
}

/// Vertex position component encoding.
///
/// Most importers emit 32-bit float XYZ (`F32`, stride >= 12), while WWMI and
/// Endfield routinely export quantized `R16G16B16A16_SNORM` or half-float
/// `R16G16B16A16_FLOAT` buffers at stride 8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionFormat {
    F32,
    F16,
    Snorm16,
    Unorm16,
}

impl PositionFormat {
    pub fn from_dxgi(format: Option<&str>) -> Option<Self> {
        let upper = format?.trim().to_ascii_uppercase();
        if upper.contains("R16G16B16A16_SNORM") || upper.contains("R16G16B16_SNORM") {
            Some(Self::Snorm16)
        } else if upper.contains("R16G16B16A16_UNORM") || upper.contains("R16G16B16_UNORM") {
            Some(Self::Unorm16)
        } else if upper.contains("R16G16B16A16_FLOAT") || upper.contains("R16G16B16_FLOAT") {
            Some(Self::F16)
        } else if upper.contains("R32G32B32_FLOAT") || upper.contains("R32G32B32A32_FLOAT") {
            Some(Self::F32)
        } else {
            None
        }
    }

    /// Exact byte width of a bare DXGI position format when the INI omits
    /// `stride =` (common in WWMI/EFMI/SRMI typed buffers).
    pub fn exact_dxgi_stride(format: Option<&str>) -> Option<usize> {
        let upper = format?.trim().to_ascii_uppercase();
        if upper.contains("R32G32B32A32_FLOAT") {
            Some(16)
        } else if upper.contains("R32G32B32_FLOAT") {
            Some(12)
        } else if upper.contains("R16G16B16A16_") {
            Some(8)
        } else if upper.contains("R16G16B16_") {
            Some(6)
        } else {
            None
        }
    }

    fn min_stride(self) -> usize {
        match self {
            Self::F32 => 12,
            Self::F16 | Self::Snorm16 | Self::Unorm16 => 6,
        }
    }

    fn read_xyz(self, bytes: &[u8], offset: usize) -> [f32; 3] {
        match self {
            Self::F32 => [
                read_f32(bytes, offset),
                read_f32(bytes, offset + 4),
                read_f32(bytes, offset + 8),
            ],
            Self::F16 => [
                read_hf32(bytes, offset),
                read_hf32(bytes, offset + 2),
                read_hf32(bytes, offset + 4),
            ],
            Self::Snorm16 => [
                read_snorm16(bytes, offset),
                read_snorm16(bytes, offset + 2),
                read_snorm16(bytes, offset + 4),
            ],
            Self::Unorm16 => [
                read_unorm16(bytes, offset),
                read_unorm16(bytes, offset + 2),
                read_unorm16(bytes, offset + 4),
            ],
        }
    }
}

/// How a texcoord buffer stores the UV pair: full `f32` pairs are standard,
/// but standalone ZZZ exports pack them as half floats.
#[derive(Debug, Clone, Copy)]
pub(crate) enum UvDecode {
    F32,
    F16,
}

impl UvDecode {
    pub(crate) fn read(self, bytes: &[u8], offset: usize) -> f32 {
        match self {
            UvDecode::F32 => read_f32(bytes, offset),
            UvDecode::F16 => read_hf32(bytes, offset),
        }
    }

    /// Bytes per value: f16 pairs take 4 bytes where f32 pairs take 8.
    pub(crate) fn wide(self) -> bool {
        matches!(self, UvDecode::F32)
    }
}

pub(crate) const UV_DECODES: &[UvDecode] = &[UvDecode::F32, UvDecode::F16];

/// Spread of the middle half of the samples on each axis. A correct stride
/// yields a compact, character-sized point cloud; decoding a buffer at the
/// wrong stride interleaves UV/weight/normal fields and collapses the middle
/// half towards zero, which is what used to show up as a cloud of stray
/// triangles around the model.
fn robust_spans(
    bytes: &[u8],
    stride: usize,
    count: usize,
    format: PositionFormat,
) -> Option<[f32; 3]> {
    const SAMPLES: usize = 2048;

    let step = (count / SAMPLES).max(1);
    let mut axes: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut sampled = 0usize;
    let width = format.min_stride();

    for index in (0..count).step_by(step) {
        let base = index * stride;
        if base + width > bytes.len() {
            break;
        }
        let xyz = format.read_xyz(bytes, base);
        if !xyz.iter().all(|value| value.is_finite()) {
            return None;
        }
        for (axis, values) in axes.iter_mut().enumerate() {
            values.push(xyz[axis]);
        }
        sampled += 1;
    }

    if sampled < 4 {
        return None;
    }

    let mut spans = [0.0f32; 3];
    for (axis, values) in axes.iter_mut().enumerate() {
        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let low = values[values.len() / 4];
        let high = values[values.len() * 3 / 4];
        spans[axis] = high - low;
    }

    Some(spans)
}

fn bbox_diagonal(positions: &[[f32; 3]]) -> f32 {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for vertex in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(vertex[axis]);
            max[axis] = max[axis].max(vertex[axis]);
        }
    }
    let diagonal = ((max[0] - min[0]).powi(2)
        + (max[1] - min[1]).powi(2)
        + (max[2] - min[2]).powi(2))
    .sqrt();
    if diagonal.is_finite() && diagonal > 0.0 {
        diagonal
    } else {
        0.0
    }
}

#[inline]
fn dist_sq(left: [f32; 3], right: [f32; 3]) -> f32 {
    let dx = left[0] - right[0];
    let dy = left[1] - right[1];
    let dz = left[2] - right[2];
    dx * dx + dy * dy + dz * dz
}

/// Share of triangle edges that span more than a fifth of the mesh's bounding
/// box across all triangles.
///
/// A mesh whose index buffer belongs to its vertex buffer sits near zero. An
/// index buffer from another variant (or a stride read wrong) indexes a foreign
/// vertex layout, and the triangles smear across the whole box: that reads as
/// tens of percent, which is what the preview warns about instead of drawing
/// spikes without explanation.
pub fn far_edge_share(positions: &[[f32; 3]], indices: &[u32]) -> f32 {
    if positions.len() < 3 || indices.len() < 3 {
        return 0.0;
    }

    let diagonal = bbox_diagonal(positions);
    if diagonal <= 0.0 {
        return 0.0;
    }

    let limit = diagonal * 0.2;
    let limit_sq = limit * limit;
    let mut far = 0usize;
    let mut total = 0usize;
    for triangle in indices.chunks_exact(3) {
        let (Some(&a), Some(&b), Some(&c)) = (
            positions.get(triangle[0] as usize),
            positions.get(triangle[1] as usize),
            positions.get(triangle[2] as usize),
        ) else {
            continue;
        };
        total += 3;
        if dist_sq(a, b) > limit_sq {
            far += 1;
        }
        if dist_sq(b, c) > limit_sq {
            far += 1;
        }
        if dist_sq(c, a) > limit_sq {
            far += 1;
        }
    }
    if total == 0 {
        return 0.0;
    }
    far as f32 / total as f32
}

/// Share of triangles whose longest edge exceeds `diag_fraction * diagonal`,
/// alongside the bounding-box diagonal. Catches foreign-VB pairings where most
/// triangles stay inside local clusters while a tail of cross-cluster triangles
/// shoots spikes across the character.
pub fn spike_triangle_share(
    positions: &[[f32; 3]],
    indices: &[u32],
    diag_fraction: f32,
) -> (f32, f32) {
    if positions.len() < 3 || indices.len() < 3 {
        return (0.0, 0.0);
    }
    let diagonal = bbox_diagonal(positions);
    if diagonal <= 0.0 {
        return (0.0, 0.0);
    }
    let limit = diagonal * diag_fraction;
    let limit_sq = limit * limit;
    let mut spiking = 0usize;
    let mut total = 0usize;
    for triangle in indices.chunks_exact(3) {
        let (Some(&a), Some(&b), Some(&c)) = (
            positions.get(triangle[0] as usize),
            positions.get(triangle[1] as usize),
            positions.get(triangle[2] as usize),
        ) else {
            continue;
        };
        total += 1;
        if dist_sq(a, b) > limit_sq || dist_sq(b, c) > limit_sq || dist_sq(c, a) > limit_sq {
            spiking += 1;
        }
    }
    if total == 0 {
        return (0.0, diagonal);
    }
    (spiking as f32 / total as f32, diagonal)
}

/// True when a decoded stride looks like vertex positions: finite values, a
/// believable size, and movement on at least two axes.
fn plausible_positions(spans: &[f32; 3]) -> bool {
    let dominant = spans.iter().copied().fold(0.0f32, f32::max);
    let moving = spans.iter().filter(|span| **span > 0.01).count();

    dominant > 0.05 && dominant < 1000.0 && moving >= 2
}

fn select_for_format(
    bytes: &[u8],
    hint: Option<usize>,
    format: PositionFormat,
    extra_strides: &[usize],
    warnings: &mut Vec<String>,
) -> Option<(usize, usize, PositionFormat)> {
    let mut candidates: Vec<(usize, bool)> = Vec::new();
    if let Some(stride) = hint {
        candidates.push((stride, true));
    }
    for &stride in extra_strides {
        if Some(stride) != hint {
            candidates.push((stride, false));
        }
    }

    let min_stride = format.min_stride();
    let mut first_divisor: Option<(usize, usize)> = None;
    let mut best: Option<(usize, usize, f32)> = None;

    for (stride, from_ini) in candidates {
        if stride < min_stride || bytes.len() % stride != 0 {
            continue;
        }

        let count = bytes.len() / stride;
        if count < 3 || count > MAX_VERTICES {
            continue;
        }

        // The INI stride is what the game itself uses, so a hint that fits the
        // buffer is authoritative. Small props can span only a few
        // centimetres, and a plausibility threshold would wrongly reject them
        // and decode the padding as a giant point cloud.
        if from_ini {
            return Some((stride, count, format));
        }

        first_divisor.get_or_insert((stride, count));

        let Some(spans) = robust_spans(bytes, stride, count, format) else {
            continue;
        };
        if !plausible_positions(&spans) {
            continue;
        }

        let dominant = spans.iter().copied().fold(0.0f32, f32::max);
        if best.map_or(true, |(_, _, best_span)| dominant > best_span * 1.15) {
            best = Some((stride, count, dominant));
        }
    }

    if let Some((stride, count, _)) = best {
        match hint {
            Some(hint) => warnings.push(format!(
                "Position stride {hint} does not look like vertex data; assumed {stride}."
            )),
            None => warnings.push(format!(
                "No position stride in the INI; assumed default {stride}."
            )),
        }
        return Some((stride, count, format));
    }

    if let Some((stride, count)) = first_divisor {
        match hint {
            Some(hint) => warnings.push(format!(
                "Position stride {hint} does not fit the buffer; assumed {stride}."
            )),
            None => warnings.push(format!(
                "No position stride in the INI; assumed default {stride}."
            )),
        }
        return Some((stride, count, format));
    }

    None
}

/// Pick the position stride and encoding from the INI `stride`/`format` hints
/// or the standard defaults. Supports `F32` (ZZZ/GIMI/SRMI) as well as
/// quantized `R16G16B16A16_SNORM` / `UNORM` / `FLOAT` buffers (WWMI/EFMI).
pub fn position_layout_for(
    bytes: &[u8],
    hint: Option<usize>,
    format: Option<&str>,
    warnings: &mut Vec<String>,
) -> Option<(usize, usize, PositionFormat)> {
    const COMPACT_STRIDES: &[usize] = &[8, 6, 40, 36, 32, 24, 20, 16, 12];

    if let Some(explicit) = PositionFormat::from_dxgi(format) {
        let effective_hint = hint.or_else(|| PositionFormat::exact_dxgi_stride(format));
        let strides = if explicit == PositionFormat::F32 {
            POSITION_STRIDES
        } else {
            COMPACT_STRIDES
        };
        return select_for_format(bytes, effective_hint, explicit, strides, warnings);
    }

    // Without an explicit `format`, an INI `stride` of 6 or 8 bytes cannot hold
    // three `f32`s; infer whether it holds half-floats or SNORM16.
    if let Some(compact_hint @ (6 | 8)) = hint {
        if bytes.len() % compact_hint == 0 {
            let count = bytes.len() / compact_hint;
            if (3..=MAX_VERTICES).contains(&count) {
                let f16_ok = robust_spans(bytes, compact_hint, count, PositionFormat::F16)
                    .is_some_and(|spans| plausible_positions(&spans));
                let snorm_ok = robust_spans(bytes, compact_hint, count, PositionFormat::Snorm16)
                    .is_some_and(|spans| plausible_positions(&spans));
                let picked = match (f16_ok, snorm_ok) {
                    (true, false) => PositionFormat::F16,
                    _ => PositionFormat::Snorm16,
                };
                return Some((compact_hint, count, picked));
            }
        }
    }

    if let Some(found) = select_for_format(bytes, hint, PositionFormat::F32, POSITION_STRIDES, warnings)
    {
        return Some(found);
    }

    // Fall back to 8-byte quantized/f16 positions only when no `f32` layout fits.
    for stride in [8usize, 6] {
        if bytes.len() % stride != 0 {
            continue;
        }
        let count = bytes.len() / stride;
        if !(3..=MAX_VERTICES).contains(&count) {
            continue;
        }
        for fmt in [PositionFormat::F16, PositionFormat::Snorm16] {
            if robust_spans(bytes, stride, count, fmt)
                .is_some_and(|spans| plausible_positions(&spans))
            {
                warnings.push(format!(
                    "No position format/stride in the INI; assumed {stride}-byte {fmt:?} positions."
                ));
                return Some((stride, count, fmt));
            }
        }
    }

    None
}

/// Every plausible layout for a buffer whose INI hint cannot be trusted, for
/// callers that can score layouts against outside evidence (the paired index
/// buffer's triangle coherence). The buffer-local heuristic in
/// [`select_for_format`] picks the stride with the widest span spread, which
/// misreads posed buffers written for merged skeletons: Lindverne's b007
/// (72681 vertices at stride 40, declared stride 4) scored wider at stride
/// 24 - mid-vertex normal fields - than at its true stride, and only the
/// paired indices (far-edge share 0% at 40, 78% at 24) tell them apart.
pub fn position_layout_candidates(
    bytes: &[u8],
    hint: Option<usize>,
    format: Option<&str>,
) -> Vec<(usize, usize, PositionFormat)> {
    let mut out: Vec<(usize, usize, PositionFormat)> = Vec::new();
    let mut push = |stride: usize, count: usize, format: PositionFormat| {
        if !out
            .iter()
            .any(|(s, _, f)| *s == stride && *f == format)
        {
            out.push((stride, count, format));
        }
    };

    const COMPACT: &[usize] = &[8, 6, 40, 36, 32, 24, 20, 16, 12];

    let mut consider = |format: PositionFormat, strides: &[usize]| {
        for &stride in strides {
            if stride < format.min_stride() || bytes.len() % stride != 0 {
                continue;
            }
            let count = bytes.len() / stride;
            if !(3..=MAX_VERTICES).contains(&count) {
                continue;
            }
            if stride == hint.unwrap_or(0) && format == PositionFormat::F32 {
                push(stride, count, format);
                continue;
            }
            if robust_spans(bytes, stride, count, format)
                .is_some_and(|spans| plausible_positions(&spans))
            {
                push(stride, count, format);
            }
        }
    };
    match PositionFormat::from_dxgi(format) {
        Some(PositionFormat::F32) => consider(PositionFormat::F32, POSITION_STRIDES),
        Some(explicit) => consider(explicit, COMPACT),
        None => {
            consider(PositionFormat::F32, POSITION_STRIDES);
            consider(PositionFormat::F16, COMPACT);
            consider(PositionFormat::Snorm16, COMPACT);
        }
    }
    out
}

#[cfg(test)]
pub fn position_layout(
    bytes: &[u8],
    hint: Option<usize>,
    warnings: &mut Vec<String>,
) -> Option<(usize, usize)> {
    position_layout_for(bytes, hint, None, warnings).map(|(stride, count, _)| (stride, count))
}

pub fn read_positions_as(
    bytes: &[u8],
    stride: usize,
    count: usize,
    format: PositionFormat,
) -> Vec<[f32; 3]> {
    (0..count)
        .map(|index| format.read_xyz(bytes, index * stride))
        .collect()
}

#[cfg(test)]
pub fn read_positions(bytes: &[u8], stride: usize, count: usize) -> Vec<[f32; 3]> {
    read_positions_as(bytes, stride, count, PositionFormat::F32)
}

/// UVs are accepted only when the stride yields exactly the vertex count of the
/// position buffer *and* the decoded values look like texture coordinates. The
/// plausibility check is what makes the stride/offset/format guess safe: morph
/// headers, normals or padding decode to denormals or out-of-range junk.
#[cfg(test)]
pub fn read_uvs(
    bytes: &[u8],
    hint: Option<usize>,
    vertex_count: usize,
) -> Option<(usize, Vec<[f32; 2]>)> {
    read_uvs_with_format(bytes, hint, None, vertex_count)
}

/// Like [`read_uvs`], but also respects an explicit DXGI `format` (`R16G16_FLOAT`
/// vs `R32G32_FLOAT`) when declared in the INI.
pub fn read_uvs_with_format(
    bytes: &[u8],
    hint: Option<usize>,
    format: Option<&str>,
    vertex_count: usize,
) -> Option<(usize, Vec<[f32; 2]>)> {
    let mut strides: Vec<usize> = Vec::new();
    if let Some(stride) = hint {
        strides.push(stride);
    }
    if let Some(fmt) = format {
        let upper = fmt.trim().to_ascii_uppercase();
        let derived = if upper.contains("R32G32B32A32_FLOAT") {
            Some(16)
        } else if upper.contains("R32G32_FLOAT") || upper.contains("R16G16B16A16_FLOAT") {
            Some(8)
        } else if upper.contains("R16G16_FLOAT") {
            Some(4)
        } else {
            None
        };
        if let Some(s) = derived {
            if !strides.contains(&s) {
                strides.push(s);
            }
        }
    }
    for stride in TEXCOORD_STRIDES {
        if !strides.contains(stride) {
            strides.push(*stride);
        }
    }

    let prefer_f16 = format.is_some_and(|f| f.to_ascii_uppercase().contains("R16G16"));
    let decodes: &[UvDecode] = if prefer_f16 {
        &[UvDecode::F16, UvDecode::F32]
    } else {
        UV_DECODES
    };

    // Prefer a decode whose UVs clearly sweep the atlas. A small prop (a
    // headband, a button) legitimately occupies a tiny corner of the texture, so
    // if nothing sweeps on the first, strict pass retry with a much lower floor
    // before giving up and rendering the part without UVs.
    for &min_span in &[0.05f32, 0.001f32] {
        if let Some(found) = scan_uvs(bytes, &strides, decodes, vertex_count, min_span) {
            return Some(found);
        }
    }

    None
}

/// Look for interleaved UVs inside a single-VB position buffer (e.g. HI3/Unity
/// or custom single-stream mods where `vb0` holds `pos(12) + norm(12) + uv(8)`
/// with no separate texcoord buffer). Never probes bytes `0..12` (the position).
pub fn read_interleaved_uvs(
    bytes: &[u8],
    stride: usize,
    vertex_count: usize,
) -> Option<Vec<[f32; 2]>> {
    if stride < 20 || bytes.len() < stride * vertex_count || vertex_count < 3 {
        return None;
    }
    const OFFSETS: &[usize] = &[24, 28, 32, 36, 40, 44, 48, 12, 16, 20];
    for &min_span in &[0.05f32, 0.01f32] {
        for &offset in OFFSETS {
            if offset + 8 > stride {
                continue;
            }
            if let Some(uvs) = try_uv_layout(bytes, stride, offset, UvDecode::F32, vertex_count, min_span) {
                // Reject unit-length normal components masquerading as UVs: real
                // UVs almost always have a substantial fraction inside [0, 1].
                let in_unit = uvs
                    .iter()
                    .take(1024)
                    .filter(|uv| uv[0] >= -0.05 && uv[0] <= 1.05 && uv[1] >= -0.05 && uv[1] <= 1.05)
                    .count();
                let checked = uvs.len().min(1024);
                if checked > 0 && in_unit * 100 >= checked * 75 {
                    return Some(uvs);
                }
            }
        }
    }
    None
}

fn try_uv_layout(
    bytes: &[u8],
    stride: usize,
    offset: usize,
    decode: UvDecode,
    vertex_count: usize,
    min_span: f32,
) -> Option<Vec<[f32; 2]>> {
    const SAMPLES: usize = 2048;

    let value_bytes = if decode.wide() { 4 } else { 2 };
    let v_gap = if decode.wide() { 4 } else { 2 };
    if offset + v_gap + value_bytes > stride {
        return None;
    }

    let step = (vertex_count / SAMPLES).max(1);
    let scheduled = (vertex_count + step - 1) / step;
    let mut min_u = f32::INFINITY;
    let mut max_u = f32::NEG_INFINITY;
    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    let mut sampled = 0usize;

    for index in (0..vertex_count).step_by(step) {
        let base = index * stride;
        let u = decode.read(bytes, base + offset);
        let v = decode.read(bytes, base + offset + v_gap);
        // Textures can repeat a little, but real UVs stay in a small band;
        // morph headers and RGBA8 color prefixes decode to NaN, denormals or
        // huge values.
        if !u.is_finite() || !v.is_finite() || u.abs() > 8.0 || v.abs() > 8.0 {
            break;
        }
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
        sampled += 1;
    }

    if sampled < scheduled {
        return None;
    }

    let span_u = max_u - min_u;
    let span_v = max_v - min_v;

    // Both axes must move for the data to be UVs; a lone spread or constant
    // vertex color header (e.g. stride-48 `COLOR` float4) fails here.
    if span_u >= min_span && span_v >= min_span {
        let uvs = (0..vertex_count)
            .map(|index| {
                let base = index * stride;
                [
                    decode.read(bytes, base + offset),
                    decode.read(bytes, base + offset + v_gap),
                ]
            })
            .collect();
        Some(uvs)
    } else {
        None
    }
}

fn scan_uvs(
    bytes: &[u8],
    strides: &[usize],
    decodes: &[UvDecode],
    vertex_count: usize,
    min_span: f32,
) -> Option<(usize, Vec<[f32; 2]>)> {
    // Try offset 0 first so GIMI/SRMI/WWMI/EFMI/HIMI buffers with UV0 at +0
    // (and UV1 at +4/+8) never pick misaligned `(UV0.v, UV1.u)` or UV1. ZZZ
    // buffers with a leading RGBA8 COLOR at +0 fail validation at offset 0
    // (alpha 0xFF decodes to NaN/Inf or constant) and cleanly advance to +4/+8,
    // while stride-48 ZZZ face/eye buffers with float4 COLOR at +0..+16 advance
    // to +16.
    const UV_OFFSETS: &[usize] = &[0, 4, 8, 12, 16, 20, 24, 28, 32];

    for &stride in strides {
        if stride < 4 || bytes.len() % stride != 0 {
            continue;
        }
        if bytes.len() / stride != vertex_count {
            continue;
        }

        for &offset in UV_OFFSETS {
            for &decode in decodes {
                if let Some(uvs) = try_uv_layout(bytes, stride, offset, decode, vertex_count, min_span) {
                    return Some((stride, uvs));
                }
            }
        }
    }

    None
}

pub enum IndexLayout {
    U16,
    U32,
}

impl IndexLayout {
    pub fn from_format(format: Option<&str>) -> Option<Self> {
        let format = format?.to_ascii_uppercase();
        if format.contains("R32_UINT") {
            Some(IndexLayout::U32)
        } else if format.contains("R16_UINT") {
            Some(IndexLayout::U16)
        } else {
            None
        }
    }

    pub fn width(&self) -> usize {
        match self {
            IndexLayout::U16 => 2,
            IndexLayout::U32 => 4,
        }
    }
}

fn parse_indices(bytes: &[u8], layout: &IndexLayout, vertex_count: usize) -> Option<Vec<u32>> {
    let stride = layout.width();
    if bytes.is_empty() || bytes.len() % stride != 0 {
        return None;
    }

    let indices: Vec<u32> = match layout {
        IndexLayout::U16 => bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]) as u32)
            .collect(),
        IndexLayout::U32 => bytes
            .chunks_exact(4)
            .map(|quad| u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
            .collect(),
    };

    if indices.len() < 3 || indices.len() % 3 != 0 {
        return None;
    }
    if indices.iter().any(|index| *index as usize >= vertex_count) {
        return None;
    }

    Some(indices)
}

/// Resolve the index buffer. An explicit `DXGI_FORMAT_R16_UINT` / `R32_UINT`
/// wins; otherwise the layout is inferred and validated against the vertex
/// count.
pub fn decode_indices(
    bytes: &[u8],
    vertex_count: usize,
    format: Option<&str>,
    warnings: &mut Vec<String>,
) -> Option<Vec<u32>> {
    if let Some(layout) = IndexLayout::from_format(format) {
        if let Some(indices) = parse_indices(bytes, &layout, vertex_count) {
            return Some(indices);
        }
        warnings.push(format!(
            "Index buffer does not match {}; trying the other width.",
            match layout {
                IndexLayout::U16 => "DXGI_FORMAT_R16_UINT",
                IndexLayout::U32 => "DXGI_FORMAT_R32_UINT",
            }
        ));
    }

    // Try 32-bit first. A 16-bit read of a 32-bit buffer *truncates*: every
    // index splits into its low and high halves, both of which usually still
    // fit the vertex count, so the guess would succeed and the preview would
    // render wrong triangles. The reverse mistake cannot hide: reading a 16-bit
    // buffer as 32-bit packs two adjacent indices into one word, which lands
    // far past the vertex count and is rejected by the bound check below. So
    // asking for 32-bit first only ever discards a truncation; a genuine 16-bit
    // buffer still falls through to the 16-bit pass.
    for layout in [IndexLayout::U32, IndexLayout::U16] {
        if let Some(indices) = parse_indices(bytes, &layout, vertex_count) {
            if format.is_none() {
                warnings.push(format!(
                    "Index format missing in the INI; inferred {}-bit indices.",
                    layout.width() * 8
                ));
            }
            return Some(indices);
        }
    }

    None
}

/// Sequential triangles, used only when a mod ships no index buffer.
pub fn sequential_indices(vertex_count: usize) -> Vec<u32> {
    (0..vertex_count as u32).collect()
}

/// Area-weighted smooth normals. ZZZ meshes do not carry usable normals in the
/// position buffer, so they are derived from the triangles instead.
pub fn compute_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut normals = vec![[0.0f32; 3]; positions.len()];

    for triangle in indices.chunks_exact(3) {
        let (a, b, c) = (
            triangle[0] as usize,
            triangle[1] as usize,
            triangle[2] as usize,
        );

        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }

        let ab = [
            positions[b][0] - positions[a][0],
            positions[b][1] - positions[a][1],
            positions[b][2] - positions[a][2],
        ];
        let ac = [
            positions[c][0] - positions[a][0],
            positions[c][1] - positions[a][1],
            positions[c][2] - positions[a][2],
        ];

        let normal = [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ];

        for vertex in [a, b, c] {
            normals[vertex][0] += normal[0];
            normals[vertex][1] += normal[1];
            normals[vertex][2] += normal[2];
        }
    }

    for normal in &mut normals {
        let length =
            (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();

        if length > 1e-8 {
            normal[0] /= length;
            normal[1] /= length;
            normal[2] /= length;
        } else {
            *normal = [0.0, 0.0, 1.0];
        }
    }

    normals
}

/// Extract authored unit vertex normals from a stride >= 24 F32 position
/// buffer (`POSITION(12) + NORMAL(12) [+ TANGENT(16)]`, standard across ZZZ,
/// Genshin, HSR, HI3, and Endfield).
///
/// Authored normals preserve edited anime face shading (eliminating nose/cheek
/// shadow artifacts) and sharp material edges. The bytes at `+12..+24` are
/// validated strictly: >= 90% of sampled vectors must be near-unit-length and
/// have meaningful 3D spread; anything else returns `None` so the caller falls
/// back cleanly to area-weighted geometric normals.
pub fn read_authored_normals(
    bytes: &[u8],
    stride: usize,
    count: usize,
    format: PositionFormat,
) -> Option<Vec<[f32; 3]>> {
    if format != PositionFormat::F32 || stride < 24 || count < 3 || bytes.len() < stride * count {
        return None;
    }

    const SAMPLES: usize = 1024;
    let step = (count / SAMPLES).max(1);
    let mut unit_ok = 0usize;
    let mut sampled = 0usize;
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];

    for index in (0..count).step_by(step) {
        let base = index * stride + 12;
        let nx = read_f32(bytes, base);
        let ny = read_f32(bytes, base + 4);
        let nz = read_f32(bytes, base + 8);
        let len_sq = nx * nx + ny * ny + nz * nz;
        sampled += 1;
        if len_sq.is_finite() && (0.72..=1.32).contains(&len_sq) {
            unit_ok += 1;
            min[0] = min[0].min(nx);
            min[1] = min[1].min(ny);
            min[2] = min[2].min(nz);
            max[0] = max[0].max(nx);
            max[1] = max[1].max(ny);
            max[2] = max[2].max(nz);
        }
    }

    if sampled == 0 || unit_ok * 100 < sampled * 90 {
        return None;
    }
    let active_axes = (0..3).filter(|&a| (max[a] - min[a]) >= 0.2).count();
    if active_axes < 2 {
        return None;
    }

    let normals = (0..count)
        .map(|index| {
            let base = index * stride + 12;
            let nx = read_f32(bytes, base);
            let ny = read_f32(bytes, base + 4);
            let nz = read_f32(bytes, base + 8);
            let len = (nx * nx + ny * ny + nz * nz).sqrt();
            if len.is_finite() && len > 1e-6 {
                [nx / len, ny / len, nz / len]
            } else {
                [0.0, 0.0, 1.0]
            }
        })
        .collect();

    Some(normals)
}

/// Verify that candidate authored normals actually align with the mesh's
/// triangle planes (not tangents or arbitrary unit vectors). Returns `true`
/// when the average `|dot(authored_normal, face_normal)|` across sampled
/// triangles is >= 0.45.
pub fn authored_normals_match_geometry(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    indices: &[u32],
) -> bool {
    let tris = indices.len() / 3;
    if tris == 0 || positions.len() != normals.len() {
        return false;
    }
    let step = (tris / 512).max(1);
    let mut sum = 0.0f32;
    let mut counted = 0usize;
    for (ti, tri) in indices.chunks_exact(3).enumerate() {
        if ti % step != 0 {
            continue;
        }
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        let ab = [
            positions[b][0] - positions[a][0],
            positions[b][1] - positions[a][1],
            positions[b][2] - positions[a][2],
        ];
        let ac = [
            positions[c][0] - positions[a][0],
            positions[c][1] - positions[a][1],
            positions[c][2] - positions[a][2],
        ];
        let fnrm = [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ];
        let flen = (fnrm[0] * fnrm[0] + fnrm[1] * fnrm[1] + fnrm[2] * fnrm[2]).sqrt();
        if flen <= 1e-10 {
            continue;
        }
        let fnrm = [fnrm[0] / flen, fnrm[1] / flen, fnrm[2] / flen];
        let na = normals[a];
        let dot = (na[0] * fnrm[0] + na[1] * fnrm[1] + na[2] * fnrm[2]).abs();
        if dot.is_finite() {
            sum += dot;
            counted += 1;
        }
    }
    counted > 0 && (sum / counted as f32) >= 0.45
}

/// Compact a single render piece's referenced vertices into tight local arrays
/// BEFORE normal calculation and `meshoptimizer` compaction.
///
/// For a 215k-vertex merged body split into 14 material/toggle pieces, working
/// only on each piece's referenced subset cuts normal + remap work by ~10x.
pub fn slice_piece_mesh(
    positions: &[[f32; 3]],
    authored_normals: Option<&[[f32; 3]]>,
    uvs: Option<&[[f32; 2]]>,
    indices: &[u32],
) -> (Vec<[f32; 3]>, Option<Vec<[f32; 3]>>, Option<Vec<[f32; 2]>>, Vec<u32>) {
    let mut remap = vec![u32::MAX; positions.len()];
    let mut out_pos = Vec::new();
    let mut out_norm = authored_normals.map(|_| Vec::new());
    let mut out_uv = uvs.map(|_| Vec::new());
    let mut out_idx = Vec::with_capacity(indices.len());

    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        for orig in [a, b, c] {
            let mapped = remap[orig];
            if mapped == u32::MAX {
                let next = out_pos.len() as u32;
                remap[orig] = next;
                out_pos.push(positions[orig]);
                if let (Some(src), Some(dst)) = (authored_normals, out_norm.as_mut()) {
                    dst.push(src[orig]);
                }
                if let (Some(src), Some(dst)) = (uvs, out_uv.as_mut()) {
                    dst.push(src[orig]);
                }
                out_idx.push(next);
            } else {
                out_idx.push(mapped);
            }
        }
    }

    (out_pos, out_norm, out_uv, out_idx)
}

#[cfg(test)]
mod tests {
    use super::far_edge_share;

    #[test]
    fn far_edge_share_separates_a_clean_mesh_from_a_foreign_index_buffer() {
        // A 20x20 grid: 400 vertices, 722 triangles, all edges short.
        let grid: Vec<[f32; 3]> = (0..20)
            .flat_map(|y| (0..20).map(move |x| [x as f32 * 0.05, y as f32 * 0.05, 0.0]))
            .collect();
        let mut clean: Vec<u32> = Vec::new();
        for y in 0..19u32 {
            for x in 0..19u32 {
                let corner = y * 20 + x;
                clean.extend_from_slice(&[corner, corner + 1, corner + 20]);
                clean.extend_from_slice(&[corner + 1, corner + 21, corner + 20]);
            }
        }
        assert_eq!(far_edge_share(&grid, &clean), 0.0);

        // The same indices against a shuffled vertex buffer: the canonical
        // "another variant's layout" mistake, which must read as exploded.
        let mut shuffled = grid.clone();
        for (index, vertex) in shuffled.iter_mut().enumerate() {
            let other = (index * 137) % grid.len();
            *vertex = grid[other];
        }
        assert!(
            far_edge_share(&shuffled, &clean) > 0.15,
            "a foreign vertex layout has to read as exploded"
        );
    }


    use super::*;

    fn floats(values: &[f32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn picks_the_stride_that_divides_the_buffer() {
        let mut warnings = Vec::new();
        // 3 vertices at ZZZ's 40-byte stride.
        let bytes = vec![0u8; 3 * 40];

        let (stride, count) = position_layout(&bytes, None, &mut warnings).expect("layout");
        assert_eq!(stride, 40);
        assert_eq!(count, 3);
        assert!(warnings
            .iter()
            .any(|warning| warning.contains("default 40")));

        // An INI hint that fits is trusted without a warning.
        let mut warnings = Vec::new();
        let (stride, _) = position_layout(&bytes, Some(40), &mut warnings).expect("layout");
        assert_eq!(stride, 40);
        assert!(warnings.is_empty()); // A buffer that only fits 12-byte vertices falls back to stride 12.
        let tight = vec![0u8; 7 * 12];
        let (stride, count) = position_layout(&tight, Some(40), &mut warnings).expect("layout");
        assert_eq!(stride, 12);
        assert_eq!(count, 7);
        assert!(warnings
            .iter()
            .any(|warning| warning.contains("assumed 12")));
    }

    #[test]
    fn trusts_a_fitting_stride_for_a_small_prop() {
        // A 5 cm wrist prop: 8 vertices at the real 40-byte stride. Its tiny
        // extent must not make the decoder prefer the 32-byte interleaving.
        let mut data = Vec::new();
        for index in 0..8 {
            let offset = index as f32 * 0.005;
            data.extend(floats(&[0.10 + offset, -0.12 + offset, 1.05 + offset]));
            data.extend(vec![0u8; 28]);
        }

        let mut warnings = Vec::new();
        let (stride, count) = position_layout(&data, Some(40), &mut warnings).expect("layout");
        assert_eq!((stride, count), (40, 8));
        assert!(warnings.is_empty());
    }

    #[test]
    fn rejects_a_stride_that_only_divides_the_buffer() {
        // 15 vertices at the real 24-byte stride: 360 bytes also divides by 40
        // and 36, but those decodings interleave zero padding with the xyz
        // values and collapse the point cloud.
        let mut data = Vec::new();
        for index in 0..15 {
            let x = -0.4 + index as f32 * 0.05;
            let y = 0.05 + index as f32 * 0.01;
            let z = index as f32 * 0.1;
            data.extend(floats(&[x, y, z]));
            data.extend(vec![0u8; 12]);
        }

        let mut warnings = Vec::new();
        let (stride, count) = position_layout(&data, None, &mut warnings).expect("layout");
        assert_eq!(stride, 24);
        assert_eq!(count, 15);
    }

    #[test]
    fn reads_positions_at_offset_zero() {
        let mut data = Vec::new();
        data.extend(floats(&[1.0, 2.0, 3.0]));
        data.extend(vec![0u8; 28]); // rest of a 40-byte vertex
        data.extend(floats(&[4.0, 5.0, 6.0]));
        data.extend(vec![0u8; 28]);

        let positions = read_positions(&data, 40, 2);
        assert_eq!(positions[0], [1.0, 2.0, 3.0]);
        assert_eq!(positions[1], [4.0, 5.0, 6.0]);
    }

    #[test]
    fn decodes_snorm16_and_f16_quantized_positions() {
        // WWMI-style R16G16B16A16_SNORM at stride 8: 4 vertices spanning [-1, 1].
        let snorm_verts: [[i16; 4]; 4] = [
            [-16384, -8192, 0, 0],
            [16384, -8192, 8192, 0],
            [0, 24576, 16384, 0],
            [-8192, 16384, -16384, 0],
        ];
        let snorm_bytes: Vec<u8> = snorm_verts
            .iter()
            .flat_map(|v| v.iter().flat_map(|c| c.to_le_bytes()))
            .collect();

        let mut warnings = Vec::new();
        let (stride, count, fmt) = position_layout_for(
            &snorm_bytes,
            Some(8),
            Some("DXGI_FORMAT_R16G16B16A16_SNORM"),
            &mut warnings,
        )
        .expect("snorm16 layout");
        assert_eq!((stride, count, fmt), (8, 4, PositionFormat::Snorm16));
        assert!(warnings.is_empty());
        let decoded = read_positions_as(&snorm_bytes, stride, count, fmt);
        assert!((decoded[0][0] - (-16384.0 / 32767.0)).abs() < 1e-4);
        assert!((decoded[2][1] - (24576.0 / 32767.0)).abs() < 1e-4);

        // Half-float R16G16B16A16_FLOAT at stride 8 (IEEE 754 binary16 values: 0.0, 1.0, -0.5, 2.0).
        let f16_verts: [[u16; 4]; 3] = [
            [0x0000, 0x3C00, 0xB800, 0x3C00],
            [0x4000, 0xBC00, 0x3C00, 0x3C00],
            [0xB800, 0x4000, 0x0000, 0x3C00],
        ];
        let f16_bytes: Vec<u8> = f16_verts
            .iter()
            .flat_map(|v| v.iter().flat_map(|c| c.to_le_bytes()))
            .collect();
        let (stride, count, fmt) = position_layout_for(
            &f16_bytes,
            Some(8),
            Some("DXGI_FORMAT_R16G16B16A16_FLOAT"),
            &mut warnings,
        )
        .expect("f16 layout");
        assert_eq!((stride, count, fmt), (8, 3, PositionFormat::F16));
        let decoded = read_positions_as(&f16_bytes, stride, count, fmt);
        assert_eq!(decoded[0], [0.0, 1.0, -0.5]);
        assert_eq!(decoded[1], [2.0, -1.0, 1.0]);
    }

    #[test]
    fn reads_uvs_only_when_the_vertex_count_matches() {
        let mut data = Vec::new();
        for index in 0..4 {
            // Varying UVs on a 20-byte vertex: header + uv + padding.
            let u = 0.1 + index as f32 * 0.2;
            data.extend(floats(&[u, u / 2.0]));
            data.extend(vec![0u8; 12]); // rest of the 20-byte texcoord vertex
        }

        let (stride, uvs) = read_uvs(&data, None, 4).expect("uvs");
        assert_eq!(stride, 20);
        assert_eq!(uvs[0], [0.1, 0.05]);
        // 80 bytes cannot be split into 6 UV vertices at any candidate stride.
        assert!(read_uvs(&data, None, 6).is_none());
    }

    #[test]
    fn reads_uvs_for_a_small_prop_with_a_tiny_atlas_region() {
        // A headband maps to a thin strip of the atlas: both UV spans sit well
        // under the 0.05 "sweeps the atlas" floor, but the 28-byte layout the
        // INI declares is real and must still yield coordinates.
        let mut data = Vec::new();
        for index in 0..8 {
            let u = 0.993 + index as f32 * 0.0008; // span ~0.0056
            let v = 0.010 + index as f32 * 0.005; // span ~0.035
            data.extend(floats(&[0.0, u, v, 0.0]));
            data.extend(vec![0u8; 12]); // rest of the 28-byte texcoord vertex
        }

        let (stride, uvs) = read_uvs(&data, Some(28), 8).expect("small-prop uvs");
        assert_eq!(stride, 28);
        assert!((uvs[0][0] - 0.993).abs() < 1e-5);
        assert!((uvs[0][1] - 0.010).abs() < 1e-5);
    }

    #[test]
    fn reads_uvs_behind_a_morph_header() {
        let mut data = Vec::new();
        // ZZZ stores a half-float morph header before the UVs; as f32 it is a
        // denormal that must be rejected as UV data.
        let header: [u8; 4] = [0x80, 0x80, 0x00, 0x00];
        for index in 0..4 {
            let u = 0.2 + index as f32 * 0.15;
            data.extend_from_slice(&header);
            data.extend(floats(&[u, u / 3.0]));
            data.extend(vec![0u8; 24]); // rest of the 36-byte texcoord vertex
        }

        let (stride, uvs) = read_uvs(&data, Some(36), 4).expect("header uvs");
        assert_eq!(stride, 36);
        assert_eq!(uvs[2], [0.5, 0.5f32 / 3.0]);
    }

    #[test]
    fn reads_half_float_uv_pairs() {
        let mut data = Vec::new();
        // AnbyS0-style ZZZ export: f16 morph marker then f16 UV pairs on a
        // 20-byte vertex.
        let header: [u8; 4] = [0x80, 0x80, 0x00, 0xFF];
        // (0.25, 0.125), (0.5, 0.25), (0.625, 0.3125), (0.375, 0.1875)
        let halves: [u16; 8] = [
            0x3400, 0x3000, 0x3800, 0x3400, 0x3900, 0x3500, 0x3600, 0x3200,
        ];
        for index in 0..4 {
            data.extend_from_slice(&header);
            data.extend_from_slice(&halves[index * 2].to_le_bytes());
            data.extend_from_slice(&halves[index * 2 + 1].to_le_bytes());
            data.extend(vec![0u8; 12]); // rest of the 20-byte texcoord vertex
        }

        let (stride, uvs) = read_uvs(&data, Some(20), 4).expect("f16 uvs");
        assert_eq!(stride, 20);
        assert_eq!(uvs[0], [0.25, 0.125]);
        assert_eq!(uvs[2], [0.625, 0.3125]);
    }

    #[test]
    fn decodes_both_index_widths_and_rejects_out_of_range() {
        let mut warnings = Vec::new();
        let u16_indices: Vec<u8> = [0u16, 1, 2]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();

        let decoded = decode_indices(&u16_indices, 3, Some("DXGI_FORMAT_R16_UINT"), &mut warnings)
            .expect("u16");
        assert_eq!(decoded, vec![0, 1, 2]);

        let u32_indices: Vec<u8> = [0u32, 1, 2]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let decoded = decode_indices(&u32_indices, 3, Some("DXGI_FORMAT_R32_UINT"), &mut warnings)
            .expect("u32");
        assert_eq!(decoded, vec![0, 1, 2]);

        // Index 9 does not exist in a 3-vertex mesh.
        let broken: Vec<u8> = [0u32, 9, 2]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        assert!(decode_indices(&broken, 3, Some("DXGI_FORMAT_R32_UINT"), &mut warnings).is_none());
    }

    #[test]
    fn infers_16_bit_indices_when_the_format_is_missing() {
        let mut warnings = Vec::new();
        let indices: Vec<u8> = [0u16, 1, 2]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();

        let decoded = decode_indices(&indices, 3, None, &mut warnings).expect("inferred");
        assert_eq!(decoded, vec![0, 1, 2]);
        assert!(warnings
            .iter()
            .any(|warning| warning.contains("inferred 16-bit")));
    }

    #[test]
    fn does_not_truncate_a_u32_buffer_into_u16_indices() {
        // A 32-bit buffer of three small indices: its length is also divisible
        // by two bytes, so a 16-bit read splits each index into halves that
        // still fit the three-vertex mesh. The old "16-bit first" guess took
        // that truncated reading; the inference must keep the real indices.
        let indices: Vec<u8> = [0u32, 1, 2]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let mut warnings = Vec::new();

        let decoded = decode_indices(&indices, 3, None, &mut warnings).expect("inferred");
        assert_eq!(decoded, vec![0, 1, 2]);
    }

    #[test]
    fn keeps_indices_at_and_beyond_the_u16_boundary() {
        // At the boundary: a genuine 16-bit buffer for a 65536-vertex mesh.
        // Reading it as 32-bit packs two indices per word, far past the mesh,
        // so 16-bit still wins.
        let u16_indices: Vec<u8> = [0u16, 65_535, 1]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let mut warnings = Vec::new();
        assert_eq!(
            decode_indices(&u16_indices, 65_536, None, &mut warnings).expect("u16"),
            vec![0, 65_535, 1]
        );

        // Beyond it: index 65536 exists only in a 32-bit buffer. Its truncated
        // low half (0) must never be mistaken for the index.
        let u32_indices: Vec<u8> = [0u32, 65_536, 1]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let mut warnings = Vec::new();
        assert_eq!(
            decode_indices(&u32_indices, 65_537, None, &mut warnings).expect("u32"),
            vec![0, 65_536, 1]
        );
    }

    #[test]
    fn normals_point_out_of_the_triangle_plane() {
        let positions = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let normals = compute_normals(&positions, &[0, 1, 2]);

        assert_eq!(normals.len(), 3);
        for normal in normals {
            assert!(
                (normal[2].abs() - 1.0).abs() < 1e-6,
                "normal should be ±Z"
            );
        }
    }
}
