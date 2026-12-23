//! Texture decoding for the 3D preview.
//!
//! 3DMigoto mods ship DDS textures, almost always BC7 (ZZZ) or BC1/BC3. The
//! decoder is pure Rust, and previews are capped at [`PREVIEW_MAX_SIDE`] and
//! sent to the webview as raw RGBA so it never has to deal with
//! block-compressed data.

pub mod dds;

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::texture::dds::{DdsFormat, DdsHeader};

const MAX_TEXTURE_BYTES: u64 = 96 * 1024 * 1024;
/// Preview textures are capped at 4096 px per side when decoded on the CPU or
/// selecting from an embedded mip chain. Single-mip GPU-compressed diffuse
/// atlases (e.g. 8192x8192 BC7) can pass directly up to [`GPU_SINGLE_MIP_MAX_SIDE`].
const PREVIEW_MAX_SIDE: usize = 4096;
/// Maximum side for a single-mip GPU-compressed diffuse atlas passed without
/// CPU decompression (bounded further by the client's `MAX_TEXTURE_SIZE`).
const GPU_SINGLE_MIP_MAX_SIDE: usize = 8192;
/// Auxiliary data maps (normal maps) are capped at 2048 px: visually identical
/// relief on screen, while 8K/4K normal maps load 4x faster and take 1/4 the
/// RAM and GPU upload bandwidth.
const DATA_MAX_SIDE: usize = 2048;
/// Maximum side for a tiny CPU probe used to inspect alpha coverage or normal
/// blue-channel validity on compressed DDS files (<2 ms).
const PROBE_MAX_SIDE: usize = 256;
const NORMAL_PROBE_MAX_SIDE: usize = 128;
/// Sources above this are decoded from a pre-filtered DDS mipmap (when present)
/// or a sampled block grid instead of the whole base mip.
#[cfg(test)]
const MAX_DECODE_SIDE: usize = PREVIEW_MAX_SIDE;

/// Pixel encoding carried in [`PreparedTexture::bytes`] for GPU upload.
///
/// When the client's WebGL2 context supports the corresponding compressed
/// texture extension, DDS surfaces in BC1/BC3/BC5/BC7 are passed directly as
/// block-compressed mip chains — skipping CPU decompression and shrinking
/// IPC, RAM, and VRAM by 4–8×.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum TextureEncoding {
    Rgba,
    Bc1,
    Bc3,
    Bc5,
    Bc7,
}

/// Dimensions and byte length of one mip level inside [`PreparedTexture::bytes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TextureMipLevel {
    pub width: u32,
    pub height: u32,
    pub byte_length: u32,
}

/// WebGL2 compressed texture capabilities reported by the frontend once per
/// session. Default (`all false`) forces CPU RGBA decoding (used by tests and
/// fallback GPUs without compressed texture extensions).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default)]
pub struct GpuTextureSupport {
    pub bc1: bool,
    pub bc1_srgb: bool,
    pub bc3: bool,
    pub bc3_srgb: bool,
    pub bc5: bool,
    pub bc7: bool,
    pub bc7_srgb: bool,
    /// WebGL `MAX_TEXTURE_SIZE` (0 = unknown, defaults conservatively to 4096).
    pub max_texture_size: u32,
}

impl GpuTextureSupport {
    pub fn has_any_compressed(&self) -> bool {
        self.bc1 || self.bc1_srgb || self.bc3 || self.bc3_srgb || self.bc5 || self.bc7 || self.bc7_srgb
    }

    pub fn supports(&self, format: DdsFormat, srgb: bool) -> Option<TextureEncoding> {
        match format {
            DdsFormat::Bc1 if (srgb && self.bc1_srgb) || (!srgb && self.bc1) => {
                Some(TextureEncoding::Bc1)
            }
            DdsFormat::Bc3 if (srgb && self.bc3_srgb) || (!srgb && self.bc3) => {
                Some(TextureEncoding::Bc3)
            }
            // BC5 is strictly two-channel linear RG data (tangent-space normals).
            DdsFormat::Bc5 if !srgb && self.bc5 => Some(TextureEncoding::Bc5),
            DdsFormat::Bc7 if (srgb && self.bc7_srgb) || (!srgb && self.bc7) => {
                Some(TextureEncoding::Bc7)
            }
            _ => None,
        }
    }

    fn effective_max_side(&self) -> usize {
        if self.max_texture_size >= 2048 {
            (self.max_texture_size as usize).min(GPU_SINGLE_MIP_MAX_SIDE)
        } else {
            PREVIEW_MAX_SIDE
        }
    }

    fn cache_tag(&self, srgb: bool) -> String {
        let mut bits = 0u8;
        if srgb {
            if self.bc1_srgb {
                bits |= 1;
            }
            if self.bc3_srgb {
                bits |= 2;
            }
            if self.bc7_srgb {
                bits |= 4;
            }
        } else {
            if self.bc1 {
                bits |= 1;
            }
            if self.bc3 {
                bits |= 2;
            }
            if self.bc5 {
                bits |= 4;
            }
            if self.bc7 {
                bits |= 8;
            }
        }
        if bits == 0 {
            "rgba".to_string()
        } else {
            format!("g{bits:x}-{}", self.effective_max_side())
        }
    }
}

#[derive(Debug, Clone)]
pub struct DecodedTexture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// A decoded base mip plus how coarsely it had to be sampled.
#[derive(Debug, Clone)]
pub struct DecodedDds {
    pub texture: DecodedTexture,
    /// Blocks (compressed) or pixels (uncompressed) skipped per axis. 1 means
    /// the whole base mip was decoded.
    pub stride: usize,
}

/// BC6H mode 15 stores 16-bit endpoints, and `texture2ddecoder` 0.1.2 builds
/// its endpoint mask with `1u16 << endpoint_bits` - an overflow for exactly
/// this mode. A debug build panics there; a release build wraps the shift to a
/// zero mask and paints the block from endpoint 0, a silently wrong colour.
/// The mode is the first five bits of every 16-byte block (low bit first), so a
/// pre-scan turns both outcomes into one typed error.
fn bc6_uses_sixteen_bit_endpoints(source: &[u8]) -> bool {
    const BLOCK_BYTES: usize = 16;
    const SIXTEEN_BIT_MODE: u8 = 15;

    source.chunks_exact(BLOCK_BYTES).any(|block| {
        let low = block[0] & 0b11;
        let mode = if low & 0b10 != 0 {
            low | ((block[0] >> 2) & 0b111) << 2
        } else {
            low
        };
        mode == SIXTEEN_BIT_MODE
    })
}

/// Decode the base mip, sampling it when it is larger than `max_side` on either
/// axis. Colour maps that large exist (an 8192x8192 BC7 atlas is 64 MB) and
/// decoding them in full costs far more than the thumbnail they feed.
/// Block rows one decode band covers, so every core gets a slice of the image.
fn band_rows(blocks_y: usize, bands: usize) -> usize {
    blocks_y.div_ceil(bands.max(1)).max(1)
}

/// Decode one band of block rows into its slice of the image.
fn decode_band(
    format: DdsFormat,
    source: &[u8],
    width: usize,
    height: usize,
    pixels: &mut [u32],
) -> Result<(), AppError> {
    let decoded = match format {
        DdsFormat::Bc1 => texture2ddecoder::decode_bc1(source, width, height, pixels),
        DdsFormat::Bc2 => texture2ddecoder::decode_bc2(source, width, height, pixels),
        DdsFormat::Bc3 => texture2ddecoder::decode_bc3(source, width, height, pixels),
        DdsFormat::Bc4 => texture2ddecoder::decode_bc4(source, width, height, pixels),
        DdsFormat::Bc5 => texture2ddecoder::decode_bc5(source, width, height, pixels),
        DdsFormat::Bc6 => texture2ddecoder::decode_bc6_unsigned(source, width, height, pixels),
        DdsFormat::Bc7 => texture2ddecoder::decode_bc7(source, width, height, pixels),
        _ => Err("Unsupported compressed DDS format."),
    };

    decoded.map_err(|message| AppError::Texture(message.to_string()))
}

/// Decode a compressed image in horizontal bands, one band per core.
///
/// A BC block decodes from its own sixteen bytes, so a band of block rows is a
/// whole image of its own: handing each band to a thread decodes the same
/// pixels in a fraction of the wall time. This is the slowest step of a preview
/// by an order of magnitude - a 4K BC7 atlas costs seconds on one core, and a
/// mod can ship three of them.
///
/// The block decoders are third-party parsers reading a mod's bytes, so a panic
/// in one band must not take the preview down: each band catches its own and
/// becomes the same typed error a failed decode returns, which the loader
/// reports and renders as an untextured part.
fn decode_compressed_rgba(
    format: DdsFormat,
    source: &[u8],
    width: usize,
    height: usize,
) -> AppResult<Vec<u8>> {
    let row_bytes = width.div_ceil(4) * format.block_bytes();
    let blocks_y = height.div_ceil(4);
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let rows = band_rows(blocks_y, cores);
    let band_rgba_bytes = (width * rows * 4 * 4).max(4);

    let mut rgba = vec![0u8; width * height * 4];
    let mut failure: Option<AppError> = None;

    std::thread::scope(|scope| {
        let mut handles = Vec::new();

        for (index, chunk) in rgba.chunks_mut(band_rgba_bytes).enumerate() {
            let band_height = chunk.len() / (width * 4).max(1);
            let rows_here = band_height.div_ceil(4);
            let first_row = index * rows;
            let band = source.get(first_row * row_bytes..(first_row + rows_here) * row_bytes);

            let Some(band) = band else {
                failure.get_or_insert_with(|| AppError::Texture("DDS data is truncated.".to_string()));
                continue;
            };

            handles.push(scope.spawn(move || {
                let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut pixels = vec![0u32; width * band_height];
                    decode_band(format, band, width, band_height, &mut pixels)?;
                    // Swizzle 0xAARRGGBB -> RGBA directly on this worker thread
                    // instead of allocating a second 64 MiB buffer single-threaded.
                    for (pixel, out) in pixels.into_iter().zip(chunk.chunks_exact_mut(4)) {
                        out[0] = ((pixel >> 16) & 0xFF) as u8;
                        out[1] = ((pixel >> 8) & 0xFF) as u8;
                        out[2] = (pixel & 0xFF) as u8;
                        out[3] = ((pixel >> 24) & 0xFF) as u8;
                    }
                    Ok(())
                }));

                match decoded {
                    Ok(result) => result,
                    Err(_) => Err(AppError::Texture(
                        "The texture decoder failed on a corrupt block.".to_string(),
                    )),
                }
            }));
        }

        for handle in handles {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    failure.get_or_insert(error);
                }
                Err(_) => {
                    failure.get_or_insert_with(|| {
                        AppError::Texture(
                            "The texture decoder failed on a corrupt block.".to_string(),
                        )
                    });
                }
            }
        }
    });

    match failure {
        Some(error) => Err(error),
        None => Ok(rgba),
    }
}

