# Preview: colour-accurate Diffuse, coloured Wire, and dead fields removed

Round for the 2.0.0 release, on top of #73 (per-mod toggle persistence). Three
things: the preview must show the mod's real colours in an accurate view, Wire
must keep its see-through topology while taking its colour from the texture, and
the preview DTO must stop carrying what nothing reads. The shipping In-Game look
is byte-identical before and after on both the synthetic fixture and real mods.

## 1. The colour path, end to end

| stage | what it does to colour |
| --- | --- |
| Rust `texture::decode_dds_capped` (`src-tauri/src/texture/mod.rs`) | Decodes BCn (or unpacked RGBA/BGRA/masked) to RGBA8. No transfer function is applied: bytes are the authored ones. Oversized atlases are box-downscaled, alpha-weighted so cutout edges do not pull transparent black in. `png` writes no colour chunk, so the data URL carries the mod's sRGB bytes. |
| `textureFromDataUrl(url, aniso, true)` | Diffuse gets `colorSpace = SRGBColorSpace`; three uploads it as `SRGB8_ALPHA8`, so the GPU decodes sRGB to linear on sample. `lightMap` and `materialMap` get `NoColorSpace`: they are linear masks, read through `.g` only. `flipY = false` matches D3D/3DMigoto. |
| `diffuse` / `outline` / `wire` materials | `MeshBasicMaterial` with the map, `color = #ffffff` (multiply by exactly 1), `toneMapped: false`; `alphaTest` for cutouts in Diffuse/Outline. No light, ramp, rim or shadow lift touches the albedo. Wire is the same unlit read, rasterised as edges only. |
| renderer | `outputColorSpace = SRGB`. No renderer tone curve: every material turns tone mapping off, and the shaded shaders call `NeutralToneMapping()` from their own include. `toneMappingExposure = 0.85` is still supplied by the renderer to those shaders. |
| direct path (docked) | The shader writes linear, `colorspace_fragment` encodes sRGB once. |
| 8-bit sRGB target (expanded) | three forces a render target's shader output transfer to linear, so the shader writes linear and the `SRGB8_ALPHA8` hardware encodes once on the write; the resolve samples it (hardware decodes) and re-encodes once for the canvas. |

Net: decode (hardware) → work in linear → encode (once) is an identity round trip
for the unlit passes, so a texel in must be the same byte out.

## 2. Measured on the synthetic fixture

The fixture is a UV-mapped ellipsoid carrying a 256 px atlas of eight flat 32 px
cells. Each sample is the mean of a 5x5 window at the projection of the cell's UV
centre. Stage 650x405, dpr 1, docked (direct) path.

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

Mean |Δ| **0.17/255**, max **0.56/255** (expanded 2x target: mean 0.15, max
0.72). Every window is fully opaque and the nearest patch is always the sample's
own. The residual is sub-LSB bilinear sampling and sRGB encode round-off: this
pass is unlit, so **no ambient term applies**. The ambient/ramp/lift terms live
only in In-Game, where the same texels move by −19…−73.

## 3. Measured on real mods

The harness also renders real installed mods, loaded by the real Rust
`build_preview` and fed to the real component: `EllenMod_merge` (2 parts, 1
toggle), `Roxymod` (1 part, 6 toggles), `Qingyimod` (3 parts, 0 toggles) and
`AstraYaoMod` (4 parts, 1 toggle; two of its hair parts ship no texture and render
in the neutral clay). The comparison uses a UV pass rendered through the same
camera and geometry, so the reference is the rasterizer's own UV, not a raycast:
four UV-pass samples per rendered pixel must agree (edges and UV seams excluded),
and only magnification pixels are compared (minified pixels average the mip
chain, so one texel is not the right reference). The source reference is the
texture the loader produced, sampled at that UV.

3D Diffuse, 650x405, dpr 1, direct; per-channel |Δ| over all sampled texels:

| mod | part | samples | mean |Δ| | median | p99 | max | ≤2 LSB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Ellen | EllenBody | 25 | 0.37 | 0 | 4 | 4 | 98.7% |
| Ellen | EllenHair | 98 | 0.54 | 0 | 3 | 3 | 98.3% |
| Roxy | RoxyBody | 70 | 1.35 | 0 | 50 | 52 | 95.7% |
| Qingyi | QingyiHairA | 96 | 0.54 | 0 | 3 | 5 | 97.2% |
| Qingyi | QingyiHairB | 6 | 0.94 | 1 | 4 | 4 | 94.4% |
| Qingyi | QingyiBody | 112 | 0.37 | 0 | 2 | 3 | 99.7% |
| Astra | Body1 | 6 | 0.44 | 0 | 1 | 1 | 100% |
| Astra | Body2 | 266 | 0.50 | 0 | 2 | 75 | 99.1% |

