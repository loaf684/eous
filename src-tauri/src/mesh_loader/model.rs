use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::texture::{TextureEncoding, TextureMipLevel};

use super::optimize::IndexFormat;

/// Magic header for the binary mesh preview IPC envelope (`ZZMP` v1).
pub const PREVIEW_BINARY_MAGIC: &[u8; 4] = b"ZZMP";

#[derive(Debug, Clone)]
pub struct MeshPart {
    /// Component name derived from the buffer file name (e.g. `Component1`).
    pub name: String,
    /// Vertices the triangles actually use, after [`super::optimize`] dropped
    /// everything the buffer held but no draw range referenced.
    pub vertex_count: u32,
    pub triangle_count: u32,
    /// meshoptimizer-encoded stream of f32 xyz vertices.
    pub positions: Vec<u8>,
    /// meshoptimizer-encoded stream of f32 xyz normals.
    pub normals: Vec<u8>,
    /// meshoptimizer-encoded stream of f32 uv pairs; empty when the part has no UVs.
    pub uvs: Vec<u8>,
    /// meshoptimizer-encoded index stream, read with `index_format`.
    pub indices: Vec<u8>,
    /// Which index codec encoded `indices`.
    pub index_format: IndexFormat,
    /// Key into [`MeshPreview::textures`] for the matched DDS, when one decoded.
    /// Parts that bind one file share its entry instead of carrying a copy of
    /// the image each.
    pub texture: Option<String>,
    /// Key into [`MeshPreview::textures`] for the normal map this part is shaded
    /// with, when the mod ships one that clearly belongs to it. The viewer feeds
    /// it to the material so the surface keeps the relief the game shows.
    pub normal: Option<String>,
    /// Key into [`MeshPreview::textures`] for the linear LightMap (AO / specular
    /// intensity / ramp mask) paired with this part, when shipped.
    pub light_map: Option<String>,
    /// Key into [`MeshPreview::textures`] for the linear MaterialMap (metalness /
    /// gloss / material mask) paired with this part, when shipped.
    pub material_map: Option<String>,
    /// The Modding Studio recolour pass this part's colour map goes through in
    /// game, when it runs one. `None` means the mod shows the texel it ships.
    pub recolor: Option<RecolorSpec>,
    /// Draw opacity below 1 when the mod draws this part through the TTLib
    /// transparency API (`Dracaene`'s see-through dress), `None` for opaque.
    pub opacity: Option<f32>,
}

/// Byte offset and length of one binary stream inside the tail of a `ZZMP`
/// preview response envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ByteSpan {
    pub offset: u32,
    pub length: u32,
}

/// JSON metadata header for one [`MeshPart`] inside a `ZZMP` binary preview
/// payload; stream bytes live in the contiguous binary tail at the given spans.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MeshPartHeader {
    pub name: String,
    pub vertex_count: u32,
    pub triangle_count: u32,
    pub positions: ByteSpan,
    pub normals: ByteSpan,
    pub uvs: ByteSpan,
    pub indices: ByteSpan,
    pub index_format: IndexFormat,
    pub texture: Option<String>,
    pub normal: Option<String>,
    pub light_map: Option<String>,
    pub material_map: Option<String>,
    pub recolor: Option<RecolorSpec>,
    pub opacity: Option<f32>,
}

/// JSON header carried at the front of a `ZZMP` binary preview envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MeshPreviewHeader {
    pub mod_folder: String,
    pub importer: String,
    pub parts: Vec<MeshPartHeader>,
    pub textures: BTreeMap<String, PreviewTexture>,
    pub warnings: Vec<String>,
    pub toggles_applied: bool,
    pub toggles: Vec<PreviewToggle>,
}

/// One prepared texture a part points at, shared by every part that binds it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PreviewTexture {
    /// Size of the prepared pixels, so the viewer can size its GPU texture.
    pub width: u32,
    pub height: u32,
    /// True for a colour map, which is stored in sRGB and has to be decoded to
    /// linear before shading. Data maps (normal) are already linear.
    pub srgb: bool,
    /// True when the texture has a non-opaque alpha channel (cutout
    /// hair/cloth). The viewer turns this into an alpha test so those cards
    /// render the way the game's masked shader draws them.
    pub has_alpha: bool,
    /// Pixel format returned by `load_preview_texture_bytes`: raw `rgba` or a
    /// GPU block-compressed format (`bc1`/`bc3`/`bc5`/`bc7`).
    pub encoding: TextureEncoding,
    /// Per-mip dimensions and byte lengths for compressed textures (empty for
    /// raw RGBA where Three.js generates mipmaps on the GPU).
    pub mip_levels: Vec<TextureMipLevel>,
    /// True when a compressed normal map lacks a blue channel (BC5 or flat-B)
    /// and the viewer shader reconstructs `Z` on the GPU.
    pub rebuild_normal_z: bool,
}