/// Byte size of one mip level in a DDS surface.
fn mip_byte_size(format: DdsFormat, width: usize, height: usize) -> usize {
    if format.is_compressed() {
        width.div_ceil(4) * height.div_ceil(4) * format.block_bytes()
    } else {
        width * height * format.uncompressed_pixel_bytes().max(1)
    }
}

/// Select the highest-resolution embedded DDS mip that fits within `max_side`
/// (when the file ships mips and is larger than `max_side`). Using the file's
/// own pre-filtered mip (e.g. mip 1 = 4096×4096 for an 8192×8192 BC7 atlas)
/// avoids block-subsampling aliasing and cuts decode work by 4–16x.
fn pick_dds_mip<'a>(
    data: &'a [u8],
    header: DdsHeader,
    max_side: usize,
) -> Option<(usize, usize, &'a [u8])> {
    if header.mip_count <= 1 || header.width.max(header.height) <= max_side {
        return None;
    }

    let mut offset = 0usize;
    let mut w = header.width;
    let mut h = header.height;

    for level in 0..header.mip_count {
        let size = mip_byte_size(header.format, w, h);
        let slice = data.get(offset..offset + size)?;
        if level > 0 && w.max(h) <= max_side {
            return Some((w, h, slice));
        }
        offset += size;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }

    None
}

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn decode_png_rgba(bytes: &[u8]) -> AppResult<DecodedTexture> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|error| AppError::Texture(format!("Invalid PNG texture: {error}")))?;
    let buffer_size = reader
        .output_buffer_size()
        .ok_or_else(|| AppError::Texture("PNG texture dimensions overflow.".to_string()))?;
    if buffer_size > 256 * 1024 * 1024 {
        return Err(AppError::Texture("PNG texture is too large to decode.".to_string()));
    }
    let mut raw = vec![0u8; buffer_size];
    let info = reader
        .next_frame(&mut raw)
        .map_err(|error| AppError::Texture(format!("PNG decode failed: {error}")))?;
    let width = info.width as usize;
    let height = info.height as usize;
    let data = &raw[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(width * height * 4);
            for pixel in data.chunks_exact(3) {
                out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(width * height * 4);
            for pixel in data.chunks_exact(2) {
                out.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(width * height * 4);
            for &g in data {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        other => {
            return Err(AppError::Texture(format!(
                "Unsupported PNG color type: {other:?}"
            )));
        }
    };
    Ok(DecodedTexture {
        width,
        height,
        rgba,
    })
}

pub fn decode_dds_capped(bytes: &[u8], max_side: usize) -> AppResult<DecodedDds> {
    let header = dds::parse(bytes).map_err(AppError::Texture)?;
    let DdsHeader {
        mut width,
        mut height,
        format,
        data_offset,
        ..
    } = header;

    let data = bytes
        .get(data_offset..)
        .ok_or_else(|| AppError::Texture("DDS file contains no pixel data.".to_string()))?;

    // Prefer an embedded pre-filtered DDS mipmap over block-subsampling mip 0.
    let (data, used_mip) = match pick_dds_mip(data, header, max_side.max(1)) {
        Some((mw, mh, slice)) => {
            width = mw;
            height = mh;
            (slice, true)
        }
        None => (data, false),
    };

    let stride = if used_mip {
        1
    } else {
        width.max(height).div_ceil(max_side.max(1))
    };

    if format.is_compressed() {
        let blocks_x = width.div_ceil(4);
        let blocks_y = height.div_ceil(4);
        let required = blocks_x * blocks_y * format.block_bytes();

        if data.len() < required {
            return Err(AppError::Texture(format!(
                "DDS data is truncated ({} of {required} bytes).",
                data.len()
            )));
        }

        // Sampling keeps the decoded image whole: the gathered blocks are
        // contiguous, so the decoder sees a smaller image of the same shape.
        let sampled;
        let source: &[u8] = if stride > 1 {
            let (blocks, kept_x, kept_y) =
                subsample(&data[..required], blocks_x, blocks_y, format.block_bytes(), stride);
            sampled = blocks;
            width = kept_x * 4;
            height = kept_y * 4;
            &sampled
        } else {
            &data[..required]
        };

        if format == DdsFormat::Bc6 && bc6_uses_sixteen_bit_endpoints(source) {
            return Err(AppError::Texture(
                "BC6H mode 15 (16-bit endpoints) is not supported by the texture decoder."
                    .to_string(),
            ));
        }

        // One band of block rows per core, swizzled straight into RGBA on the
        // worker threads (eliminates the second 64 MiB allocation & single-threaded
        // push loop).
        let rgba = decode_compressed_rgba(format, source, width, height)?;

        return Ok(DecodedDds {
            texture: DecodedTexture {
                width,
                height,
                rgba,
            },
            stride,
        });
    }

    let pixel_bytes = format.uncompressed_pixel_bytes().max(1);
    let required = width * height * pixel_bytes;

    if data.len() < required {
        return Err(AppError::Texture(format!(
            "DDS data is truncated ({} of {required} bytes).",
            data.len()
        )));
    }

    let sampled_pixels;
    let source: &[u8] = if stride > 1 {
        let (pixels, kept_x, kept_y) = subsample(data, width, height, pixel_bytes, stride);
        sampled_pixels = pixels;
        width = kept_x;
        height = kept_y;
        &sampled_pixels
    } else {
        data
    };

    let mut rgba = vec![0u8; width * height * 4];

    for index in 0..width * height {
        let offset = index * pixel_bytes;
        let pixel = &source[offset..offset + pixel_bytes];

        let (red, green, blue, alpha) = match format {
            DdsFormat::Rgba8 => (pixel[0], pixel[1], pixel[2], pixel[3]),
            DdsFormat::Bgra8 => (pixel[2], pixel[1], pixel[0], pixel[3]),
            DdsFormat::Rg8 => (pixel[0], pixel[1], 0, 255),
            DdsFormat::Masked {
                bits,
                red,
                green,
                blue,
                alpha,
            } => {
                let value = if bits == 24 {
                    u32::from_le_bytes([pixel[0], pixel[1], pixel[2], 0])
                } else {
                    u32::from_le_bytes([
                        *pixel.first().unwrap_or(&0),
                        *pixel.get(1).unwrap_or(&0),
                        *pixel.get(2).unwrap_or(&0),
                        *pixel.get(3).unwrap_or(&0),
                    ])
                };

                (
                    extract_channel(value, red),
                    extract_channel(value, green),
                    extract_channel(value, blue),
                    if alpha == 0 {
                        0xFF
                    } else {
                        extract_channel(value, alpha)
                    },
                )
            }
            _ => (0, 0, 0, 0xFF),
        };

        rgba[index * 4] = red;
        rgba[index * 4 + 1] = green;
        rgba[index * 4 + 2] = blue;
        rgba[index * 4 + 3] = alpha;
    }

    Ok(DecodedDds {
        texture: DecodedTexture {
            width,
            height,
            rgba,
        },
        stride,
    })
}

/// Copy every `stride`-th block (compressed) or pixel (uncompressed) out of a
/// level, so an oversized source decodes into a smaller image of the same
/// shape. `element` is the block or pixel size in bytes; `count_x`/`count_y`
/// are the level's block or pixel counts.
fn subsample(
    data: &[u8],
    count_x: usize,
    count_y: usize,
    element: usize,
    stride: usize,
) -> (Vec<u8>, usize, usize) {
    let kept_x = count_x.div_ceil(stride);
    let kept_y = count_y.div_ceil(stride);
    let mut out = Vec::with_capacity(kept_x * kept_y * element);

    for y in (0..count_y).step_by(stride) {
        for x in (0..count_x).step_by(stride) {
            let start = (y * count_x + x) * element;
            out.extend_from_slice(&data[start..start + element]);
        }
    }

    (out, kept_x, kept_y)
}

/// Pull one channel out of a packed pixel using its DDS mask.
fn extract_channel(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }

    let shift = mask.trailing_zeros();
    let bits = mask.count_ones();
    let raw = (value & mask) >> shift;

    if bits >= 8 {
        return (raw >> (bits - 8)) as u8;
    }

    let max = (1u32 << bits) - 1;
    ((raw * 255 + max / 2) / max) as u8
}

/// Box-filter downscale; texture previews do not need full resolution.
fn downscale(width: usize, height: usize, rgba: Vec<u8>, max_side: usize) -> (usize, usize, Vec<u8>) {
    if width <= max_side && height <= max_side {
        return (width, height, rgba);
    }

    let scale = max_side as f32 / width.max(height) as f32;
    let target_width = ((width as f32 * scale).round() as usize).max(1);
    let target_height = ((height as f32 * scale).round() as usize).max(1);
    let x_ratio = width as f32 / target_width as f32;
    let y_ratio = height as f32 / target_height as f32;

    let src = rgba.as_slice();
    let mut out = vec![0u8; target_width * target_height * 4];

    // One band of target rows per core: the filter reads the whole source but
    // writes only its own rows, and a 4K atlas is 16 M pixels of box filtering.
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let row_bytes = target_width * 4;
    let band_rows = target_height.div_ceil(cores).max(1);

    std::thread::scope(|scope| {
        for (index, chunk) in out.chunks_mut(band_rows * row_bytes).enumerate() {
            let first_row = index * band_rows;
            let rows = chunk.len() / row_bytes;

            scope.spawn(move || {
                for row in 0..rows {
                    let target_y = first_row + row;
                    let y_start = (target_y as f32 * y_ratio).floor() as usize;
                    let y_end = (((target_y + 1) as f32 * y_ratio).ceil() as usize).min(height);

                    for target_x in 0..target_width {
                        let x_start = (target_x as f32 * x_ratio).floor() as usize;
                        let x_end = (((target_x + 1) as f32 * x_ratio).ceil() as usize).min(width);

                        // Coverage weighting: sum rgb * alpha, then divide by the
                        // summed alpha. Cutout atlases (hair, lace) store fully
                        // transparent black in the texels around their islands; a
                        // plain channel average would pull those black texels into
                        // the edge colour and paint a dark fringe over every
                        // cutout. Weighting by alpha keeps the edge texel the
                        // colour of the geometry that actually covers it, while a
                        // fully opaque block averages exactly as before.
                        let mut sums = [0u64; 3];
                        let mut sum_alpha = 0u64;
                        let mut samples = 0u64;

                        for y in y_start..y_end.max(y_start + 1) {
                            for x in x_start..x_end.max(x_start + 1) {
                                let offset = (y.min(height - 1) * width + x.min(width - 1)) * 4;
                                let alpha = u64::from(src[offset + 3]);
                                for (channel, sum) in sums.iter_mut().enumerate() {
                                    *sum += u64::from(src[offset + channel]) * alpha;
                                }
                                sum_alpha += alpha;
                                samples += 1;
                            }
                        }

                        let samples = samples.max(1);
                        let target = row * row_bytes + target_x * 4;
                        chunk[target + 3] = (sum_alpha / samples) as u8;
                        for (channel, sum) in sums.iter().enumerate() {
                            chunk[target + channel] = if sum_alpha == 0 {
                                0
                            } else {
                                (sum / sum_alpha) as u8
                            };
                        }
                    }
                }
            });
        }
    });

    (target_width, target_height, out)
}


/// A preview texture plus the properties the viewer needs to render it the way
/// the game does.
#[derive(Debug, Clone)]
pub struct PreparedTexture {
    /// Identity of the prepared texture: file name, source path, byte length,
    /// modification time, colour space, and GPU format capability tag. Both the
    /// Rust RAM cache and the viewer's GPU cache are keyed by it.
    pub key: String,
    pub width: usize,
    pub height: usize,
    /// Pixel format of [`Self::bytes`]: either raw RGBA or a GPU block-compressed
    /// format (`bc1`/`bc3`/`bc5`/`bc7`) ready for `compressedTexSubImage2D`.
    pub encoding: TextureEncoding,
    /// Contiguous GPU upload bytes: raw RGBA (`encoding == Rgba`) or concatenated
    /// compressed mip levels (`encoding != Rgba`).
    pub bytes: Arc<Vec<u8>>,
    /// Mip level dimensions and byte lengths when `encoding != Rgba`.
    pub mip_levels: Vec<TextureMipLevel>,
    /// True when any pixel is meaningfully transparent. Cutout hair, leaves and
    /// cloth rely on this; rendering them opaque produces the solid "cards"
    /// that read as overlapping geometry.
    pub has_alpha: bool,
    /// True when a compressed normal map lacks a valid blue channel (BC5 or
    /// flat-blue BC7/BC1/BC3) and the viewer shader must reconstruct `Z` on the GPU.
    pub rebuild_normal_z: bool,
}

/// Decoded previews, kept for the life of the process.
///
/// Switching a mod's in-game toggle rebuilds the preview and rebinds the same
/// atlases, and a 4K BC7 decode costs tens of megabytes and a visible pause, so
/// a rebuild must not decode anything it already decoded. Bounded by the total
/// size of the prepared pixels, evicting the oldest first.
static CACHE: LazyLock<Mutex<DecodeCache>> = LazyLock::new(|| Mutex::new(DecodeCache::default()));

/// Source descriptor remembered per issued texture key so a compressed texture
/// evicted from the RAM cache can be re-read from its original DDS file in a
/// few milliseconds without keeping an uncompressed disk cache copy.
#[derive(Clone)]
struct TextureSource {
    path: PathBuf,
    srgb: bool,
    gpu: Option<GpuTextureSupport>,
}

static SOURCE_INDEX: LazyLock<Mutex<HashMap<String, TextureSource>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Where prepared pixels are kept between runs. A 4K BC7 atlas costs about a
/// second to decode, and the result depends only on the file's identity - which
/// is already the cache key - so the second launch of a mod reads bytes instead
/// of decoding them. Bit-identical to a fresh decode: nothing is lossy.
static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();

const DISK_CACHE_BYTES: u64 = 1024 * 1024 * 1024;
const DISK_HEADER_BYTES: usize = 16;

/// Point the on-disk cache at a directory; called once at startup.
pub fn set_cache_dir(dir: PathBuf) {
    let _ = fs::create_dir_all(&dir);
    let _ = CACHE_DIR.set(dir);
}

fn disk_path(base_key: &str, srgb: bool) -> Option<PathBuf> {
    let dir = CACHE_DIR.get()?;
    let cap = if srgb { PREVIEW_MAX_SIDE } else { DATA_MAX_SIDE };
    Some(dir.join(format!(
        "{base_key}-{}-{cap}.bin",
        if srgb { "c" } else { "n" }
    )))
}

/// Read a prepared RGBA texture back from disk, if it is there and whole.
fn read_disk(path: &Path, key: &str) -> Option<Arc<PreparedTexture>> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() < DISK_HEADER_BYTES || &bytes[0..4] != b"ZZTX" {
        return None;
    }

    let width = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
    let height = u32::from_le_bytes(bytes[8..12].try_into().ok()?) as usize;
    let has_alpha = bytes[12] != 0;
    let pixels = width.checked_mul(height)?.checked_mul(4)?;
    if bytes.len() != DISK_HEADER_BYTES + pixels {
        return None;
    }

    Some(Arc::new(PreparedTexture {
        key: key.to_string(),
        width,
        height,
        encoding: TextureEncoding::Rgba,
        bytes: Arc::new(bytes[DISK_HEADER_BYTES..].to_vec()),
        mip_levels: Vec::new(),
        has_alpha,
        rebuild_normal_z: false,
    }))
}

