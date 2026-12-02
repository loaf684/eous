# Preview: colour-accurate Diffuse, texture under Wire, and dead code removed

Round for the 2.0.0 release. Three things: the preview must show the mod's real
colours in an accurate view, Wire must keep the texture visible under its lines,
and the renderer's dead weight is removed. The shipping In-Game look is
byte-identical before and after, which is the regression test for the removals.

## 1. The colour path, end to end

| stage | what it does to colour |
| --- | --- |
| Rust `texture::decode_dds_capped` (`src-tauri/src/texture/mod.rs`) | Decodes BCn (or unpacked RGBA/BGRA/masked) to RGBA8. No transfer function is applied: bytes are the authored ones. Oversized atlases are box-downscaled, alpha-weighted so cutout edges do not pull transparent black in. `png` writes no colour chunk, so the data URL carries the mod's sRGB bytes. |
| `textureFromDataUrl(url, aniso, true)` | Diffuse gets `colorSpace = SRGBColorSpace`; three uploads it as `SRGB8_ALPHA8`, so the GPU decodes sRGB to linear on sample. `lightMap` and `materialMap` get `NoColorSpace`: they are linear masks, read through `.g` only. `flipY = false` matches D3D/3DMigoto. |
| `diffuse` / `outline` material | `MeshBasicMaterial` with the map, `color = #ffffff` (multiply by exactly 1), `toneMapped: false`, `alphaTest` for cutouts. No light, ramp, rim or shadow lift touches the albedo. |
| renderer | `outputColorSpace = SRGB`. No renderer tone curve: every material turns tone mapping off, and the shaded shaders call `NeutralToneMapping()` from their own include. `toneMappingExposure = 0.85` is still the renderer's; three hands that uniform to those shaders. |
| direct path (docked) | The shader writes linear, `colorspace_fragment` encodes sRGB once. |
| 8-bit sRGB target (expanded) | three forces a render target's shader output transfer to linear, so the shader writes linear and the `SRGB8_ALPHA8` hardware encodes once on the write; the resolve samples it (hardware decodes) and re-encodes once for the canvas. |

Net: decode (hardware) → work in linear → encode (once) is an identity round trip
for the unlit pass, so a texel in must be the same byte out.

## 2. Measured, not asserted

The harness rendered the real `ModelViewer` with a synthetic fixture: a UV-mapped
ellipsoid carrying a 256 px atlas of eight flat 32 px cells. Each sample is the
mean of a 5x5 window at the projection of the cell's UV centre, so the source
byte and the rendered byte are the same texel. Stage 650x405, dpr 1, docked
(direct) path. "Decoded source" is the authored sRGB byte: decode→linear→encode
is exactly that byte, so the expected rendered value is the source.

| texel | source sRGB | rendered | ΔR, ΔG, ΔB |
| --- | --- | --- | --- |
| skin | 230, 181, 150 | 229.52, 180.92, 150.00 | −0.48, −0.08, 0.00 |
| skin shade | 181, 122, 94 | 180.92, 121.88, 93.44 | −0.08, −0.12, −0.56 |
| cloth red | 181, 50, 47 | 180.92, 49.88, 46.48 | −0.08, −0.12, −0.52 |
| cloth pink | 217, 115, 155 | 216.44, 115.00, 155.04 | −0.56, 0.00, +0.04 |
| bright | 244, 244, 244 | 243.96, 243.76, 243.96 | −0.04, −0.24, −0.04 |
| pure white | 255, 255, 255 | 254.96, 254.96, 254.68 | −0.04, −0.04, −0.32 |
| dark | 20, 22, 26 | 19.92, 21.72, 26.00 | −0.08, −0.28, 0.00 |
| slate | 85, 96, 107 | 84.96, 95.72, 106.96 | −0.04, −0.28, −0.04 |

**Mean |Δ| 0.17/255, max |Δ| 0.56/255**, all 25/25 windows fully opaque, and the
nearest patch colour is always the sample's own. The same protocol through the
expanded 2x target path gives mean |Δ| 0.15/255 and max 0.72/255: the resolve is
as exact as the direct draw.

