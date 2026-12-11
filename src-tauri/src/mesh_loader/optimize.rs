//! meshoptimizer's pass over one previewed part.
//!
//! Two jobs, both about the same buffer: the webview draws it and the IPC bridge
//! carries it.
//!
//! 1. **Compaction and ordering.** Vertices no triangle references are dropped,
//!    binary-identical vertices collapse into one, and what survives is ordered
//!    the way the GPU's post-transform cache and its fetch units want it. Every
//!    triangle still names the same three vertices with the same attributes, so
//!    the frame is unchanged: only the buffer the draw reads shrinks.
//! 2. **Encoding.** The survivors are encoded with meshoptimizer's vertex and
//!    index codecs and shipped as base64 of the encoded bytes. Byte-exact (the
//!    vertex codec is lossless) and much smaller than base64 of raw floats; the
//!    viewer decodes with the same library's WebAssembly decoder
//!    (`three/examples/jsm/libs/meshopt_decoder.module.js`).
//!
//! The vertex codec is pinned to format version 0 on purpose: version 1 needs a
//! decoder from meshoptimizer 0.23 or newer, and the viewer ships the build
//! three bundles.

use std::borrow::Cow;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use meshopt::{
    encode_index_buffer, encode_index_sequence, encode_vertex_buffer_level,
    generate_vertex_remap_multi, optimize_vertex_cache_in_place, optimize_vertex_fetch_remap,
    remap_index_buffer, remap_vertex_buffer, VertexStream,
};
use serde::Serialize;

use crate::error::{AppError, AppResult};

/// The widest vertex count the 16-bit index codec can address.
const MAX_U16_VERTICES: usize = 1 << 16;

/// Which index codec the viewer reads `indices` with: the triangle codec packs
/// 16-bit indices, the sequence codec carries 32-bit ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexFormat {
    U16,
    U32,
}

/// One part's streams, compacted, encoded and ready for the wire.
#[derive(Debug, Clone)]
pub struct PackedPart {
    /// base64 of a meshoptimizer-encoded stream of f32 xyz vertices.
    pub positions: String,
    /// base64 of a meshoptimizer-encoded stream of f32 xyz vertices.
    pub normals: String,
    /// base64 of a meshoptimizer-encoded stream of f32 uv vertices; empty when
    /// the part has no texcoords at all.
    pub uvs: String,
    /// base64 of a meshoptimizer-encoded index stream.
    pub indices: String,
    pub index_format: IndexFormat,
    /// Vertices the triangles actually use, after compaction.
    pub vertex_count: u32,
    pub triangle_count: u32,
    /// Bytes the four streams took before encoding and after, for the log.
    pub raw_bytes: usize,
    pub encoded_bytes: usize,
}

/// Compact, reorder and encode one part.
///
/// `positions` and `normals` are one element per vertex in the same order, `uvs`
/// is the same or `None`, and `indices` indexes them in triples.
pub fn pack_part(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: Option<&[[f32; 2]]>,
    indices: &[u32],
) -> AppResult<PackedPart> {
    let raw_bytes = byte_len(positions) + byte_len(normals) + uvs.map_or(0, byte_len) + indices.len() * 4;

    // The codecs read one vertex per stream for `vertex_count` vertices, so
    // unequal streams are refused here rather than read past (this is the
    // library's unsafe boundary), and a part with no triangles has nothing to
    // encode.
    let mismatched =
        normals.len() != positions.len() || uvs.is_some_and(|uvs| uvs.len() != positions.len());
    let indices = drawable_indices(indices, positions.len());
    if indices.is_empty() || positions.is_empty() || mismatched {
        return Ok(PackedPart {
            positions: String::new(),
            normals: String::new(),
            uvs: String::new(),
            indices: String::new(),
            index_format: IndexFormat::U32,
            vertex_count: 0,
            triangle_count: 0,
            raw_bytes,
            encoded_bytes: 0,
        });
    }

    let (positions, normals, uvs, indices) = compact(positions, normals, uvs, &indices);
    let vertex_count = positions.len();

    let position_bytes = encode_vertices(&positions)?;
    let normal_bytes = encode_vertices(&normals)?;
    let uv_bytes = match &uvs {
        Some(uvs) => encode_vertices(uvs)?,
        None => Vec::new(),
    };
    let (index_bytes, index_format) = encode_indices(&indices, vertex_count)?;

    let encoded_bytes =
        position_bytes.len() + normal_bytes.len() + uv_bytes.len() + index_bytes.len();

    Ok(PackedPart {
        positions: STANDARD.encode(&position_bytes),
        normals: STANDARD.encode(&normal_bytes),
        uvs: STANDARD.encode(&uv_bytes),
        indices: STANDARD.encode(&index_bytes),
        index_format,
        vertex_count: vertex_count as u32,
        triangle_count: (indices.len() / 3) as u32,
        raw_bytes,
        encoded_bytes,
    })
}