fn write_disk(path: &Path, texture: &PreparedTexture) {
    if texture.encoding != TextureEncoding::Rgba {
        return;
    }
    let mut header = [0u8; DISK_HEADER_BYTES];
    header[0..4].copy_from_slice(b"ZZTX");
    header[4..8].copy_from_slice(&(texture.width as u32).to_le_bytes());
    header[8..12].copy_from_slice(&(texture.height as u32).to_le_bytes());
    header[12] = u8::from(texture.has_alpha);

    // Atomic write via temp file + rename without allocating a second 64 MiB buffer.
    let tmp = path.with_extension(format!("bin.tmp-{}", std::process::id()));
    let write_ok = fs::File::create(&tmp).and_then(|mut file| {
        use std::io::Write;
        file.write_all(&header)?;
        file.write_all(texture.bytes.as_ref())
    });
    if write_ok.is_ok() {
        let _ = fs::rename(&tmp, path);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

/// Keep the cache under its budget, oldest first. A cheap full scan: the cache
/// holds tens of files, and this runs once in a while rather than per write.
fn trim_disk_cache(dir: &Path) {
    let mut entries: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut total = 0u64;

    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        total += meta.len();
        entries.push((
            meta.modified().unwrap_or(std::time::UNIX_EPOCH),
            meta.len(),
            entry.path(),
        ));
    }

    if total <= DISK_CACHE_BYTES {
        return;
    }
    entries.sort_by_key(|(modified, _, _)| *modified);
    for (_, size, path) in entries {
        if total <= DISK_CACHE_BYTES {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

/// RAM budget for prepared pixels. A 4096x4096 RGBA map is 64 MiB, so the
/// budget has to hold several of them: at the old 96 MiB a single 4K atlas
/// evicted every other map of the mod being previewed.
const CACHE_MAX_BYTES: usize = 512 * 1024 * 1024;

#[derive(Default)]
struct DecodeCache {
    entries: HashMap<String, Arc<PreparedTexture>>,
    /// Keys in insertion order, oldest first.
    order: VecDeque<String>,
    bytes: usize,
}

impl DecodeCache {
    fn insert(&mut self, texture: Arc<PreparedTexture>) {
        if let Some(prev) = self.entries.remove(&texture.key) {
            self.bytes = self.bytes.saturating_sub(prev.bytes.len());
            self.order.retain(|k| k != &texture.key);
        }
        self.bytes += texture.bytes.len();
        self.order.push_back(texture.key.clone());
        self.entries.insert(texture.key.clone(), texture);

        while self.bytes > CACHE_MAX_BYTES && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(dropped) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(dropped.bytes.len());
            }
        }
    }
}

/// A file's identity: its name, the whole path, its length, its modification
/// time, and whether it was prepared as sRGB colour or linear data.
fn cache_key(path: &Path, metadata: &fs::Metadata, srgb: bool) -> String {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }

    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let tag = if srgb { "c" } else { "n" };

    format!("{name}@{hash:x}-{}-{modified:x}-{tag}", metadata.len())
}

/// True when the RGBA buffer has at least one partially transparent pixel.
/// Fully-opaque textures (alpha 255 everywhere) stay in the opaque render pass.
fn uses_alpha(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).any(|pixel| pixel[3] < 245)
}

