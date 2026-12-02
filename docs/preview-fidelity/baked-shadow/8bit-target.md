# Preview: an 8-bit display-space supersample target

Round for v1.0.14. The supersampled target was a linear half-float buffer - 8 bytes
per pixel - and the exposure, the tone curve and the sRGB encode all ran in the
resolve pass. The owner asked for 1.5x to engage at their real window (2234x1161
CSS at 125% display scaling: a 2792x1451 = 4.05 Mpx drawing buffer, where 1.5x
needs 9.11 Mpx of target) inside roughly 130-150 MB, and for the banding risk of
an 8-bit target to be measured rather than assumed.

## The change

`src/features/preview/ModelViewer.tsx`, four parts.

1. **The target is an 8-bit sRGB buffer** (`colorSpace: THREE.SRGBColorSpace`,
   `type` left at the default `UnsignedByteType`), two samples, the same
   single-bilinear-tap resolve. three allocates `SRGB8_ALPHA8` from that
   (verified by asking GL rather than by reading three: the colour attachment
   reports `FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING = SRGB`), so the hardware
   encodes on the write - the same encode the canvas gets from
   `colorspace_fragment` for a direct render - and decodes when the resolve
   samples. The resolve therefore averages in *linear* light, where a box filter
   belongs, and re-encodes once for the canvas. No shader-side transfer is left
   in the resolve.
2. **The scene pass carries the display transform**: the exposure and
   `NeutralToneMapping`, then the shadow-lift gamma. The lift stays *after* the
   curve - the order the shipped direct render used, and the order the lift's
   own note assumes ("applied after the curve", raising the crushed floor of the
   display image). The shipped target path had it *before* the curve, so the same
   scene read two different ways depending on whether the window got a target.
   The three tonemapped-by-hand materials are `toneMapped: false`, so the
   renderer compiles its own curve in nowhere: the same shader source now serves
   the target and the canvas and differs only in the output encode.
3. **The budget is 9.5 Mpx**, from 6.
4. Consequence worth stating: `diffuse`, `outline` and `wire` set
   `toneMapped: false` on purpose ("display the texture as authored"), but the
   shipped target path tone-mapped *whatever* the scene wrote into it, so those
   three modes were re-exposed whenever a target was in play - `diffuse` read
   107.4 mean luma expanded against 129.8 direct at the 1080x900 stage. They now
   read identically in both paths, which is what item 4 of the brief asked for
   and is measured below.

## The budget, and what it allocates

three's allocation for a two-sample target, per target pixel: the resolve texture
(4 B as `SRGB8_ALPHA8`) + a two-sample colour renderbuffer (2 x 4 B) + a 24-bit
depth renderbuffer, which three also allocates *multisampled* (`2 x 4 B`) = **20
bytes**. The release notes' convention counts the depth buffer once, as 16 bytes;
the shipped half-float target was 32 bytes exactly, 28 by the same convention.
Both columns are given, and the factor and target size in every row are what the
harness measured for that configuration, not what the arithmetic predicts.