679 samples across 8 textured parts; median 0–1 LSB. Two outliers (about 0.7% of
samples, on Roxy and Astra) render a *different texel of the same part* than the
UV pass names - the value is a valid texel of that atlas, which is what two
coincident surfaces produce when the passes disagree on a depth tie
[INFERENCE]. They are the only samples above 5 LSB; every other sample on every
part is within 5, and 94–100% are within 2. The remaining ~1 LSB spread is the
8-bit UV lookup, BC7 block noise and mip/filter rounding, not a colour term.

The two untextured Astra hair parts render exactly `UNTEXTURED_COLOR`
(`#9aa3ad` = 154, 163, 173; 4,848 opaque pixels of that value, no other dominant
colour), which is the clay fallback the panel already badges as "no diffuse".

## 4. Wire: the edges, in the texture's colours

Wire rasterises the triangle edges only - the gaps between them stay see-through,
exactly as before - and each edge now samples the diffuse at its own UV instead of
using one flat line colour. Untextured parts keep the neutral clay. There is no
alpha test in this pass, so the topology still shows every triangle including
cutout cards' quads, and no ink shell is drawn (it would fill the holes).

Before/after on real mods: `real-before-ellen-wire-expanded.png` (shipped: flat
light lines, no colour) against `real-after-ellen-wire-expanded.png`, with close
and mid crops; the same pair for Roxymod at the docked size.

Peaks are measured on the composited frame (page screenshot of the stage), which
is what the panel shows. Wire is now an authored-colour pass, like Diffuse, so its
peak follows the texture:

| mod | mode | stage | drawing buffer | peak | ≥245 | ≥250 |
| --- | --- | --- | --- | --- | --- | --- |
| Ellen | In-Game | docked 650x405 | 649x404 | 202 | 0 | 0 |
| Ellen | In-Game | expanded 1080x900 | 1079x899 | 202 | 0 | 0 |
| Roxy | In-Game | docked | 649x404 | 174 | 0 | 0 |
| Roxy | In-Game | expanded | 1079x899 | 197 | 0 | 0 |
| Ellen | Wire | docked | 649x404 | 253 | 2,895 | 1,019 |
| Ellen | Wire | expanded | 1079x899 | 253 | 1,617 | 123 |
| Roxy | Wire | docked | 649x404 | 221 | 0 | 0 |
| Roxy | Wire | expanded | 1079x899 | 249 | 1 | 0 |
| Ellen | Diffuse (unlit) | docked / expanded | 649x404 / 1079x899 | 252 / 253 | authored | authored |
| Roxy | Diffuse (unlit) | docked / expanded | 649x404 / 1079x899 | 221 / 251 | authored | authored |

Ellen's white dress is authored 252–253, so its wire lines reach that value;
Roxymod's atlas tops out at ~249. **The 0 ≥245/250 guarantee now covers In-Game
only**: Wire, Diffuse and Outline are unlit passes that show the authored colour,
which is the point of colouring the lines. The In-Game numbers are unchanged from
the shipped build.

## 5. No regression

**Pixel equality on real mods** (same stage, dpr, camera; before is the shipped
`ModelViewer`, after is this branch):

| frame | differing subpixels | max |
| --- | --- | --- |
| Ellen In-Game docked 650x405 | 0 / 789,750 | 0 |
| Ellen In-Game expanded 1080x900 | 0 / 2,916,000 | 0 |
| Roxymod In-Game docked | 0 / 789,750 | 0 |
| Roxymod In-Game expanded | 0 / 2,916,000 | 0 |

The synthetic fixture was also byte-identical before/after on In-Game, Diffuse
and Outline when the renderer change landed; this round changes only the Wire
branch of the material.