/// How far an island's colour and coverage are copied into the empty space
/// around it. Two texels covers the bilinear footprint of one texel at the mip
/// levels the preview samples, at a cost of a few milliseconds on a 1024-pixel
/// atlas.
const BLEED_TEXELS: usize = 2;

/// Coverage threshold for snapping a mask: at or above this a texel is inside
/// the island, below it is empty space. The viewer's cutout test compares
/// against 0.5, so snapping here makes the texture state exactly what that test
/// will conclude.
const ALPHA_COVERAGE: u8 = 128;

/// Snap an anti-aliased mask to coverage, then grow that coverage - with the
/// colour behind it - into the empty texels around the island.
///
/// An exporter leaves a soft alpha ramp along an island border. Bilinear
/// filtering then drags the alpha of a pixel on that border toward zero, the
/// viewer's cutout test drops some of those pixels and keeps their neighbours,
/// and the model shows a dotted line of backdrop along the border - the seam
/// that has been there since the preview existed. Snapping the ramp makes the
/// mask binary, and copying the resulting coverage (and the colour it covers)
/// outward means every pixel the geometry actually covers reaches the test at
/// full coverage, while the texels the filter samples past the border carry the
/// island's own colour instead of empty black.
///
/// Only texels that have covered neighbours are filled, so empty space between
/// distant islands stays empty.
/// Whether one texel counts as inside the island.
fn is_covered(rgba: &[u8], index: usize) -> bool {
    rgba[index * 4 + 3] != 0
}

fn harden_alpha(width: usize, height: usize, rgba: &mut [u8], passes: usize) {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return;
    }

    for pixel in rgba.chunks_exact_mut(4) {
        pixel[3] = if pixel[3] >= ALPHA_COVERAGE { 255 } else { 0 };
    }

    const NEIGHBOURS: [(i32, i32); 8] = [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ];



    // Find the initial ring of transparent texels bordering covered ones across
    // all CPU cores (cuts 4K frontier discovery from ~500ms to ~60ms).
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let rows_per_band = height.div_ceil(cores).max(1);
    let view: &[u8] = rgba;
    let mut frontier: Vec<usize> = Vec::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for band in 0..cores {
            let y_start = band * rows_per_band;
            if y_start >= height {
                break;
            }
            let y_end = (y_start + rows_per_band).min(height);
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                for y in y_start..y_end {
                    let row = y * width;
                    for x in 0..width {
                        let index = row + x;
                        if is_covered(view, index) {
                            continue;
                        }
                        if NEIGHBOURS.iter().any(|(dx, dy)| {
                            let nx = x as i32 + dx;
                            let ny = y as i32 + dy;
                            nx >= 0
                                && ny >= 0
                                && nx < width as i32
                                && ny < height as i32
                                && is_covered(view, (ny as usize) * width + nx as usize)
                        }) {
                            local.push(index);
                        }
                    }
                }
                local
            }));
        }
        for handle in handles {
            if let Ok(mut local) = handle.join() {
                frontier.append(&mut local);
            }
        }
    });

    for _ in 0..passes {
        if frontier.is_empty() {
            break;
        }

        let ring = std::mem::take(&mut frontier);
        // Shared view for the planning threads; the fills are written once they
        // have all joined, so a texel filled here cannot colour its neighbour.
        let view: &[u8] = rgba;

        let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
        let band = ring.len().div_ceil(cores).max(1);
        let mut planned: Vec<(usize, [u8; 4])> = Vec::with_capacity(ring.len());

        std::thread::scope(|scope| {
            let mut handles = Vec::new();

            for slice in ring.chunks(band) {
                handles.push(scope.spawn(move || {
                    let mut planned = Vec::new();

                    for &index in slice {
                        if is_covered(view, index) {
                            continue;
                        }

                        // The colour is the mean of the covered neighbours rather
                        // than the first one found: a single texel would streak a
                        // diagonal border into the halo.
                        let x = index % width;
                        let y = index / width;
                        let mut sums = [0u32; 3];
                        let mut hits = 0u32;

                        for (dx, dy) in NEIGHBOURS {
                            let nx = x as i32 + dx;
                            let ny = y as i32 + dy;
                            if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                                continue;
                            }
                            let neighbour = (ny as usize) * width + nx as usize;
                            if !is_covered(view, neighbour) {
                                continue;
                            }
                            for (channel, sum) in sums.iter_mut().enumerate() {
                                *sum += u32::from(view[neighbour * 4 + channel]);
                            }
                            hits += 1;
                        }

                        if hits == 0 {
                            continue;
                        }

                        let mut colour = [255u8; 4];
                        for (channel, sum) in sums.iter().enumerate() {
                            colour[channel] = (sum / hits) as u8;
                        }
                        planned.push((index, colour));
                    }

                    planned
                }));
            }

            for handle in handles {
                if let Ok(mut planned_here) = handle.join() {
                    planned.append(&mut planned_here);
                }
            }
        });

        for (index, colour) in &planned {
            rgba[index * 4..index * 4 + 4].copy_from_slice(colour);
        }

        // The next ring is whatever is still empty around what this pass filled.
        let mut next: Vec<usize> = Vec::new();
        for (index, _) in &planned {
            let x = index % width;
            let y = index / width;
            for (dx, dy) in NEIGHBOURS {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                    continue;
                }
                let neighbour = (ny as usize) * width + nx as usize;
                if !is_covered(rgba, neighbour) {
                    next.push(neighbour);
                }
            }
        }

        next.sort_unstable();
        next.dedup();
        frontier = next;
    }
}

/// A prepared texture by its key, for the viewer's byte request. The key is the
/// one the preview payload carried, so the viewer never names a file path.
///
/// The in-memory budget is smaller than the whole library a session may open:
/// one of these mods binds seven 4096-wide atlases, so a long session evicts
/// atlases an earlier mod still listed. The disk entry is bit-identical to the
/// decode, so a lookup that misses in memory falls back to it and puts the
/// result back in the cache.
pub fn prepared_texture(key: &str) -> Option<Arc<PreparedTexture>> {
    {
        let cache = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(texture) = cache.entries.get(key).cloned() {
            return Some(texture);
        }
    }

    // If a texture was evicted from the RAM cache during a long session, reload
    // it from its original source (especially compressed DDS textures, which
    // intentionally skip the uncompressed disk cache).
    let source = SOURCE_INDEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(key)
        .cloned();
    if let Some(source) = source {
        if let Ok(reloaded) =
            load_preview_texture_with_gpu(&source.path, source.srgb, source.gpu.as_ref())
        {
            if reloaded.key == key {
                return Some(reloaded);
            }
        }
    }

    // Fallback for keys surviving only in the uncompressed RGBA disk cache.
    let base_key = key.split_once("::").map_or(key, |(base, _)| base);
    let texture = [true, false]
        .into_iter()
        .filter_map(|srgb| disk_path(base_key, srgb))
        .find_map(|path| read_disk(&path, key))?;

    let mut cache = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.insert(texture.clone());
    Some(texture)
}

/// True when a normal map's blue channel is missing or flat (two-channel BC5/RG8
/// or maps whose blue sits near 0/128 instead of varying across 215..255).
fn needs_normal_blue_rebuild(width: usize, height: usize, rgba: &[u8]) -> bool {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return false;
    }

    let mut low = 255u8;
    let mut high = 0u8;
    let mut total = 0u64;
    for pixel in rgba.chunks_exact(4) {
        low = low.min(pixel[2]);
        high = high.max(pixel[2]);
        total += u64::from(pixel[2]);
    }
    let count = (width * height).max(1);
    let mean = total as f32 / count as f32;
    !(mean >= 170.0 && u32::from(high.saturating_sub(low)) >= 32)
}

/// A normal map stored as two channels (BC5, or an R8G8 surface) has no blue at
/// all: every texel's B is zero, and a tangent-space normal with Z = -1 points
/// backwards, so the whole part shades as grey blotches over its own relief.
/// Rebuild Z from X and Y, which is how a renderer is meant to read such a map.
///
/// Only a map that really is missing its blue channel is touched: a three-channel
/// map already carries Z and is left alone.
fn rebuild_normal_blue(width: usize, height: usize, rgba: &mut [u8]) -> bool {
    if !needs_normal_blue_rebuild(width, height, rgba) {
        return false;
    }

    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let chunk_bytes = (rgba.len() / 4).div_ceil(cores).max(1) * 4;
    std::thread::scope(|scope| {
        for chunk in rgba.chunks_mut(chunk_bytes) {
            scope.spawn(move || {
                for pixel in chunk.chunks_exact_mut(4) {
                    let x = f32::from(pixel[0]) / 127.5 - 1.0;
                    let y = f32::from(pixel[1]) / 127.5 - 1.0;
                    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
                    pixel[2] = ((z + 1.0) * 127.5).round().clamp(0.0, 255.0) as u8;
                    pixel[3] = 255;
                }
            });
        }
    });

    true
}