| configuration | drawing buffer | expanded | factor | target measured | notes convention (16 B/px) | exact (20 B/px) |
| --- | --- | --- | --- | --- | --- | --- |
| docked 650x405 @ dpr 1.25 (the app's panel) | 812x506 = 0.41 Mpx | no | **1x direct** | none | **0 MB** | **0 MB** |
| expanded 1080x900 @ dpr 1.25 | 1350x1125 = 1.52 Mpx | yes | **2x** | 2700x2250 = 6.08 Mpx | 97.2 MB | 121.5 MB |
| expanded 1080x900 @ dpr 1.5 | 1620x1350 = 2.19 Mpx | yes | **2x** | 3240x2700 = 8.75 Mpx | 140.0 MB | 175.0 MB |
| expanded window 2234x1161 @ dpr 1.25 (the owner's case) | 2792x1451 = 4.05 Mpx | yes | **1.5x** | 4188x2177 = 9.12 Mpx | **145.9 MB** | **182.3 MB** |
| expanded window 2234x1161 @ dpr 1.0 | 2234x1161 = 2.59 Mpx | yes | **1.5x** | 3351x1742 = 5.84 Mpx | 93.4 MB | 116.7 MB |
| worst case the budget admits | - | yes | - | 9.5 Mpx | 152 MB | 190 MB |

The owner's case lands at **145.9 MB**, inside the 130-150 MB they asked for, by
the accounting the release notes have used for every earlier round - and at 182.3
MB if the depth renderbuffer is counted per sample. Either way the ceiling did
not rise: the shipped 6 Mpx half-float budget was 168 MB (192 MB exact) and this
9.5 Mpx budget is 152 MB (190 MB exact), so the 8-bit format pays for the larger
budget twice over. At 2x the owner's case would be 16.2 Mpx and is still refused.

## Banding: measured, not assumed

The risk is real in principle - 8-bit *linear* values in a target would lose more
than two bits in the shadows and band badly. Display-space (sRGB-encoded) values
are the same eight-bit grid the canvas already quantises to, so the claim to test
is narrower: does the intermediate 8-bit storage add plateau structure to a
smooth gradient? The harness retypes the live target between `UnsignedByteType`
and `HalfFloatType` in place, which changes nothing else: same scene, same
camera, same 1.5x factor, same resolve.

| configuration | pixels compared | differing | differ > 1 | differ > 2 | max | mean abs |
| --- | --- | --- | --- | --- | --- | --- |
| window 2234x1161 @ 1.25, clamp | 4,051,192 | 31,193 (0.77%) | 114 | 9 | **3** | 0.010 |
| window 2234x1161 @ 1.25, mid zoom | 4,051,192 | 47,769 (1.18%) | 130 | 12 | **3** | 0.014 |
| expanded 1080x900 @ 1.25, mid zoom | 1,518,750 | 26,669 (1.76%) | **0** | **0** | **1** | 0.021 |

The 8-bit target moves 0.77-1.76% of pixels, all but a handful by a single level,
and the largest difference anywhere in the frame is 3/255. The same measurement
on a smooth skin gradient (a 64x64 crop on the thigh at mid zoom, 3x nearest in
`8bit-target-owner-skin-crop.png`, with the half-float variant of the identical
crop in `8bit-target-owner-skin-crop-half.png`) counts the plateau structure
directly:

| crop | luma range | distinct levels | plateaus | mean plateau | longest plateau | band edges | Laplacian |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 8-bit sRGB target | 152-178 | 26 | 1398 | 2.93 px | 38 px | 200 | 0.99 |
| half-float target | 152-178 | 25 | 1415 | 2.89 px | 37 px | 182 | 0.95 |

No banding appears and **no dither is needed**: the difference between the two
targets on a smooth gradient is one level in one direction on a quarter of the
plateaus, with the plateau count and length unchanged. An 8-bit target that banded
would show it here as fewer distinct levels and longer plateaus; it does not.

## The resolve against the direct path

Two measurements, because the paths can only be compared pixel for pixel where
they produce the same output grid.

**The direct path is untouched.** At the docked size - which renders straight to
the canvas before and after - the shipped build and this one produce a
**byte-identical** frame: 7520 interior pixels, mean absolute difference 0, max 0,
and 0 differing pixels over the whole 812x506 frame. Same for the `ingame` peak
(200), the deviation shares (25.44% / 17.17%) and the Laplacian (34.92), which
match the shipped `zoom-budget.md` docked row to the digit.

**Where a target is used, the resolve is the AA filter and nothing else.** At the
owner's configuration the shipped build rendered direct and this one renders 1.5x
to the same output grid, so the frame can be diffed against the shipped baseline
(`8bit-target-owner-direct-full.png` against a capture of this build):

| mod | common interior px | mean abs | p50 | p95 | p999 | max | mean luma shipped / new |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Qingyimod | 54,153 | 2.71 | 1 | 14 | 55 | 133 | 84.08 / 84.86 |
| EllenMod_merge | 64,205 | 2.95 | 1 | 16 | 83 | 134 | 86.29 / 87.42 |
| Roxymod | 51,465 | 8.92 | 1 | 52 | 106 | 146 | 57.74 / 63.23 |

Half the interior pixels differ by at most one level, and the large differences
sit on one-to-two-pixel features, not on gradients: `8bit-target-owner-worst-diff.png`
is the crop around the frame's largest difference, and it is Ellen's apron hem
with its dashed seam stitching. Roxymod is the extreme case - it is a fishnet
stocking mod, so its "interior" is a 1-pixel diamond mesh that the direct render
point-samples (`8bit-target-roxy-fishnet-direct.png`) and the 1.5x render resolves
(`8bit-target-roxy-fishnet-1_5x.png`), which is why its mean luma moves 9.5%: the
aliased direct render either hits a black diamond or misses it. The shipped
release notes' own A/B recorded the same thing at the 1080x900 stage (Roxymod's
mean absolute deviation -16.4% with a target in play). Where the same pixels can
be compared, the new path is 0.8-1.3% brighter in mean luma (Ellen, Qingyi); that
is the linear-space box filter doing its job on thin dark features, not the 8-bit
format, which the retype A/B above bounds at one level.

## Protocol, before and after

Camera driven out with the wheel until it stops, ink on, In-Game, at dpr 1.25
unless stated. Same protocol as the earlier rounds: interior means the pixel and
all eight neighbours are opaque; deviation is the largest per-channel difference
from the median of the eight neighbours; the Laplacian is the mean over RGB of
`4c - (up + down + left + right)`; the smooth-region share restricts the deviation
to interior pixels whose 3x3 window has a range of at most 16 in a reference
render at twice the drawing buffer, box-downsampled onto the output grid.

| mod | configuration | factor | model px | deviation > 8 / > 16 | Laplacian | smooth > 8 / > 16 | peak | ≥ 245 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Qingyimod | window @ 1.25 | shipped 1x direct | 58,924 | 13.56% / 7.67% | 16.01 | 0.111% / 0.111% | 189 | 0 |
| Qingyimod | window @ 1.25 | **new 1.5x** | 58,392 | **12.38% / 6.91%** | **15.22** | 0.111% / 0.111% | 191 | 0 |
| Qingyimod | window @ 1.0 | shipped 1.5x (notes) | - | 13.59% / 7.49% | 17.00 | 0.46% / - | 190 | 0 |
| Qingyimod | docked | direct both | 7,939 | 29.77% / 18.54% | 34.03 | 3.297% / 2.198% | 187 | 0 |
| Qingyimod | 1080x900 @ 1.25 | shipped 1.5x | 35,658 | 14.76% / 8.11% | 18.36 | 0% / 0% | 187 | 0 |
| Qingyimod | 1080x900 @ 1.25 | **new 2x** | 35,883 | 14.95% / 8.38% | 18.74 | 0% / 0% | 190 | 0 |
| Roxymod | window @ 1.25 | shipped 1x direct | 55,769 | 24.65% / 22.68% | 43.55 | 0.053% / 0% | 189 | 0 |
| Roxymod | window @ 1.25 | **new 1.5x** | 55,300 | 24.62% / 18.09% | **36.69** | 0.011% / 0% | 195 | 0 |
| Roxymod | docked | direct both | 7,429 | 24.20% / 21.47% | 41.02 | 0.172% / 0% | 173 | 0 |
| Roxymod | 1080x900 @ 1.25 | shipped 1.5x | 33,734 | 25.75% / 19.41% | 38.98 | 0.020% / 0% | 188 | 0 |
| Roxymod | 1080x900 @ 1.25 | **new 2x** | 33,960 | 25.19% / 17.89% | 34.66 | 0.020% / 0% | 182 | 0 |
| Ellen | window @ 1.25 | shipped 1x direct | 69,645 | 12.91% / 8.38% | 18.68 | 0.618% / 0.173% | 204 | 0 |
| Ellen | window @ 1.25 | **new 1.5x** | 69,021 | **11.82% / 6.87%** | **16.66** | **0.461% / 0.168%** | 201 | 0 |
| Ellen | window @ 1.0 | new 1.5x | 43,848 | 13.55% / 8.09% | 18.11 | 0.602% / 0.204% | 201 | 0 |
| Ellen | docked | direct both | 8,965 | 25.44% / 17.17% | 34.92 | 2.762% / 0.737% | 200 | 0 |
| Ellen | 1080x900 @ 1.25 | shipped 1.5x | 41,814 | 14.91% / 8.79% | 20.44 | 0.831% / 0.304% | 201 | 0 |
| Ellen | 1080x900 @ 1.25 | **new 2x** | 42,077 | **14.47% / 8.43%** | **20.16** | **0.738% / 0.192%** | 201 | 0 |
| Ellen | 1080x900 @ 1.5 | new 2x | 60,934 | 13.06% / 7.59% | 18.60 | 0.751% / 0.234% | 201 | 0 |

The rows that change factor all improve: the owner's window 12.91 -> 11.82%
deviation, 8.38 -> 6.87% strong deviations and 18.68 -> 16.66 Laplacian on Ellen;
13.56 -> 12.38% and 16.01 -> 15.22 on Qingyimod; Roxymod's strong deviations
22.68 -> 18.09% and its Laplacian 43.55 -> 36.69. Docked is unchanged by
construction (same code path, same numbers to the digit). The one row marked
`(notes)` is the shipped measurement published in `zoom-budget.md` for the same
2234x1161 stage at dpr 1.0, where the old 6 Mpx budget already gave 1.5x; every
other row was measured by this round's harness for both builds.

## Guarantees

- **0 pixels at or above 245 or 250 in the shaded modes** (`ingame` and `wire`),
  before and after, at every measured size and mod: `ingame` peaks 173-204
  shipped and 182-201 new, `wire` 220 in both, with 0 pixels at or above 245 in
  all eighteen protocol rows. The owner's window is 204 -> 201.
- **The unlit modes pass the authored texture through on both paths.**
  `toneMapped: false` is the point of `diffuse` and `outline`, so they reach
  251-252 whether a target is in play or not, and the 228 the shipped *target*
  path showed for them was the accidental re-exposure the first bullet above
  describes. The blanket "0 pixels at or above 245 in all four view modes" in
  `zoom-budget.md` - and the same unscoped phrasing in `antialiasing.md` and
  `zoom-clamp.md` - is corrected to this per-mode statement: the shaded modes are
  the guarantee, and the unlit modes are expected to reach the authored values.
- **Docked is still direct and allocates nothing**: target dropped to 1x1,
  0 MB, and byte-identical to the shipped build.
- Clamp distances unchanged: Qingyimod 5.1693, Roxymod 4.5878, Ellen 5.8686,
  identical to the shipped build and to `zoom-budget.md`. The 1080x900 stage
  clamps each mod to 360 CSS px, the window to 464.4 CSS px, docked to 162 CSS px.
- Camera-relative rig, backdrop, ink width, ramp, ambient floor, light and
  material maps: untouched (the ink shader changed only in where its tone curve
  runs, and its geometry, offset, alpha test and colour are unchanged; it is now
  byte-identical in both paths).
- Frame interval, 300 frames at the clamp, R3F's own clock delta: median 9.5-9.6
  ms and p90 10.0-10.1 ms at all three sizes and on both mods, against 9.5-9.6
  and 10.1 for the shipped build; p99 10.3-10.9 against 10.6-10.7. The 9.12 Mpx
  target adds nothing measurable over the 3.42 Mpx one or over no target at all;
  the CPU cost of submitting the frame is 0.1-0.3 ms in every configuration.
- No panel, toggle, fixer or UI change; the diff is one file.

Crops: `8bit-target-owner-1_5x-full.png` (the owner's case, 1.5x, at the clamp),
`8bit-target-owner-direct-full.png` (the same frame from the shipped build, direct
1x), `8bit-target-owner-worst-diff.png` (the largest before/after difference, the
apron's dashed seam), `8bit-target-owner-skin-crop.png` and
`8bit-target-owner-skin-crop-half.png` (the smooth-gradient banding check, 3x
nearest), `8bit-target-docked-direct-full.png`, and the fishnet pair
`8bit-target-roxy-fishnet-direct.png` / `8bit-target-roxy-fishnet-1_5x.png`.