/// Bytes one `[f32; N]` vertex stream takes.
fn byte_len<T: Sized>(vertices: &[T]) -> usize {
    vertices.len() * std::mem::size_of::<T>()
}

/// The triangles a vertex buffer can actually address.
///
/// A dump can declare indices past the end of the position buffer it draws - the
/// buffer's own size is the only bound the format gives. meshoptimizer indexes
/// the vertex data with every index it is handed, so such a triangle is dropped
/// here: it is the same triangle the viewer's own sanity pass drops, and it is
/// dropped before the library can read past the buffer for it.
fn drawable_indices(indices: &[u32], vertex_count: usize) -> Cow<'_, [u32]> {
    if indices.iter().all(|index| (*index as usize) < vertex_count) {
        return Cow::Borrowed(indices);
    }

    Cow::Owned(
        indices
            .chunks_exact(3)
            .filter(|triangle| triangle.iter().all(|index| (*index as usize) < vertex_count))
            .flatten()
            .copied()
            .collect(),
    )
}

/// Drop unused and duplicate vertices, then put the survivors and the triangles
/// in the GPU's order. Same triangles, same attributes, smaller buffers.
fn compact<'a>(
    positions: &'a [[f32; 3]],
    normals: &'a [[f32; 3]],
    uvs: Option<&'a [[f32; 2]]>,
    indices: &[u32],
) -> (
    Vec<[f32; 3]>,
    Vec<[f32; 3]>,
    Option<Vec<[f32; 2]>>,
    Vec<u32>,
) {
    let vertex_count = positions.len();

    // Content-addressed across every stream at once: two vertices are the same
    // vertex only when their position, normal and UV all match byte for byte,
    // and one no triangle references gets no slot at all.
    let mut streams = vec![
        VertexStream::new::<[f32; 3]>(positions.as_ptr()),
        VertexStream::new::<[f32; 3]>(normals.as_ptr()),
    ];
    if let Some(uvs) = uvs {
        streams.push(VertexStream::new::<[f32; 2]>(uvs.as_ptr()));
    }

    let (unique, remap) = generate_vertex_remap_multi(vertex_count, &streams, Some(indices));
    let mut indices = remap_index_buffer(Some(indices), unique, &remap);
    let positions = remap_vertex_buffer(positions, unique, &remap);
    let normals = remap_vertex_buffer(normals, unique, &remap);
    let uvs = uvs.map(|uvs| remap_vertex_buffer(uvs, unique, &remap));

    // Two passes, in meshoptimizer's order: the post-transform cache first, then
    // the vertex fetch order, which is what makes the vertex buffer a linear
    // read. Both only reorder.
    optimize_vertex_cache_in_place(&mut indices, unique);
    let fetch = optimize_vertex_fetch_remap(&indices, unique);
    let count = fetch.len();
    let indices = remap_index_buffer(Some(&indices), count, &fetch);

    // The remap tables only hold slots for referenced vertices, so the sources
    // are cut to the table's length: the C side reads one entry per source
    // vertex.
    (
        remap_vertex_buffer(&positions[..count], count, &fetch),
        remap_vertex_buffer(&normals[..count], count, &fetch),
        uvs.map(|uvs| remap_vertex_buffer(&uvs[..count], count, &fetch)),
        indices,
    )
}