/// One Modding Studio recolour pass (`StudioSliders/recolor.hlsl`), read from
/// the `$ms_color_<id>_*` constants the tool writes. The mod runs it over a
/// texture before the game shades it, so the preview applies the same transform
/// and shows the colour the mod is meant to have rather than the raw file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RecolorSpec {
    /// 0 hue/saturation/lightness, 1 luminance × tint, 2 shadow→tint→highlight.
    pub mode: f32,
    pub hue: f32,
    pub saturation: f32,
    pub lightness: f32,
    /// Blend between the source texel and the transformed one.
    pub strength: f32,
    pub contrast: f32,
    /// Ramp ends the shadow/highlight modes interpolate between.
    pub shadow: [f32; 3],
    pub highlight: [f32; 3],
}

/// One mod toggle the preview can change: a `[Key*]`-bound `$variable` that
/// gates a resource binding, and the values it is known to take. Only variables
/// whose value actually changes the rendered mesh are reported, so the viewer
/// never shows a control that does nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PreviewToggle {
    /// Lower-cased variable name without the `$` (e.g. `swapkey`).
    pub name: String,
    /// Human-readable label derived from the variable name.
    pub label: String,
    /// Value the preview is currently rendered with (a user override when one
    /// was sent, otherwise the INI default / saved `d3dx_user.ini` value).
    pub value: String,
    /// Every value the INI is known to compare or assign this variable,
    /// numeric and sorted. Always at least two entries when a toggle is shown.
    pub options: Vec<String>,
}

/// A user-chosen toggle value sent from the viewer. Overrides the INI default
/// and the saved `d3dx_user.ini` state for the lifetime of one preview build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PreviewToggleValue {
    /// Variable name without the `$`; compared case-insensitively.
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct MeshPreview {
    pub mod_folder: String,
    /// Importer id of the game profile this mod belongs to (`ZZMI`, `GIMI`,
    /// `SRMI`, `WWMI`, `EFMI`, `HIMI`), used by the 3D viewer for engine-native
    /// normal-map green polarity and default orientation.
    pub importer: String,
    pub parts: Vec<MeshPart>,
    /// Every prepared texture the parts point at, keyed by [`MeshPart::texture`].
    /// One entry per file, however many parts bind it.
    pub textures: BTreeMap<String, PreviewTexture>,
    pub warnings: Vec<String>,
    /// True when the preview was filtered by the in-game toggle state (INI
    /// defaults or the values saved in 3DMigoto's `d3dx_user.ini`).
    pub toggles_applied: bool,
    /// Mod toggles the viewer may change, each already proven to alter the
    /// rendered mesh. Empty when no `$variable` gates a binding.
    pub toggles: Vec<PreviewToggle>,
}