/// Decode a tiny probe image (≤ `probe_max_side`, typically 32–256 px, <2 ms)
/// from a compressed DDS surface so we can classify alpha coverage or normal-map
/// blue-channel validity without decompressing a full 4K/8K atlas on the CPU.
fn decode_compressed_probe(
    header: DdsHeader,
    data: &[u8],
    probe_max_side: usize,
) -> Option<DecodedTexture> {
    if !header.format.is_compressed() {
        return None;
    }

    // Prefer an embedded mip in the 32..=probe_max_side range when present.
    if header.mip_count > 1 {
        let mut offset = 0usize;
        let mut w = header.width;
        let mut h = header.height;
        let mut chosen: Option<(usize, usize, &[u8])> = None;
        for _ in 0..header.mip_count {
            let size = mip_byte_size(header.format, w, h);
            let Some(slice) = data.get(offset..offset + size) else {
                break;
            };
            if w.max(h) <= probe_max_side && w >= 4 && h >= 4 {
                chosen = Some((w, h, slice));
                break;
            }
            offset += size;
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        if let Some((pw, ph, slice)) = chosen {
            if let Ok(rgba) = decode_compressed_rgba(header.format, slice, pw, ph) {
                return Some(DecodedTexture {
                    width: pw,
                    height: ph,
                    rgba,
                });
            }
        }
    }

    // Otherwise subsample blocks evenly from mip 0 into a small grid.
    let blocks_x = header.width.div_ceil(4);
    let blocks_y = header.height.div_ceil(4);
    let required = blocks_x * blocks_y * header.format.block_bytes();
    let mip0 = data.get(..required)?;
    let stride = header.width.max(header.height).div_ceil(probe_max_side).max(1);
    let (sample_blocks, kept_x, kept_y) = if stride > 1 {
        subsample(mip0, blocks_x, blocks_y, header.format.block_bytes(), stride)
    } else {
        (mip0.to_vec(), blocks_x, blocks_y)
    };
    let pw = kept_x * 4;
    let ph = kept_y * 4;
    let rgba = decode_compressed_rgba(header.format, &sample_blocks, pw, ph).ok()?;
    Some(DecodedTexture {
        width: pw,
        height: ph,
        rgba,
    })
}

/// Fast (<2 ms) alpha-cutout classification for block-compressed diffuse maps.
/// Returns `true` when the texture has transparent texels that need the CPU
/// alpha-hardening + halo bleed pass.
fn compressed_uses_alpha(header: DdsHeader, data: &[u8]) -> bool {
    let blocks_x = header.width.div_ceil(4);
    let blocks_y = header.height.div_ceil(4);
    let required = blocks_x * blocks_y * header.format.block_bytes();
    let Some(mip0) = data.get(..required) else {
        return true;
    };

    match header.format {
        // BC1 has 1-bit alpha ONLY when color0 <= color1 and at least one
        // 2-bit pixel selector is `0b11` (3). Exact scan across the whole mip 0.
        DdsFormat::Bc1 => mip0.chunks_exact(8).any(|b| {
            let c0 = u16::from_le_bytes([b[0], b[1]]);
            let c1 = u16::from_le_bytes([b[2], b[3]]);
            if c0 > c1 {
                return false;
            }
            let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            (idx & (idx >> 1) & 0x5555_5555) != 0
        }),
        // BC3 stores alpha0/alpha1 in bytes 0..2. When alpha0 > alpha1 and both
        // endpoints are >= 245, every interpolated alpha in the block is >= 245.
        DdsFormat::Bc3 => {
            if mip0
                .chunks_exact(16)
                .all(|b| b[0] > b[1] && b[0] >= 245 && b[1] >= 245)
            {
                return false;
            }
            decode_compressed_probe(header, data, PROBE_MAX_SIDE)
                .map_or(true, |probe| uses_alpha(&probe.rgba))
        }
        // BC7 modes 0..=3 carry no alpha bits (hardware decodes alpha = 255).
        // When any block uses modes 4..=7, inspect a fast ≤256px probe.
        DdsFormat::Bc7 => {
            if mip0.chunks_exact(16).all(|b| b[0].trailing_zeros() <= 3) {
                return false;
            }
            decode_compressed_probe(header, data, PROBE_MAX_SIDE)
                .map_or(true, |probe| uses_alpha(&probe.rgba))
        }
        _ => true,
    }
}

/// Fast (<1 ms) normal-map blue-channel check for block-compressed data maps.
fn compressed_needs_normal_z_rebuild(header: DdsHeader, data: &[u8]) -> bool {
    match header.format {
        // BC5 stores only R and G; WebGL2 RGTC2 always reads B = 0.
        DdsFormat::Bc5 => true,
        DdsFormat::Bc1 | DdsFormat::Bc3 | DdsFormat::Bc7 => {
            decode_compressed_probe(header, data, NORMAL_PROBE_MAX_SIDE)
                .is_some_and(|probe| needs_normal_blue_rebuild(probe.width, probe.height, &probe.rgba))
        }
        _ => false,
    }
}

/// Attempt to prepare a DDS texture directly as a GPU-native compressed mip chain.
///
/// Returns `Ok(None)` whenever the texture should fall back to CPU RGBA decoding
/// (unsupported format, non-4x4 base dimensions, or diffuse alpha cutout needing
/// the border-halo repair pass).
fn try_prepare_compressed(
    key: &str,
    bytes: &[u8],
    srgb: bool,
    gpu: &GpuTextureSupport,
) -> AppResult<Option<PreparedTexture>> {
    let header = dds::parse(bytes).map_err(AppError::Texture)?;
    let Some(encoding) = gpu.supports(header.format, srgb) else {
        return Ok(None);
    };

    let data = bytes
        .get(header.data_offset..)
        .ok_or_else(|| AppError::Texture("DDS file contains no pixel data.".to_string()))?;

    // Validate base mip exists before probing.
    let base_required = mip_byte_size(header.format, header.width, header.height);
    if data.len() < base_required {
        return Err(AppError::Texture(format!(
            "DDS data is truncated ({} of {base_required} bytes).",
            data.len()
        )));
    }

    let has_alpha = srgb && compressed_uses_alpha(header, data);
    let rebuild_normal_z = !srgb && compressed_needs_normal_z_rebuild(header, data);
    let max_gpu = gpu.effective_max_side();

    // Case 1: embedded mip chain (> 1 mip) — pick the first mip within budget
    // and carry all valid remaining mips straight to WebGL2 `texStorage2D`.
    if header.mip_count > 1 {
        let target_max = if srgb {
            PREVIEW_MAX_SIDE.min(max_gpu)
        } else {
            DATA_MAX_SIDE.min(max_gpu)
        };

        let mut offset = 0usize;
        let mut w = header.width;
        let mut h = header.height;
        let mut start_level: Option<(usize, usize, usize)> = None;

        for level in 0..header.mip_count {
            let size = mip_byte_size(header.format, w, h);
            if offset + size > data.len() {
                break;
            }
            if w.max(h) <= target_max {
                start_level = Some((level, offset, w));
                break;
            }
            offset += size;
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }

        if let Some((first_level, mut cur_offset, _)) = start_level {
            if w < 4 || h < 4 || w % 4 != 0 || h % 4 != 0 {
                return Ok(None);
            }
            let base_w = w;
            let base_h = h;
            let pot_chain = base_w.is_power_of_two() && base_h.is_power_of_two();
            let mut mip_levels = Vec::new();
            let mut payload = Vec::new();

            for level in first_level..header.mip_count {
                let size = mip_byte_size(header.format, w, h);
                let Some(slice) = data.get(cur_offset..cur_offset + size) else {
                    break;
                };
                // Non-POT base levels only ship level 0 (intermediate non-POT
                // mips like 750x750 are rejected by D3D11/ANGLE compressed upload).
                if level > first_level && !pot_chain {
                    break;
                }
                payload.extend_from_slice(slice);
                mip_levels.push(TextureMipLevel {
                    width: w as u32,
                    height: h as u32,
                    byte_length: size as u32,
                });
                cur_offset += size;
                if w == 1 && h == 1 {
                    break;
                }
                w = (w / 2).max(1);
                h = (h / 2).max(1);
            }

            if !mip_levels.is_empty() {
                return Ok(Some(PreparedTexture {
                    key: key.to_string(),
                    width: base_w,
                    height: base_h,
                    encoding,
                    bytes: Arc::new(payload),
                    mip_levels,
                    has_alpha,
                    rebuild_normal_z,
                }));
            }
        }
    }

    // Case 2: single-mip DDS (common for 3DMigoto mods — ~75% of real textures).
    let single_mip_cap = if srgb {
        GPU_SINGLE_MIP_MAX_SIDE.min(max_gpu)
    } else {
        PREVIEW_MAX_SIDE.min(max_gpu)
    };

    let (width, height, payload) = if header.width.max(header.height) <= single_mip_cap {
        if header.width < 4 || header.height < 4 || header.width % 4 != 0 || header.height % 4 != 0
        {
            return Ok(None);
        }
        (header.width, header.height, data[..base_required].to_vec())
    } else {
        // Oversized single-mip texture (e.g. 8192x8192 normal map): subsample
        // complete 4x4 blocks cleanly down to budget without CPU decoding.
        let subsample_target = if srgb {
            PREVIEW_MAX_SIDE.min(max_gpu)
        } else {
            DATA_MAX_SIDE.min(max_gpu)
        };
        let stride = header.width.max(header.height).div_ceil(subsample_target).max(1);
        let blocks_x = header.width.div_ceil(4);
        let blocks_y = header.height.div_ceil(4);
        let (blocks, kept_x, kept_y) = subsample(
            &data[..base_required],
            blocks_x,
            blocks_y,
            header.format.block_bytes(),
            stride,
        );
        (kept_x * 4, kept_y * 4, blocks)
    };

    let mip_levels = vec![TextureMipLevel {
        width: width as u32,
        height: height as u32,
        byte_length: payload.len() as u32,
    }];

    Ok(Some(PreparedTexture {
        key: key.to_string(),
        width,
        height,
        encoding,
        bytes: Arc::new(payload),
        mip_levels,
        has_alpha,
        rebuild_normal_z,
    }))
}

/// Decode or prepare a DDS file to a preview texture using CPU RGBA decoding.
#[cfg(test)]
#[allow(dead_code)]
pub fn load_preview_texture(path: &Path, srgb: bool) -> AppResult<Arc<PreparedTexture>> {
    load_preview_texture_with_gpu(path, srgb, None)
}

/// Prepare a DDS file for the 3D preview. When `gpu` advertises support for the
/// file's block-compressed format and the texture does not need CPU alpha-halo
/// repair, the compressed mip chain is returned directly in milliseconds.
pub fn load_preview_texture_with_gpu(
    path: &Path,
    srgb: bool,
    gpu: Option<&GpuTextureSupport>,
) -> AppResult<Arc<PreparedTexture>> {
    let metadata = fs::metadata(path)
        .map_err(|error| AppError::Texture(format!("{}: {error}", path.display())))?;

    if metadata.len() > MAX_TEXTURE_BYTES {
        return Err(AppError::Texture(format!(
            "{} is larger than {} MB.",
            path.display(),
            MAX_TEXTURE_BYTES / (1024 * 1024)
        )));
    }

    let base_key = cache_key(path, &metadata, srgb);
    let active_gpu = gpu.filter(|support| support.has_any_compressed());
    let key = match active_gpu {
        Some(support) => format!("{base_key}::{}", support.cache_tag(srgb)),
        None => base_key.clone(),
    };

    {
        let cache = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = cache.entries.get(&key) {
            return Ok(cached.clone());
        }
    }

    let started = std::time::Instant::now();

    // Fast path: when the client GPU supports compressed DDS formats, inspect
    // the file directly before touching the uncompressed RGBA disk cache.
    let mut prefetched_bytes: Option<Vec<u8>> = None;
    if let Some(support) = active_gpu {
        let bytes = fs::read(path)
            .map_err(|error| AppError::Texture(format!("{}: {error}", path.display())))?;
        let read_done = started.elapsed();
        if !bytes.starts_with(PNG_SIGNATURE) {
            if let Some(compressed) = try_prepare_compressed(&key, &bytes, srgb, support)? {
                let texture = Arc::new(compressed);
                CACHE
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(texture.clone());
                SOURCE_INDEX
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(
                        key,
                        TextureSource {
                            path: path.to_path_buf(),
                            srgb,
                            gpu: Some(support.clone()),
                        },
                    );
                log::info!(
                    "{}: gpu-native {:?} {}x{} ({} mip{}) in {}ms (read {}ms, {:.2} MB, rebuildZ={})",
                    path.display(),
                    texture.encoding,
                    texture.width,
                    texture.height,
                    texture.mip_levels.len(),
                    if texture.mip_levels.len() == 1 { "" } else { "s" },
                    started.elapsed().as_millis(),
                    read_done.as_millis(),
                    (texture.bytes.len() as f64) / (1024.0 * 1024.0),
                    texture.rebuild_normal_z,
                );
                return Ok(texture);
            }
        }
        prefetched_bytes = Some(bytes);
    }

    let disk = disk_path(&base_key, srgb);
    if let Some(cached) = disk.as_deref().and_then(|file| read_disk(file, &key)) {
        log::info!(
            "{}: prepared texture read from the disk cache in {}ms",
            path.display(),
            started.elapsed().as_millis()
        );
        CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(cached.clone());
        SOURCE_INDEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                key,
                TextureSource {
                    path: path.to_path_buf(),
                    srgb,
                    gpu: active_gpu.cloned(),
                },
            );
        return Ok(cached);
    }

    let max_side = if srgb { PREVIEW_MAX_SIDE } else { DATA_MAX_SIDE };
    let bytes = match prefetched_bytes {
        Some(bytes) => bytes,
        None => fs::read(path)
            .map_err(|error| AppError::Texture(format!("{}: {error}", path.display())))?,
    };
    let read_done = started.elapsed();
    let decoded = if bytes.starts_with(PNG_SIGNATURE) {
        DecodedDds {
            texture: decode_png_rgba(&bytes)?,
            stride: 1,
        }
    } else {
        decode_dds_capped(&bytes, max_side)?
    };
    let decode_done = started.elapsed();
    // The file bytes are read only to decode; releasing them before the box
    // filter keeps the peak of a 4K atlas to the decoded pixels alone.
    drop(bytes);
    if decoded.stride > 1 {
        log::info!(
            "{}: decoded every {}th block for the preview ({})",
            path.display(),
            decoded.stride,
            "source above the decode cap"
        );
    }
    let (width, height, mut rgba) = downscale(
        decoded.texture.width,
        decoded.texture.height,
        decoded.texture.rgba,
        max_side,
    );
    let scale_done = started.elapsed();

    // Classify the mask as the file ships, before hardening turns the ramp into
    // coverage: a texture whose alpha is only an anti-aliased border still needs
    // the viewer's cutout test to run. A normal/data map is never alpha-tested.
    let has_alpha = srgb && uses_alpha(&rgba);
    if has_alpha {
        harden_alpha(width, height, &mut rgba, BLEED_TEXELS);
    }

    // A data map (a normal map) can arrive with only two channels; three reads
    // a tangent-space normal out of all three, so the missing one is rebuilt.
    if !srgb && rebuild_normal_blue(width, height, &mut rgba) {
        log::info!("{}: rebuilt the blue channel of a two-channel normal map", path.display());
    }
    let mask_done = started.elapsed();

    let texture = Arc::new(PreparedTexture {
        key: key.clone(),
        width,
        height,
        encoding: TextureEncoding::Rgba,
        bytes: Arc::new(rgba),
        mip_levels: Vec::new(),
        has_alpha,
        rebuild_normal_z: false,
    });

    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(texture.clone());
    SOURCE_INDEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            key,
            TextureSource {
                path: path.to_path_buf(),
                srgb,
                gpu: active_gpu.cloned(),
            },
        );

    // Persist to disk asynchronously so writing a 64 MiB 4K cache entry never
    // blocks returning the decoded preview to the UI.
    if let Some(file) = disk {
        let texture_bg = texture.clone();
        let trim = CACHE_DIR.get().is_some();
        std::thread::spawn(move || {
            write_disk(&file, &texture_bg);
            if trim {
                trim_disk_cache(file.parent().unwrap_or(&file));
            }
        });
    }

    // A texture decode is the single most expensive thing the preview does per
    // file, and it is skipped entirely on a cache hit; one line per miss says
    // which atlas cost what, and which stage to look at.
    log::info!(
        "{}: decoded {}x{} in {}ms (read {}ms, bc {}ms, scale {}ms, mask {}ms, {} MB)",
        path.display(),
        width,
        height,
        started.elapsed().as_millis(),
        read_done.as_millis(),
        decode_done.saturating_sub(read_done).as_millis(),
        scale_done.saturating_sub(decode_done).as_millis(),
        mask_done.saturating_sub(scale_done).as_millis(),
        (texture.bytes.len() as f64) / (1024.0 * 1024.0),
    );

    Ok(texture)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_dds(bytes: &[u8]) -> AppResult<DecodedTexture> {
        decode_dds_capped(bytes, MAX_DECODE_SIDE).map(|decoded| decoded.texture)
    }

    fn bc1_block(color0: u16, color1: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&color0.to_le_bytes());
        bytes.extend_from_slice(&color1.to_le_bytes());
        // All 16 pixels use color0.
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes
    }

    fn dds_with(format_bytes: [u8; 4], width: usize, height: usize, body: Vec<u8>) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&(height as u32).to_le_bytes());
        bytes[16..20].copy_from_slice(&(width as u32).to_le_bytes());
        bytes[84..88].copy_from_slice(&format_bytes);
        bytes.extend(body);
        bytes
    }

    #[test]
    fn subsamples_sources_above_the_decode_cap() {
        // A 32x32 DXT1 is 8x8 blocks; each block gets a colour that names its
        // own position, so the kept blocks are identifiable in the output.
        let mut body = Vec::new();
        for by in 0..8u16 {
            for bx in 0..8u16 {
                let colour = (bx << 11) | (by << 5);
                body.extend(bc1_block(colour, colour));
            }
        }
        let dds = dds_with(*b"DXT1", 32, 32, body);

        let full = decode_dds_capped(&dds, 64).expect("decode");
        assert_eq!(full.stride, 1);
        assert_eq!((full.texture.width, full.texture.height), (32, 32));

        // Cap of 8: every fourth block survives, so a 2x2 block grid.
        let sampled = decode_dds_capped(&dds, 8).expect("decode");
        assert_eq!(sampled.stride, 4);
        assert_eq!((sampled.texture.width, sampled.texture.height), (8, 8));

        let channel = |decoded: &DecodedTexture, x: usize, y: usize| {
            let offset = (y * decoded.width + x) * 4;
            [decoded.rgba[offset], decoded.rgba[offset + 1]]
        };
        // Kept block (0,0) is source block (0,0); kept block (1,0) is source
        // block (4,0), which starts at source x = 16.
        assert_eq!(
            channel(&sampled.texture, 0, 0),
            channel(&full.texture, 0, 0)
        );
        assert_eq!(
            channel(&sampled.texture, 4, 0),
            channel(&full.texture, 16, 0)
        );
        assert_eq!(
            channel(&sampled.texture, 0, 4),
            channel(&full.texture, 0, 16)
        );
        // Not a nearest-pixel grab: the sampled block still decodes as a block.
        assert_ne!(
            channel(&sampled.texture, 0, 0),
            channel(&sampled.texture, 4, 0)
        );
    }

    #[test]
    fn keeps_bgra_alpha_and_x8_opaque() {
        let masks = |alpha: u32| {
            let mut bytes = dds_with([0, 0, 0, 0], 1, 1, Vec::new());
            bytes[88..92].copy_from_slice(&32u32.to_le_bytes());
            bytes[92..96].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
            bytes[96..100].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
            bytes[100..104].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
            bytes[104..108].copy_from_slice(&alpha.to_le_bytes());
            bytes
        };

        // B8G8R8A8: byte order B,G,R,A — the alpha byte is the cutout mask that
        // keeps hair and lace from rendering as solid cards.
        let mut bgra = masks(0xFF00_0000);
        bgra.extend_from_slice(&[0, 0, 255, 64]);
        assert_eq!(
            decode_dds(&bgra).expect("decode").rgba,
            vec![255, 0, 0, 64]
        );

        // B8G8R8X8: no alpha mask, so the fourth byte is padding. A zero there
        // must not punch a hole through the part.
        let mut x8 = masks(0);
        x8.extend_from_slice(&[0, 0, 255, 0]);
        assert_eq!(decode_dds(&x8).expect("decode").rgba, vec![255, 0, 0, 255]);
    }

    #[test]
    fn decodes_every_b8g8r8a8_and_b8g8r8x8_dxgi_layout() {
        let dx10 = |dxgi: u32| {
            let mut bytes = dds_with(*b"DX10", 1, 1, Vec::new());
            bytes.extend(dxgi.to_le_bytes());
            bytes.extend(vec![0u8; 16]); // DX10 header tail
            bytes
        };

        // One pixel, byte order B,G,R,A: a cutout texel (red with alpha 64).
        let cutout = [0u8, 0, 255, 64];
        // B8G8R8A8_UNORM (87), _TYPELESS (90) and _UNORM_SRGB (91) all keep
        // alpha. 90 is the code the old table forced opaque, dropping cutout
        // hair and lace to solid cards.
        for code in [87u32, 90, 91] {
            let mut dds = dx10(code);
            dds.extend_from_slice(&cutout);
            assert_eq!(
                decode_dds(&dds).expect("decode").rgba,
                vec![255, 0, 0, 64],
                "DXGI {code} must keep colour and alpha"
            );
        }

        // B8G8R8X8_UNORM (88), _TYPELESS (92) and _UNORM_SRGB (93) pad the
        // fourth byte, so a zero there must not punch a hole through the part.
        for code in [88u32, 92, 93] {
            let mut dds = dx10(code);
            dds.extend_from_slice(&[0, 0, 255, 0]);
            assert_eq!(
                decode_dds(&dds).expect("decode").rgba,
                vec![255, 0, 0, 255],
                "DXGI {code} must stay opaque"
            );
        }

        // R10G10B10_XR_BIAS_A2_UNORM (89) is a 10:10:10:2 layout: decoding it as
        // 8-bit BGRA shifts the channels and invents a 2-bit alpha, so it is
        // refused instead of silently mis-coloured.
        let biased = dx10(89);
        let error = decode_dds(&biased).expect_err("XR bias must be refused");
        assert!(error.to_string().contains("Unsupported DXGI format 89"), "{error}");
    }

    #[test]
    fn decodes_bc1_blocks_to_rgba() {
        // 0xF800 is pure red in RGB565, 0x001F pure blue.
        let dds = dds_with(*b"DXT1", 4, 4, bc1_block(0xF800, 0x001F));
        let decoded = decode_dds(&dds).expect("decode");

        assert_eq!((decoded.width, decoded.height), (4, 4));
        assert_eq!(&decoded.rgba[0..4], &[255, 0, 0, 255]);
    }

    fn bc6_dds(width: usize, height: usize, body: Vec<u8>) -> Vec<u8> {
        let mut bytes = dds_with(*b"DX10", width, height, Vec::new());
        bytes.extend(95u32.to_le_bytes()); // DXGI_FORMAT_BC6H_UF16
        bytes.extend(vec![0u8; 16]);
        bytes.extend(body);
        bytes
    }

    #[test]
    fn rejects_bc6_blocks_with_sixteen_bit_endpoints() {
        // Mode 15 lives in the low five bits of a block. `texture2ddecoder`
        // 0.1.2 overflows its 16-bit endpoint mask on it - a debug panic, and a
        // wrapped mask in release that would paint the block with endpoint 0's
        // colour. The loader must refuse the texture, never guess.
        let mut block = [0u8; 16];
        block[0] = 0b0000_1111;
        let dds = bc6_dds(4, 4, block.to_vec());

        let error = decode_dds(&dds).expect_err("mode 15 must be rejected");
        assert!(error.to_string().contains("16-bit endpoints"), "{error}");
    }

    #[test]
    fn rejects_a_truncated_bc6_payload() {
        let dds = bc6_dds(4, 4, vec![0u8; 8]);
        let error = decode_dds(&dds).expect_err("truncated payload must be rejected");
        assert!(error.to_string().contains("truncated"), "{error}");
    }

    #[test]
    fn rejects_truncated_textures() {
        let dds = dds_with(*b"DXT1", 64, 64, vec![0u8; 8]);
        assert!(decode_dds(&dds).is_err());
    }

    #[test]
    fn downscales_by_averaging() {
        // 2x2: one white pixel, one transparent black, then two more black.
        let rgba = vec![255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
        let (width, height, scaled) = downscale(2, 2, rgba, 1);

        assert_eq!((width, height), (1, 1));
        // 255 / 4 samples, truncated.
        assert_eq!(scaled, vec![63, 63, 63, 255]);
    }

    #[test]
    fn does_not_darken_colour_with_transparent_texels() {
        // One opaque red texel, three transparent black ones — the layout of a
        // cutout island edge. The colour must stay red instead of being dragged
        // to a dark fringe by the invisible texels.
        let rgba = vec![255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let (width, height, scaled) = downscale(2, 2, rgba, 1);

        assert_eq!((width, height), (1, 1));
        // Coverage is a quarter, so alpha is 63, but the colour is unweighted.
        assert_eq!(scaled, vec![255, 0, 0, 63]);
    }

    #[test]
    fn a_fully_transparent_block_stays_black() {
        let rgba = vec![255, 255, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0];
        let (_, _, scaled) = downscale(2, 2, rgba, 1);

        // No division by zero, and no colour invented where nothing covers.
        assert_eq!(scaled, vec![0, 0, 0, 0]);
    }

    #[test]
    fn preview_cap_keeps_4k_sources_at_native_resolution() {
        // The common mod atlases are 4096 wide; halving them to 2048 made the
        // expanded viewer magnify visible texel blocks. Sources above the cap
        // still come down to it.
        let rgba = vec![7u8; 4096 * 2048 * 4];
        let (width, height, scaled) = downscale(4096, 2048, rgba, PREVIEW_MAX_SIDE);
        assert_eq!((width, height), (4096, 2048));
        assert_eq!(scaled.len(), 4096 * 2048 * 4);

        let rgba = vec![7u8; 8192 * 4096 * 4];
        let (width, height, _) = downscale(8192, 4096, rgba, PREVIEW_MAX_SIDE);
        assert_eq!((width, height), (4096, 2048));
    }

    #[test]
    fn extracts_masked_channels() {
        assert_eq!(extract_channel(0x00FF_0000, 0x00FF_0000), 255);
        assert_eq!(extract_channel(0x0000_FF00, 0x0000_FF00), 255);
        assert_eq!(extract_channel(0, 0x00FF_0000), 0);
        // 5-bit channel scales up to 255.
        assert_eq!(extract_channel(0b1_1111, 0b1_1111), 255);
    }

    #[test]
    fn detects_cutout_alpha_channels() {
        // A single transparent pixel marks the texture as alpha-cutout.
        let cutout = vec![255, 0, 0, 255, 0, 255, 0, 0];
        assert!(uses_alpha(&cutout));

        // Fully opaque textures stay in the opaque pass.
        let opaque = vec![255, 0, 0, 255, 0, 255, 0, 255];
        assert!(!uses_alpha(&opaque));
    }

    #[test]
    fn the_halo_gives_the_filter_something_to_sample() {
        use super::harden_alpha;

        // One opaque texel in the middle of a 5x5 empty atlas.
        let mut rgba = vec![0u8; 5 * 5 * 4];
        let centre = (2 * 5 + 2) * 4;
        rgba[centre..centre + 4].copy_from_slice(&[10, 20, 30, 255]);

        harden_alpha(5, 5, &mut rgba, 1);
        for (x, y) in [(1usize, 2usize), (3, 2), (2, 1), (2, 3)] {
            let at = (y * 5 + x) * 4;
            assert_eq!(rgba[at + 3], 255, "the halo carries the island's coverage");
            assert_eq!(&rgba[at..at + 3], &[10, 20, 30], "and its colour");
        }
        assert_eq!(rgba[0], 0, "distant empty space stays empty");

        // A second pass grows the halo one more texel orthogonally.
        harden_alpha(5, 5, &mut rgba, 1);
        assert_eq!(rgba[(2 * 5) * 4 + 3], 255, "two texels to the left");
    }

    #[test]
    fn decodes_every_band_of_a_compressed_image() {
        use super::decode_compressed_rgba;

        // A BC1 block for one flat colour: two equal RGB565 endpoints, then an
        // index bitmap of zeros, so all sixteen pixels take the first endpoint.
        let colour = |r: u32, g: u32, b: u32| ((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3);
        let block = |value: u32| {
            let mut bytes = Vec::with_capacity(8);
            bytes.extend_from_slice(&(value as u16).to_le_bytes());
            bytes.extend_from_slice(&(value as u16).to_le_bytes());
            bytes.extend_from_slice(&[0, 0, 0, 0]);
            bytes
        };

        // 8x8 = two block rows, which the band split hands to a thread each.
        let mut data = Vec::new();
        data.extend(block(colour(255, 0, 0)));
        data.extend(block(colour(0, 255, 0)));
        data.extend(block(colour(0, 0, 255)));
        data.extend(block(colour(255, 255, 255)));

        let rgba = decode_compressed_rgba(DdsFormat::Bc1, &data, 8, 8).expect("decodes");
        assert_eq!(rgba.len(), 64 * 4);

        let at = |x: usize, y: usize| {
            let o = (y * 8 + x) * 4;
            [rgba[o], rgba[o + 1], rgba[o + 2]]
        };
        assert_eq!(at(0, 0), [255, 0, 0], "top-left block");
        assert_eq!(at(7, 0), [0, 255, 0], "top-right block");
        assert_eq!(at(0, 7), [0, 0, 255], "bottom-left block");
        assert_eq!(at(7, 7), [255, 255, 255], "bottom-right block");
    }


    #[test]
    fn rebuilds_the_blue_of_a_two_channel_normal_map() {
        use super::rebuild_normal_blue;

        // Two texels of an R8G8 map: a flat normal and one leaning on +X.
        let mut rgba = vec![128, 128, 0, 255, 255, 128, 0, 255];
        assert!(rebuild_normal_blue(2, 1, &mut rgba));

        assert_eq!(rgba[2], 255, "a flat normal points straight out");
        assert!(rgba[6] > 120 && rgba[6] < 140, "a leaning normal keeps a real Z");
        assert_eq!(rgba[3], 255, "and the map stays opaque");
    }

    #[test]
    fn leaves_a_three_channel_normal_map_alone() {
        use super::rebuild_normal_blue;

        // A real map stores Z high and varying: 215..250 across the surface.
        let mut rgba = vec![128, 128, 215, 255, 130, 126, 250, 255];
        assert!(!rebuild_normal_blue(2, 1, &mut rgba));
        assert_eq!(rgba[2], 215, "a map that already carries Z is untouched");
        assert_eq!(rgba[6], 250);
    }

    #[test]
    fn rebuilds_a_flat_blue_normal_map() {
        use super::rebuild_normal_blue;

        // Belle's body map: X and Y carry the detail, blue sits near the halfway
        // mark, which unpacks to Z = 0 and shades the whole part inside out.
        let mut rgba = vec![128, 128, 128, 255, 200, 90, 110, 255];
        assert!(rebuild_normal_blue(2, 1, &mut rgba));
        assert!(rgba[2] > 200, "a flat texel points straight out");
        assert!(rgba[6] > 90, "a leaning texel keeps a real Z");
    }

    #[test]
    fn snaps_a_soft_mask_to_coverage() {
        use super::harden_alpha;

        let mut rgba = vec![
            255, 0, 0, 100, // below the cutout threshold: empty space
            0, 255, 0, 200, // above it: inside the island
        ];
        harden_alpha(2, 1, &mut rgba, 0);

        assert_eq!(rgba[3], 0);
        assert_eq!(rgba[7], 255);
    }

    #[test]
    fn an_anti_aliased_border_texel_ends_up_the_island_colour() {
        use super::harden_alpha;

        // Row: solid skin, then the white-ish anti-aliased border texel the
        // exporter left, then two empty texels.
        let mut rgba = vec![
            200, 170, 160, 255, //
            250, 250, 250, 120, // the ramp texel: light and half covered
            0, 0, 0, 0, //
            0, 0, 0, 0, //
        ];
        harden_alpha(4, 1, &mut rgba, 2);

        // The ramp is neither kept as a faint island nor left as its own colour:
        // it is empty space that the halo then covers with the island's colour,
        // which is what stops the light rim and the dotted border.
        assert_eq!(rgba[7], 255, "the ramp texel is covered by the halo");
        assert_eq!(&rgba[4..7], &[200, 170, 160], "with the island's colour, not its own");
        assert_eq!(rgba[11], 255, "and the halo grows outward");
        assert_eq!(rgba[15], 0, "but not without bound");
    }

    fn all_gpu_support() -> GpuTextureSupport {
        GpuTextureSupport {
            bc1: true,
            bc1_srgb: true,
            bc3: true,
            bc3_srgb: true,
            bc5: true,
            bc7: true,
            bc7_srgb: true,
            max_texture_size: 8192,
        }
    }

    #[test]
    fn gpu_native_passes_opaque_bc1_straight_through() {
        // color0 > color1 => 4-colour opaque BC1 block.
        let dds = dds_with(*b"DXT1", 4, 4, bc1_block(0xF800, 0x001F));
        let prepared = try_prepare_compressed("k", &dds, true, &all_gpu_support())
            .expect("ok")
            .expect("gpu compressed");
        assert_eq!(prepared.encoding, TextureEncoding::Bc1);
        assert_eq!((prepared.width, prepared.height), (4, 4));
        assert_eq!(prepared.bytes.len(), 8);
        assert_eq!(prepared.mip_levels.len(), 1);
        assert!(!prepared.has_alpha);
        assert!(!prepared.rebuild_normal_z);
    }

    #[test]
    fn gpu_native_flags_cutout_bc1_diffuse_for_shader_alpha_hardening() {
        // color0 <= color1 with index 3 (0b11) => 1-bit transparent texel.
        let mut block = Vec::new();
        block.extend_from_slice(&0x001Fu16.to_le_bytes());
        block.extend_from_slice(&0xF800u16.to_le_bytes());
        block.extend_from_slice(&0x0000_0003u32.to_le_bytes()); // pixel 0 is transparent
        let dds = dds_with(*b"DXT1", 4, 4, block);

        let prepared = try_prepare_compressed("k", &dds, true, &all_gpu_support())
            .expect("ok")
            .expect("gpu compressed cutout");
        assert_eq!(prepared.encoding, TextureEncoding::Bc1);
        assert!(
            prepared.has_alpha,
            "cutout diffuse must set has_alpha so the GPU shader runs border-halo hardening"
        );
    }

    #[test]
    fn gpu_native_passes_bc5_normal_with_shader_z_rebuild() {
        let dds = dds_with(*b"ATI2", 4, 4, vec![128u8; 16]);
        let prepared = try_prepare_compressed("k", &dds, false, &all_gpu_support())
            .expect("ok")
            .expect("bc5 gpu normal");
        assert_eq!(prepared.encoding, TextureEncoding::Bc5);
        assert_eq!(prepared.bytes.len(), 16);
        assert!(prepared.rebuild_normal_z, "BC5 must request GPU Z reconstruction");
    }

    #[test]
    fn gpu_native_preserves_embedded_mip_chain_for_pot_bc7() {
        // 8x8 -> 4x4 -> 2x2 -> 1x1 (4 mips): 4 blocks + 1 + 1 + 1 = 7 * 16 = 112 bytes.
        // Mode 0 BC7 block (low bit = 1 => trailing_zeros = 0 <= 3 => guaranteed opaque).
        let mut block = [0u8; 16];
        block[0] = 0b0000_0001;
        let mut body = Vec::new();
        for _ in 0..7 {
            body.extend_from_slice(&block);
        }
        let mut dds = dds_with(*b"DX10", 8, 8, Vec::new());
        dds[28..32].copy_from_slice(&4u32.to_le_bytes()); // mip_count = 4
        dds.extend(99u32.to_le_bytes()); // DXGI_FORMAT_BC7_UNORM_SRGB
        dds.extend(vec![0u8; 16]);
        dds.extend(body);

        let prepared = try_prepare_compressed("k", &dds, true, &all_gpu_support())
            .expect("ok")
            .expect("bc7 mip chain");
        assert_eq!(prepared.encoding, TextureEncoding::Bc7);
        assert_eq!(prepared.mip_levels.len(), 4);
        assert_eq!(prepared.mip_levels[0], TextureMipLevel { width: 8, height: 8, byte_length: 64 });
        assert_eq!(prepared.mip_levels[3], TextureMipLevel { width: 1, height: 1, byte_length: 16 });
        assert_eq!(prepared.bytes.len(), 112);
    }

    #[test]
    fn gpu_native_falls_back_on_non_block_aligned_dimensions() {
        let dds = dds_with(*b"DXT1", 6, 6, vec![0u8; 4 * 8]);
        let prepared = try_prepare_compressed("k", &dds, true, &all_gpu_support()).expect("ok");
        assert!(prepared.is_none());
    }
}