**Supersample factor and memory** (Ellen, dpr 1; target size is what the
renderer's `setSize` was called with):

| configuration | drawing buffer | factor | target | notes convention (16 B/px) | exact (20 B/px) |
| --- | --- | --- | --- | --- | --- |
| docked 650x405 | 649x404 = 0.26 Mpx | **1x direct** | none | **0 MB** | **0 MB** |
| expanded 1080x900 | 1079x899 = 0.97 Mpx | **2x** | 2158x1798 = 3.88 Mpx | 62.1 MB | 77.6 MB |
| expanded 2234x1161 | 2233x1160 = 2.59 Mpx | **1.5x** | 3350x1740 = 5.83 Mpx | 93.3 MB | 116.6 MB |
| expanded 3000x1700 | 2999x1699 = 5.10 Mpx | **1x direct** | none | 0 MB | 0 MB |

2x is refused where 2x would exceed 9.5 Mpx (2.59 × 4 = 10.36) and 1.5x fits
(2.59 × 2.25 = 5.83); a 5.10 Mpx buffer fits neither and draws direct. Docked is
still direct and allocates nothing.

**Clamp**: driving the wheel out to the stop on Ellen gives `5.868594699355505`
at both the 405 px and the 900 px stage (13 wheel steps, start
`3.602678647094658`). That is the same 5.8686 the shipped zoom-budget notes
recorded for Ellen; the clamp code is not in the diff.

**Frame interval**: rAF median 8.3 ms (p90 8.4–8.6, p99 8.7–10.8) at 1080x900 and
2234x1161 on the fixture, In-Game and Wire — the harness browser's 120 Hz
cadence, not the owner's display. The In-Game frame is byte-identical on the
fixture and on real mods, so the change cannot move it. Wire draws one edge pass
per part and allocates nothing extra.

## 6. A texture that cannot be decoded

`BelleStars_Toggles` (4 parts, 9 toggles) exposed a real defect on the way into
the preview: its `WiseBowTieA` LightMap and MaterialMap are BC6H **mode 15**,
the one mode with 16-bit endpoints. `texture2ddecoder` 0.1.2 builds its endpoint
mask as `1u16 << endpoint_bits`, so that block overflows: a debug build panics
inside the dependency and a release build wraps the shift to a zero mask, painting
the block from endpoint 0 - a silently wrong colour either way. Upstream is still
0.1.2, so the fix is on our side:

- **Reject the mode before the decoder sees it.** `bc6_uses_sixteen_bit_endpoints`
  scans each 16-byte block's mode bits (the mode is the first five bits, low bit
  first) and returns a typed `AppError::Texture` instead of calling the decoder.
  That is deterministic in both profiles: no panic, and no wrapped-mask garbage.
- **Contain any other decoder panic.** Every compressed decode runs inside
  `catch_unwind`, mapped to the same typed error, so a third-party parser cannot
  take the preview down. The BC6H scan means this net is a fallback, not the
  primary path.
- **Report it, never apply it.** A failed decode leaves the part untextured and
  the loader warns
  `texture could not be decoded and is shown untextured: <file> (<error>)`
  (the prefix is stable; both decode sites in `mesh_loader/commands.rs` use it).
- **Show it in the panel.** The preview panel counts those warnings and renders a
  compact line at the bottom of the stage - "2 textures could not be decoded and
  are shown untextured." - with the file names and the decoder error in its
  tooltip. No new panel, no new setting. `TEXTURE_WARNING_PREFIX` in
  `ModDetailPanel.tsx` matches the loader's prefix, and the Rust pipeline test
  pins the wording.

Debug-build evidence (the profile `cargo test` uses), `BelleStars_Toggles` through
the real `build_preview`:

```
dumped BelleStars_Toggles: 4 parts (3 textured), 9 toggles
  warning: BelleStarsHair: no diffuse texture is shipped for this part; ...
  warning: texture could not be decoded and is shown untextured: ./Textures/Extra/WiseBowTieALightMap.dds (Could not decode texture: BC6H mode 15 (16-bit endpoints) is not supported by the texture decoder.)
  warning: texture could not be decoded and is shown untextured: ./Textures/Extra/WiseBowTieAMaterialMap.dds (Could not decode texture: BC6H mode 15 (16-bit endpoints) is not supported by the texture decoder.)
  warning: Skipped 32199 triangles from variants the saved toggle state does not draw.
```

The other library mods dump in the same debug run with no failure:

```
dumped EllenMod_merge: 2 parts (2 textured), 1 toggles
dumped Roxymod: 1 parts (1 textured), 6 toggles
dumped Qingyimod: 3 parts (3 textured), 0 toggles
dumped AstraYaoMod: 4 parts (2 textured), 1 toggles
```