impl MeshPreview {
    /// Pack the preview into the `ZZMP` binary IPC envelope:
    /// `[4B "ZZMP"][4B json_len LE][json_len bytes UTF-8 header][raw meshopt streams...]`.
    ///
    /// Eliminates base64 inflation (+33%) and JSON/atob overhead on large models;
    /// the viewer slices `Uint8Array` views directly out of the single `ArrayBuffer`.
    pub fn to_binary_payload(&self) -> AppResult<Vec<u8>> {
        let total_stream_bytes: usize = self
            .parts
            .iter()
            .map(|p| p.positions.len() + p.normals.len() + p.uvs.len() + p.indices.len())
            .sum();

        let mut binary_tail = Vec::with_capacity(total_stream_bytes);
        let mut part_headers = Vec::with_capacity(self.parts.len());

        let mut append_span = |bytes: &[u8]| -> AppResult<ByteSpan> {
            let offset = u32::try_from(binary_tail.len()).map_err(|_| {
                AppError::Preview("Preview mesh stream exceeds 4 GiB wire limit.".to_string())
            })?;
            let length = u32::try_from(bytes.len()).map_err(|_| {
                AppError::Preview("Preview mesh stream exceeds 4 GiB wire limit.".to_string())
            })?;
            binary_tail.extend_from_slice(bytes);
            Ok(ByteSpan { offset, length })
        };

        for part in &self.parts {
            let positions = append_span(&part.positions)?;
            let normals = append_span(&part.normals)?;
            let uvs = append_span(&part.uvs)?;
            let indices = append_span(&part.indices)?;

            part_headers.push(MeshPartHeader {
                name: part.name.clone(),
                vertex_count: part.vertex_count,
                triangle_count: part.triangle_count,
                positions,
                normals,
                uvs,
                indices,
                index_format: part.index_format,
                texture: part.texture.clone(),
                normal: part.normal.clone(),
                light_map: part.light_map.clone(),
                material_map: part.material_map.clone(),
                recolor: part.recolor.clone(),
                opacity: part.opacity,
            });
        }

        let header = MeshPreviewHeader {
            mod_folder: self.mod_folder.clone(),
            importer: self.importer.clone(),
            parts: part_headers,
            textures: self.textures.clone(),
            warnings: self.warnings.clone(),
            toggles_applied: self.toggles_applied,
            toggles: self.toggles.clone(),
        };

        let header_json = serde_json::to_vec(&header)
            .map_err(|error| AppError::Preview(format!("Failed to serialize preview header: {error}")))?;
        let header_len = u32::try_from(header_json.len())
            .map_err(|_| AppError::Preview("Preview metadata header is too large.".to_string()))?;

        let mut envelope = Vec::with_capacity(8 + header_json.len() + binary_tail.len());
        envelope.extend_from_slice(PREVIEW_BINARY_MAGIC);
        envelope.extend_from_slice(&header_len.to_le_bytes());
        envelope.extend_from_slice(&header_json);
        envelope.extend_from_slice(&binary_tail);
        Ok(envelope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_envelope_round_trips_header_and_stream_spans() {
        let preview = MeshPreview {
            mod_folder: "TestMod".to_string(),
            importer: "ZZMI".to_string(),
            parts: vec![MeshPart {
                name: "Body".to_string(),
                vertex_count: 3,
                triangle_count: 1,
                positions: vec![1, 2, 3, 4],
                normals: vec![5, 6],
                uvs: vec![7, 8, 9],
                indices: vec![10, 11],
                index_format: IndexFormat::U16,
                texture: Some("tex_a".to_string()),
                normal: None,
                light_map: None,
                material_map: None,
                recolor: None,
                opacity: None,
            }],
            textures: BTreeMap::from([(
                "tex_a".to_string(),
                PreviewTexture {
                    width: 512,
                    height: 512,
                    srgb: true,
                    has_alpha: false,
                    encoding: TextureEncoding::Bc7,
                    mip_levels: vec![TextureMipLevel {
                        width: 512,
                        height: 512,
                        byte_length: 262_144,
                    }],
                    rebuild_normal_z: false,
                },
            )]),
            warnings: vec![],
            toggles_applied: false,
            toggles: vec![],
        };

        let bytes = preview.to_binary_payload().expect("pack");
        assert_eq!(&bytes[0..4], PREVIEW_BINARY_MAGIC);
        let meta_len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let header: MeshPreviewHeader =
            serde_json::from_slice(&bytes[8..8 + meta_len]).expect("header json");
        let tail = &bytes[8 + meta_len..];

        assert_eq!(header.mod_folder, "TestMod");
        assert_eq!(header.parts.len(), 1);
        let p = &header.parts[0];
        assert_eq!(
            &tail[p.positions.offset as usize..(p.positions.offset + p.positions.length) as usize],
            &[1, 2, 3, 4]
        );
        assert_eq!(
            &tail[p.normals.offset as usize..(p.normals.offset + p.normals.length) as usize],
            &[5, 6]
        );
        assert_eq!(
            &tail[p.uvs.offset as usize..(p.uvs.offset + p.uvs.length) as usize],
            &[7, 8, 9]
        );
        assert_eq!(
            &tail[p.indices.offset as usize..(p.indices.offset + p.indices.length) as usize],
            &[10, 11]
        );
    }

    #[test]
    fn exports_preview_ipc_typescript_bindings() {
        use std::path::Path;
        use ts_rs::TS;

        let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/types/generated");
        std::fs::create_dir_all(&out_dir).expect("create generated types dir");

        MeshPreviewHeader::export_all_to(&out_dir).expect("export MeshPreviewHeader");
        PreviewToggleValue::export_all_to(&out_dir).expect("export PreviewToggleValue");
        crate::texture::GpuTextureSupport::export_all_to(&out_dir)
            .expect("export GpuTextureSupport");
        crate::mesh_loader::commands::SavedToggles::export_all_to(&out_dir)
            .expect("export SavedToggles");
        crate::mesh_loader::commands::PreviewToggleState::export_all_to(&out_dir)
            .expect("export PreviewToggleState");
    }
}
