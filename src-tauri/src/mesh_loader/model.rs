use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::optimize::IndexFormat;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshPart {
    /// Component name derived from the buffer file name (e.g. `Component1`).
    pub name: String,
    /// Vertices the triangles actually use, after [`super::optimize`] dropped
    /// everything the buffer held but no draw range referenced.
    pub vertex_count: u32,
    pub triangle_count: u32,
    /// base64 of a meshoptimizer-encoded stream of f32 xyz vertices.
    pub positions: String,
    /// base64 of a meshoptimizer-encoded stream of f32 xyz vertices (computed,
    /// area-weighted).
    pub normals: String,
    /// base64 of a meshoptimizer-encoded stream of f32 uv pairs; empty when the
    /// part has no UVs.
    pub uvs: String,
    /// base64 of a meshoptimizer-encoded index stream, read with `index_format`.
    pub indices: String,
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
    /// The Modding Studio recolour pass this part's colour map goes through in
    /// game, when it runs one. `None` means the mod shows the texel it ships.
    pub recolor: Option<RecolorSpec>,
}

/// One decoded texture a part points at, shared by every part that binds it.
#[derive(Debug, Clone, Serialize)]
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
}

/// One Modding Studio recolour pass (`StudioSliders/recolor.hlsl`), read from
/// the `$ms_color_<id>_*` constants the tool writes. The mod runs it over a
/// texture before the game shades it, so the preview applies the same transform
/// and shows the colour the mod is meant to have rather than the raw file.
#[derive(Debug, Clone, PartialEq, Serialize)]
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
#[derive(Debug, Clone, Serialize)]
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
#[serde(rename_all = "camelCase")]
pub struct PreviewToggleValue {
    /// Variable name without the `$`; compared case-insensitively.
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshPreview {
    pub mod_folder: String,
    /// Importer id of the game profile this mod belongs to (`ZZMI`, `GIMI`,
    /// `SRMI`, `WWMI`, `EFMI`, `HIMI`), used by the 3D viewer for engine-native
    /// normal-map green polarity and default orientation.
    pub importer: String,
    pub parts: Vec<MeshPart>,
    /// Every decoded texture the parts point at, keyed by [`MeshPart::texture`].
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