The residual is bilinear sampling plus the sRGB encode round-off (sub-LSB), not a
tint, ramp or lift term: **no ambient term applies to this pass, because it is
unlit**. The ambient/ramp/lift terms live only in In-Game, and the same texels
measure this far off there (2x target, same stage) — that is the stylised
distortion the accurate view exists to avoid:

| texel | source | In-Game | Δ |
| --- | --- | --- | --- |
| skin | 230, 181, 150 | 158.56, 119.44, 93.04 | −71.4, −61.6, −57.0 |
| cloth red | 181, 50, 47 | 134.04, 12.96, 6.00 | −47.0, −37.0, −41.0 |
| bright | 244, 244, 244 | 180.52, 180.60, 181.96 | −63.5, −63.4, −62.0 |
| dark | 20, 22, 26 | 0.84, 4.84, 13.00 | −19.2, −17.2, −13.0 |

The accurate pass was already exact in the shipped renderer; this round proves it
and keeps it so (0 differing subpixels before/after, see below). The work in
`diffuse`/`outline` was documentation and making the wire overlay stop replacing
it.

## 3. Wire over the texture

Wire now draws the shaded surface (the In-Game material) and, on top of it, the
same light wire overlay as before: `#c8d2dc` at 0.85 opacity, no depth write, far
side hidden by the surface, no ink shell. It is the only mode that allocates the
extra material, and only while Wire is on.

Peak measurement is the composited frame (the page screenshot of the stage, i.e.
what the panel shows), not the unpremultiplied canvas readback:

| mode | stage | drawing buffer | display peak | ≥ 245 | ≥ 250 |
| --- | --- | --- | --- | --- | --- |
| In-Game | docked 650x405 | 649x404 | 200 | 0 | 0 |
| In-Game | expanded 1080x900 | 1079x899 | 201 | 0 | 0 |
| Wire | docked 650x405 | 649x404 | 222 | 0 | 0 |
| Wire | expanded 1080x900 | 1079x899 | 216 | 0 | 0 |
| Diffuse (unlit) | docked | 649x404 | 255 | 4756 | 4401 |
| Diffuse (unlit) | expanded | 1079x899 | 255 | 23851 | 22019 |
| Outline (unlit) | docked | 649x404 | 255 | 1123 | 848 |

The unlit modes pass authored values through, as expected; the shaded modes stay
at or below 222.

Note the target-vs-direct blend-space difference the shipped wire material was
exposed to: with the wire the only transparent material, the expanded path's
*raw* target readback bloomed to 255 (35922 subpixels) while the displayed frame
was 222, because the blend runs on encoded bytes on the canvas and on linear
values in the sRGB target. With the wire over an opaque surface the lines no
longer create transparent pixels over the model (alpha 1), so the displayed and
raw values agree; the 228 raw-readback 255s left in expanded Wire are the model's
antialiased silhouette (alpha < 1), and the displayed frame is 0 ≥ 245.

## 4. Removed

| removed | why |
| --- | --- |
| `gl.toneMapping = THREE.NeutralToneMapping` | Inert since the 8-bit target round. three reads `renderer.toneMapping` only for `toneMapped: true` materials, and every material here is `toneMapped: false` (the shaded shaders call `NeutralToneMapping()` from their own include). The line implied the renderer applied the curve; it did nothing. `toneMappingExposure` is kept - it is the uniform those shaders read. |
| Wire's own surface material (`MeshBasicMaterial` wireframe instead of the albedo) | It replaced the textured surface with lines, which is the bug; Wire now overlays the shaded surface. |
| the duplicated `useMaterialMap` guard and the `metal` local in the fragment shader | `metal` was only read inside a second guard testing the same uniform; one ternary now samples the mask and applies it. |
| the literal cutout threshold `0.5` on the surface | the surface and the ink shell share the mask, so both read `OUTLINE_ALPHA_TEST`. |