No panic; 3 of 4 parts still carry their diffuse and render
(`real-belle-diffuse-docked.png`), and the panel shows the line
(`real-belle-texture-warning-panel.png`). Covered by
`texture::tests::rejects_bc6_blocks_with_sixteen_bit_endpoints`,
`texture::tests::rejects_a_truncated_bc6_payload` and
`mesh_loader::commands::pipeline_tests::reports_a_texture_that_cannot_be_decoded`.

## 7. Removed

Renderer (previous round, kept): the inert `gl.toneMapping`, Wire's flat line
material, a duplicated MaterialMap guard in the fragment shader, the duplicated
cutout threshold literal.

DTO fields with no reader anywhere in the preview path (frontend or Rust), removed
from both `src/types/preview.ts` and `src-tauri/src/mesh_loader/model.rs`:

| removed | kind | why it was dead |
| --- | --- | --- |
| `MeshPart.textureError` / `texture_error` | string | only assigned; the same failure already becomes a `warnings` entry |
| `MeshPart.material` / `material` | file name | only assigned; the loader keeps the name on its `TextureMatch` for the side-map lookup |
| `MeshPart.lightMapMaterial` / `light_map_material` | file name | only assigned; `TextureMatch` keeps it |
| `MeshPart.materialMapMaterial` / `material_map_material` | file name | only assigned; `TextureMatch` keeps it |
| `MeshPart.sourceFiles` / `source_files` | string list | only assigned from buffers the loader already holds |
| `MeshPreview.modName` / `mod_name` | string | only assigned; the panel shows the installed-mod record's display name |
| `MeshPreview.iniFile` / `ini_file` | string | only assigned; the `ini_used` tracker existed only to fill it |
| `MeshPreview.usedDefaultLayout` / `used_default_layout` | bool | only assigned; the `&mut` plumbing through `resolve_indices` existed only to fill it |

Readers found and kept: `MeshPreview.modFolder` (panel routing and the store),
`.parts`, `.togglesApplied`, `.toggles`, and `MeshPart.name` / `.vertexCount` /
`.triangleCount` (framing, keys, hidden parts), `.positions` / `.normals` / `.uvs`
/ `.indices`, `.texture`, `.lightMap`, `.materialMap`, `.hasAlpha` (the renderer).
`MeshPreview.warnings` has no UI reader today but is kept: it is the loader's only
diagnostic channel and removing it would delete the messages themselves - wiring
it into the panel is a follow-up outside this change.

Four Rust tests asserted the removed file-name fields; they now assert the decoded
map instead (`part.texture.is_some()`, `part.light_map.is_some()`,
`part.material_map.is_some()`), and the exact-name matching coverage lives on the
`TextureMatch` tests that remain.

## 8. Checks

- `pnpm typecheck` - clean.
- `pnpm build` - clean.
- `cargo test --lib` - 327 passed, 0 failed, 1 ignored (the three new tests are the two BC6 failure paths and the loader's warning for them).

## 9. Upstream, and what stays open

- `texture2ddecoder` 0.1.2 is the latest release and still cannot decode BC6H
  mode 15 (`1u16 << 16` in `bc6.rs`), so that one mode is *rejected with a
  warning* rather than decoded: the affected baked maps on `BelleStars_Toggles`
  stay untextured. Vendoring a patched decoder (the mask only needs a `u32`
  shift) would recover them; it is a larger change than this release wants and is
  left for a follow-up.
- `MeshPreview.warnings` now has one reader (the texture-decode line). The other
  warnings - hidden variants, missing buffers - remain in the DTO without a UI
  reader.

## Crops

Real mods: `real-before-ellen-wire-expanded.png` (shipped wire silhouette, no
colour) against `real-after-ellen-wire-expanded.png`, with
`real-after-ellen-wire-expanded-close.png` / `-mid.png` and
`real-after-ellen-wire-docked.png`; `real-before-roxy-wire-docked.png` against
`real-after-roxy-wire-docked.png`, with
`real-after-roxy-wire-expanded-close.png` / `-mid.png` and
`real-after-roxy-wire-expanded.png`. Other modes on real mods:
`real-after-ellen-ingame-expanded.png`, `real-after-ellen-diffuse-expanded.png`,
`real-after-roxy-ingame-docked.png`.

The BC6 case: `real-belle-diffuse-docked.png` (the mod rendering with its two
rejected baked maps; the hair is the clay part) and
`real-belle-texture-warning-panel.png` (the panel line).

Synthetic fixture: `mode-ingame-docked.png`, `mode-diffuse-docked.png`,
`mode-outline-docked.png`, `mode-ingame-expanded.png`,
`mode-diffuse-expanded.png`.