/// meshoptimizer's vertex codec, format version 0 (see the module docs).
fn encode_vertices<T>(vertices: &[T]) -> AppResult<Vec<u8>> {
    encode_vertex_buffer_level(vertices, 2, Some(0))
        .map_err(|error| AppError::Preview(format!("A vertex stream could not be encoded: {error}")))
}

/// The narrowest index codec the part's vertex count allows: the triangle codec
/// for 16-bit indices, the sequence codec beyond that.
fn encode_indices(indices: &[u32], vertex_count: usize) -> AppResult<(Vec<u8>, IndexFormat)> {
    let fail = |error: &dyn std::fmt::Display| {
        AppError::Preview(format!("The index buffer could not be encoded: {error}"))
    };

    if vertex_count <= MAX_U16_VERTICES {
        encode_index_buffer(indices, vertex_count)
            .map(|bytes| (bytes, IndexFormat::U16))
            .map_err(|error| fail(&error))
    } else {
        encode_index_sequence(indices, vertex_count)
            .map(|bytes| (bytes, IndexFormat::U32))
            .map_err(|error| fail(&error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshopt::{decode_index_buffer, decode_index_sequence, decode_vertex_buffer};

    /// What the viewer gets: the four streams, decoded back to arrays.
    struct Decoded {
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
        uvs: Option<Vec<[f32; 2]>>,
        indices: Vec<u32>,
    }

    fn decode(packed: &PackedPart) -> Decoded {
        use base64::{engine::general_purpose::STANDARD, Engine as _};

        let vertex_count = packed.vertex_count as usize;
        let index_count = packed.triangle_count as usize * 3;
        let positions = decode_vertex_buffer::<[f32; 3]>(
            &STANDARD.decode(&packed.positions).expect("base64"),
            vertex_count,
        )
        .expect("positions");
        let normals = decode_vertex_buffer::<[f32; 3]>(
            &STANDARD.decode(&packed.normals).expect("base64"),
            vertex_count,
        )
        .expect("normals");
        let uvs = (!packed.uvs.is_empty()).then(|| {
            decode_vertex_buffer::<[f32; 2]>(
                &STANDARD.decode(&packed.uvs).expect("base64"),
                vertex_count,
            )
            .expect("uvs")
        });
        let bytes = STANDARD.decode(&packed.indices).expect("base64");
        let indices = match packed.index_format {
            IndexFormat::U16 => decode_index_buffer::<u16>(&bytes, index_count)
                .expect("u16 indices")
                .into_iter()
                .map(u32::from)
                .collect(),
            IndexFormat::U32 => {
                decode_index_sequence::<u32>(&bytes, index_count).expect("u32 indices")
            }
        };

        Decoded {
            positions,
            normals,
            uvs,
            indices,
        }
    }

    /// Every triangle as the three attribute sets it draws with, so two meshes
    /// can be compared without depending on vertex or triangle order.
    fn triangles(
        positions: &[[f32; 3]],
        normals: &[[f32; 3]],
        uvs: Option<&[[f32; 2]]>,
        indices: &[u32],
    ) -> Vec<String> {
        let mut out: Vec<String> = indices
            .chunks_exact(3)
            .map(|triangle| {
                let mut corners: Vec<String> = triangle
                    .iter()
                    .map(|index| {
                        let index = *index as usize;
                        format!(
                            "{:?}|{:?}|{:?}",
                            positions[index],
                            normals[index],
                            uvs.map(|uvs| uvs[index])
                        )
                    })
                    .collect();
                corners.sort();
                corners.join(" ")
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn packing_drops_unused_and_duplicate_vertices_and_keeps_every_triangle() {
        // A quad plus a vertex no triangle references, a duplicate of the quad's
        // first corner (same position, normal and UV), and a UV-less variant.
        let positions = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [42.0, 42.0, 42.0],
            [1.0, 0.0, 0.0],
        ];
        let normals = vec![[0.0, 0.0, 1.0]; 6];
        let uvs = vec![
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, 1.0],
            [0.0, 1.0],
            [0.5, 0.5],
            [1.0, 0.0],
        ];
        // Vertex 4 is never drawn and vertex 5 is vertex 1 again.
        let indices = vec![0, 1, 2, 0, 2, 3, 5, 1, 2];

        let packed = pack_part(&positions, &normals, Some(&uvs), &indices).expect("packed");
        let decoded = decode(&packed);

        assert_eq!(packed.vertex_count, 4, "unused and duplicate vertices go");
        assert_eq!(packed.triangle_count, 3);
        assert_eq!(packed.index_format, IndexFormat::U16);
        assert_eq!(decoded.indices.len(), indices.len());
        assert_eq!(decoded.normals.len(), 4);
        assert_eq!(decoded.uvs.as_ref().map(Vec::len), Some(4));

        assert_eq!(
            triangles(&decoded.positions, &decoded.normals, decoded.uvs.as_deref(), &decoded.indices),
            triangles(&positions, &normals, Some(&uvs), &indices),
            "the same triangles, drawn from a smaller buffer"
        );
        assert!(
            packed.encoded_bytes < packed.raw_bytes,
            "encoding shrank nothing: {} of {} bytes",
            packed.encoded_bytes,
            packed.raw_bytes
        );
    }

    #[test]
    fn a_part_without_texcoords_packs_without_a_uv_stream() {
        let positions = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let normals = vec![[0.0, 0.0, 1.0]; 3];

        let packed = pack_part(&positions, &normals, None, &[0, 1, 2]).expect("packed");
        let decoded = decode(&packed);

        assert!(packed.uvs.is_empty() && decoded.uvs.is_none());
        assert_eq!(
            triangles(&decoded.positions, &decoded.normals, None, &decoded.indices),
            triangles(&positions, &normals, None, &[0, 1, 2])
        );
    }

    #[test]
    fn a_part_with_no_triangles_packs_to_nothing() {
        let positions = vec![[0.0, 0.0, 0.0]];
        let normals = vec![[0.0, 0.0, 1.0]];

        let packed = pack_part(&positions, &normals, None, &[]).expect("packed");

        assert_eq!(packed.vertex_count, 0);
        assert_eq!(packed.triangle_count, 0);
        assert!(packed.positions.is_empty() && packed.indices.is_empty());
    }

    #[test]
    fn a_triangle_reaching_past_the_vertex_buffer_is_dropped_before_the_codecs() {
        let positions = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let normals = vec![[0.0, 0.0, 1.0]; 3];

        // The second triangle names vertex 9, which this buffer has no vertex
        // for: the library indexes the vertices with it, so it must not reach it.
        let packed = pack_part(&positions, &normals, None, &[0, 1, 2, 0, 1, 9]).expect("packed");
        let decoded = decode(&packed);

        assert_eq!(packed.triangle_count, 1);
        assert_eq!(packed.vertex_count, 3);
        assert_eq!(
            triangles(&decoded.positions, &decoded.normals, None, &decoded.indices),
            triangles(&positions, &normals, None, &[0, 1, 2])
        );
    }

    #[test]
    fn a_mesh_beyond_16_bit_vertex_indices_uses_the_32_bit_codec() {
        // The counts alone decide the codec, so nothing has to be allocated to
        // prove which one a huge part picks.
        let (bytes, format) = encode_indices(&[0, 1, 2], MAX_U16_VERTICES + 1).expect("encoded");
        assert_eq!(format, IndexFormat::U32);
        assert_eq!(
            decode_index_sequence::<u32>(&bytes, 3).expect("u32"),
            vec![0, 1, 2]
        );

        let (bytes, format) = encode_indices(&[0, 1, 2], MAX_U16_VERTICES).expect("encoded");
        assert_eq!(format, IndexFormat::U16);
        assert_eq!(
            decode_index_buffer::<u16>(&bytes, 3).expect("u16"),
            vec![0, 1, 2]
        );
    }
}