Considered and kept (with evidence, not by habit): the four modes; the soft wide
ramp, ambient floor, ramp floor and shadow lift (dark leather keeps its form);
the LightMap `G` occlusion and MaterialMap `G` specular mask; the camera-relative
rig; the ink outline and its alpha test; the zoom clamp (untouched, see below);
the 9.5 Mpx supersample budget and its steps; the legacy `wireframe`/`outline`
props (the current panel still passes them; the in-flight view-mode picker
supersedes them, so removing them here would break the build - reported, not
removed); `toneMappingExposure`; the clay fallback for parts with no diffuse.

## 5. No regression

**Pixel equality before/after** (same stage, same dpr, same fixture, page
screenshots diffed channel by channel):

| frame | differing subpixels | max | mean abs |
| --- | --- | --- | --- |
| In-Game docked 650x405 | 0 / 789,750 | 0 | 0 |
| In-Game expanded 1080x900 | 0 / 2,916,000 | 0 | 0 |
| Diffuse docked | 0 / 789,750 | 0 | 0 |
| Diffuse expanded | 0 / 2,916,000 | 0 | 0 |
| Outline docked | 0 / 789,750 | 0 | 0 |
| Wire docked | 133,624 (16.9%) | 219 | 10.95 |
| Wire expanded | 654,451 (22.4%) | 212 | 14.20 |

Wire is the feature change. Everything else is byte-identical, so the removals
changed no pixel of the shipping look.

**Supersample factor and memory** (dpr 1; target size is what the renderer's
`setSize` was called with, not the arithmetic prediction):

| configuration | drawing buffer | factor | target | notes convention (16 B/px) | exact (20 B/px) |
| --- | --- | --- | --- | --- | --- |
| docked 650x405 | 649x404 = 0.26 Mpx | **1x direct** | none | **0 MB** | **0 MB** |
| expanded 1080x900 | 1079x899 = 0.97 Mpx | **2x** | 2158x1798 = 3.88 Mpx | 62.1 MB | 77.6 MB |
| expanded 2234x1161 | 2559x1330 = 3.40 Mpx | **1.5x** | 3839x1995 = 7.66 Mpx | 122.5 MB | 153.2 MB |
| expanded 3000x1700 | 2999x1699 = 5.10 Mpx | **1x direct** | none | 0 MB | 0 MB |

2x is refused where 2x would exceed 9.5 Mpx (3.40 × 4 = 13.6) and 1.5x fits
(3.40 × 2.25 = 7.66); a 5.10 Mpx buffer fits neither and draws direct. Docked is
still direct and allocates nothing.

**Clamp** unchanged: driving the wheel out to the stop gives
`10.164737898760917` model units at both the 405 px and the 900 px stage (14
wheel steps), identical before and after. (The fixture's rounded model gives the
same share-based limit at both stages by construction; the point is pre == post,
and the clamp code is not in the diff.)

**Frame interval**: rAF median 8.3 ms (p90 8.4-8.6, p99 8.7-10.8) at 1080x900
and 2234x1161 in both In-Game and Wire — the harness browser's 120 Hz cadence,
not the owner's display. The In-Game frame is byte-identical, so the change
cannot move it; Wire adds one wireframe draw per part (draw calls 958 → 1912 over
299 frames, ~3.2 → ~6.4 per frame), and draw-call CPU time stays 0.002-0.005 ms
per call.

## Checks

`pnpm typecheck`, `pnpm build` and `cargo test --lib` are clean (results in the
PR). The diff is `src/features/preview/ModelViewer.tsx` plus this folder.

## Crops

`wire-before-docked.png` / `wire-after-docked.png` and
`wire-before-expanded.png` / `wire-after-expanded.png` are the full docked and
expanded frames; `wire-after-docked-close.png`, `wire-after-docked-mid.png`,
`wire-after-expanded-close.png`, `wire-after-expanded-mid.png` are the close and
mid crops with the texture visible under the lines;
`wire-before-docked-close.png` / `wire-before-docked-mid.png` are the same view
before. `mode-ingame-docked.png`, `mode-diffuse-docked.png`,
`mode-outline-docked.png`, `mode-ingame-expanded.png` and
`mode-diffuse-expanded.png` are the other modes after the change.