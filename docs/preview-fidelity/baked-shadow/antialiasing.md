# Preview: supersampled render target (anti-aliasing at small sizes)

The still-frame noise measured in `zoom-out-noise.md` is geometric: at minimum
zoom the figure is ~200 px tall, the ink outline is a 1.25 CSS px hairline and
hair strands and straps are one to two pixels wide, so 4x MSAA - the most the
context grants - cannot resolve them. This change renders the scene into a
target at twice the drawing buffer and resolves it with a box filter, so the
extra samples come from a larger render rather than from more coverage per
pixel. Scope is the render target and nothing else: no shading, ramp, AO
strength, data maps, camera rig or zoom limits are touched.

## What changed

`src/features/preview/ModelViewer.tsx`:

- A `SupersampledRenderer` inside the canvas draws the scene into a
  `WebGLRenderTarget` at `SUPERSAMPLE = 2` times the drawing buffer and then
  draws a full-screen quad that averages the four source texels of each output
  pixel (a true box filter: the target texture is `NearestFilter`, so the taps
  are exact). R3F stops its own render loop as soon as a frame callback has a
  priority above zero, so this is the only place a frame is drawn.
- The target is linear half-float with **4x MSAA**; three resolves the samples
  when the target is unbound, so geometry edges get MSAA coverage on top of the
  supersampled box.
- three applies neither the tone curve nor the output encode when it draws into
  a render target (`WebGLPrograms.getParameters`: `toneMapping = renderer.toneMapping`
  only when `currentRenderTarget === null`, and `outputColorSpace =
  LinearSRGBColorSpace` for a non-XR target), so the resolve pass applies
  `#include <tonemapping_fragment>` and `#include <colorspace_fragment>` after the
  filter. Verified: with the tone map left out the peak moved 187 -> 208 and the
  image brightened; with it in place the peak is back to 186-201, matching the
  direct path.
- The ink width is unchanged and needs no change: the shell's offset is
  `thickness / resolution * clipPosition.w * 2.0` with `resolution` in CSS
  pixels, so it is 1.25 CSS px at every zoom and camera distance. Supersampling
  is what makes that hairline resolve.

## Measurement (same protocol as `zoom-out-noise.md`)

Still frame, expanded 1080x900, In-Game, ink on, dpr 1.25. `median8Pct` is the
share of model-interior pixels differing from the median of their eight
neighbours by more than 8/255; `lapVar` is the 3x3 Laplacian variance.

| mod (alpha-cut share) | zoom | model px | median8Pct before -> after | lapVar before -> after | lapAbs before -> after |
| --- | --- | --- | --- | --- | --- |
| Qingyimod (75%) | close | 1122 | 3.28 -> 2.56 | 566 -> 529 | 6.33 -> 6.20 |
| Qingyimod (75%) | mid | 950 | 7.65 -> 6.50 | 1,066 -> 950 | 12.43 -> 11.91 |
| Qingyimod (75%) | **min** | 236 | **23.39 -> 19.64** | **3,332 -> 2,874** | 32.52 -> 30.56 |
| Roxymod (52%) | close | 1122 | 16.81 -> 16.84 | 5,081 -> 4,983 | 32.39 -> 33.25 |
| Roxymod (52%) | mid | 927 | 20.42 -> 21.20 | 7,999 -> 7,758 | 39.41 -> 39.50 |
| Roxymod (52%) | **min** | 230 | **27.56 -> 25.07** | **8,279 -> 3,827** | 48.70 -> 34.13 |
| Ellen (hair + body) | close | 1122 | 3.55 -> 3.05 | 836 -> 832 | 7.34 -> 7.47 |
| Ellen (hair + body) | mid | 899 | 9.14 -> 8.24 | 1,824 -> 1,706 | 15.95 -> 15.69 |
| Ellen (hair + body) | **min** | 195 | **27.21 -> 27.04** | **5,428 -> 5,028** | 40.54 -> 40.59 |

Sampling-density sweep on Qingyimod at minimum zoom, same metric:

| configuration | median8Pct | lapVar | target memory (expanded) |
| --- | --- | --- | --- |
| before (no target) | 23.39 | 3,332 | 0 |
| 2x supersample, no target MSAA | 22.20 | 3,699 | 48 MB |
| 2x supersample + 2x MSAA | 21.03 | 3,071 | 145 MB |
| **2x supersample + 4x MSAA (shipped)** | **19.64** | **2,874** | 242 MB |
| 4x supersample + 4x MSAA | 19.16 | 2,902 | 970 MB |

So: supersampling alone buys almost nothing (23.39 -> 22.20) because the target
and the reference both improve; the win comes from MSAA *on the target*, on top
of the box filter (-> 19.64, -16%). 4x supersampling adds 0.5 points for four
times the memory, so it is not taken.

**It does not reach the close-zoom floor.** At minimum zoom the smooth-only
share of pixels over 8/255 is 4.69% against 0.68% at close zoom - still seven
times the floor. The remaining source is sub-pixel *geometry*: an ink hairline
and hair strands that are one to two pixels wide at a ~200 px model height. A
4-sample or 16-sample estimate of a one-pixel feature is still far from a
converged image at those pixels, and no filter resolves a feature that is not
there in the samples; the crops show the dashes on the hair and the strap edges
softened but not gone.

## Cost

- **Frame interval: unchanged and not measurable.** 200-frame median interval
  was 9.5-9.6 ms (p90 10.0-10.2) in *every* configuration - docked 638x398 and
  expanded 1080x900, supersample 1, 2 and 4, target MSAA off, 2x and 4x. The
  scene is far from GPU-bound and the interval is dominated by a fixed ~9.5 ms
  compositor/scheduling floor, so the added GPU time does not move it. No GPU
  timer query is available on this path (the render happens inside the viewer),
  so the honest statement is: the interval did not change, and the added work is
  4x the covered fragments plus one fullscreen resolve pass per frame.
- **Memory** is the real cost: at the expanded stage and dpr 1.25 the target is
  2694x2244 RGBA16F (~48 MB per buffer), 4x MSAA makes it ~193 MB, plus the
  resolve texture - ~242 MB. Docked (795x495 canvas) it is ~60 MB. A 2-sample
  target halves it at the cost of 1.4 points of `median8Pct`; a plain 2x target
  with no MSAA quarters it at the cost of 2.6 points.

## Guarantees

- **0 model pixels at or above 245 and 250 in the shaded modes** in every
  configuration measured (three mods x three zoom levels, peak 174-201). The
  unlit modes (`diffuse`, `outline`) pass the authored texture through and reach
  251-252 on both paths; see `8bit-target.md`.
- **Cel look still crisp at mid zoom**: `antialias-after-mid-crisp.png` - flat
  colour blocks, hard cloth/skin boundaries, clean silhouette ink, fine accents
  (neon trim, straps) still sharp. Supersampling softened edge pixels by a
  sub-pixel amount and blurred nothing else.
- **Outline continuous**: `antialias-after-close.png` (close zoom) shows an
  unbroken hairline, and the minimum-zoom crop shows it thinner in the dashes
  rather than thickened into a blob.
- No change to the shading, ramp, AO strength, light/material maps, camera rig,
  zoom limits, backdrop, the four view modes, or any panel/toggle code.

## Crops

`antialias-before-min.png` (supersampling off) against
`antialias-after-min.png` (shipped), the same 240x240 device-pixel box at
minimum zoom, 4x nearest; `antialias-2x-only-min.png` and
`antialias-4x-min.png` are the density sweep; `antialias-after-mid-crisp.png`
and `antialias-after-close.png` are the crispness and continuity checks.
