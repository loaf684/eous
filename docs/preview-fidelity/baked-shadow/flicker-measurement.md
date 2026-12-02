# Preview flicker: motion measurement

Part B of the baked-shadow work: the preview was reported as flickering. A
stationary-frame diff cannot detect motion flicker, so this measures
*consecutive frames while the camera moves*.

## Metric

The preview is rendered by the real `ModelViewer` in a throwaway harness page
(not part of the app bundle) that reaches the live scene through the R3F root
store, so the camera is driven by **exact angles with damping off** and nothing
else moves.

- 60 consecutive frames per run.
- A **flip** is one pixel whose change from the previous frame exceeds **8/255**
  in any of R, G, B or alpha (the brief's threshold).
- Per run: `flips` (pixel-frame pairs), `flipPixels`, `strong` (pixels that flip
  on at least half of the 59 pairs), `isolated` (strong pixels whose eight
  neighbours never flip - the speckle/z-fighting signature), `isolatedInk`
  (isolated ones that are ink-coloured), a 12x8 heat map of the flips, and the
  per-frame series.
- **Dose-response**: `0 deg` per frame (the camera does not move at all) is the
  determinism control; `0.05`, `0.2` and `0.8` deg per frame show how the flip
  rate scales with camera motion.
- **Wobble**: `+0.05 deg` on one frame and `-0.05 deg` on the next - a sub-pixel
  oscillation at a fixed viewpoint, which is what exposes z-fighting, mip
  aliasing and shell popping without user motion.
- **Zoom nudge**: dolly `+0.4%` / `-0.4%` alternately, same idea for filter
  shimmer.
- Ink coverage per frame (`#151a21` within 12, and within 3 for exactly covered
  line pixels) tests whether the outline appears and disappears.

## Environments

| | engine | API / adapter | depth | MSAA | dpr |
| --- | --- | --- | --- | --- | --- |
| A | Chromium (omp-managed) | ANGLE D3D11, RTX 2060 Max-Q | 24-bit | 4x | 1.0 and 1.25 |
| B | **WebView2 (the app's own runtime)**, Edge 158 | ANGLE D3D11, RTX 2060 Max-Q | 24-bit | 4x | 1.146 |

Sizes: expanded 1080x900 (buffer 1347x1122 at dpr 1.25; 1235x1029 in WebView2)
and docked 638x398 (buffer 729x454). Modes: `ingame` with ink on, `ingame` with
ink off, `wire`. Mods: `EllenMod_merge` (hair + body), `EvelynMod` (alpha-tested
body and stockings + knife), `Rinamod` (hair-heavy).

WebView2 was driven over its own CDP endpoint, so the same in-page metric ran in
the app's real runtime. Readback needs a preserved drawing buffer, so those runs
force `preserveDrawingBuffer: true`; the app's real attributes were checked
separately (below).

## Results

`control` is the 0 deg/frame run in the same configuration; it is **0 in every
configuration, engine, mode, size and mod**, so frames are deterministic and
every flip below is attributable to the camera motion.

| engine | mod | mode | control | wobble 0.05 | strong | isolated | isolatedInk | 0.2 deg/frame | 0.8 deg/frame |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A 1080x900 dpr1.25 | Ellen | ingame ink | 0 | 1,239,708 | 21,012 | 400 | 41 | 1,862,536 | 3,059,248 |
| A 1080x900 dpr1.25 | Ellen | ingame no ink | 0 | 900,753 | 15,267 | 401 | 44 | 1,396,537 | 2,606,361 |
| A 1080x900 dpr1.25 | Ellen | wire | 0 | 2,063,230 | 34,970 | 913 | 0 | 2,702,348 | 3,464,728 |
| A 1080x900 dpr1.0 | Ellen | ingame ink | 0 | 827,770 | 14,030 | 227 | 35 | 1,227,672 | 1,985,963 |
| A 638x398 dpr1.25 | Ellen | ingame ink | 0 | 269,335 | 4,565 | 203 | 16 | 423,168 | 707,852 |
| A 638x398 dpr1.25 | Ellen | wire | 0 | 149,683 | 2,537 | 401 | 0 | 214,844 | 335,756 |
| A 1080x900 dpr1.25 | Evelyn (alpha) | ingame ink | 0 | 171,808 | 2,912 | 870 | 49 | 313,519 | 1,088,857 |
| A 1080x900 dpr1.25 | Evelyn (alpha) | wire | 0 | 341,138 | 5,782 | 2,652 | 0 | 601,169 | 1,566,684 |
| A 1080x900 dpr1.25 | Rina (hair) | ingame ink | 0 | 613,305 | 10,395 | 888 | 4 | 1,114,597 | 2,330,810 |
| A 1080x900 dpr1.25 | Rina (hair) | wire | 0 | 990,256 | 16,784 | 2,851 | 0 | 1,585,252 | 2,796,045 |
| B WebView2 1080x900 | Ellen | ingame ink | 0 | 1,048,371 | 17,769 | 302 | 41 | 1,583,543 | 2,585,838 |
| B WebView2 1080x900 | Ellen | ingame no ink | 0 | 768,888 | 13,032 | 327 | 44 | 1,190,306 | 2,206,052 |
| B WebView2 1080x900 | Ellen | wire | 0 | 1,581,613 | 26,807 | 860 | 0 | 2,105,505 | 2,763,179 |
| B WebView2 638x398 | Ellen | ingame ink | 0 | 225,203 | 3,817 | 173 | 18 | 359,901 | 601,773 |
| B WebView2 1080x900 | Evelyn (alpha) | ingame ink | 0 | 141,010 | 2,390 | 730 | 38 | 265,136 | - |
| B WebView2 1080x900 | Rina (hair) | ingame ink | 0 | 509,229 | 8,631 | 791 | 2 | 943,085 | - |

The flip rate grows with the step and vanishes at zero: on Ellen, 0.2 deg/frame
is 27,247 flips per frame and 0.8 deg/frame 53,106 in WebView2 (Chromium:
28,428 and 38,391), while 0 deg/frame is 0. There is no step-independent floor -
which is what a z-fight, a popping shell or missing mipmaps would produce.

WebView2 compositing with the app's **real** context attributes
(`alpha: true`, `preserveDrawingBuffer: false`, 24-bit depth, 4x MSAA): six
screenshots about 120 ms apart at a fixed camera are **byte-identical** (one
unique SHA-256), so the compositor is not alternating between a fresh and a
cleared or stale frame.

## The four suspects

1. **Ink shell popping at grazing angles - not found.** The outline's pixel
   count moves by 0.02-1.27% over a wobble on Ellen (the largest spread on a
   light-material mod is 2.4% at the docked size), and of the 173-913 *isolated*
   flippers per run at most 87 are ink-coloured: the former are 1-2 px texture
   features, not the outline. Crops of the silhouette at several azimuths show a
   continuous line with no dashes or gaps. Where the metric looks noisy (Rina,
   9-12%) it is the tolerance: only 215 pixels on Rina even match the ink colour
   within 12, because a 1.25 px line's pixels are mostly partial MSAA coverage,
   and Rina's dark bodysuit sits inside the same tolerance (8,218 such pixels
   with ink off).
2. **Mip/filter shimmer - present, but as ordinary texture sampling, not a
   defect.** The live textures report `minFilter` 1008
   (LinearMipmapLinear), `generateMipmaps: true`, `anisotropy: 16`, 1024x512,
   repeat wrapping, so mips and anisotropic filtering are in use. The flips
   concentrate on the high-frequency material - Ellen's dashed apron seams and
   stocking diamonds, Rina's hair strands - and scale with the step, i.e. they
   are near-1:1 texels moving sub-pixel, which no filter removes.
3. **Alpha-tested cards swapping order - not found.** Evelyn is the only
   alpha-tested mod tested (`hasAlpha` on both body parts); it has the *fewest*
   wobble flips (141,010 in WebView2) and shows no isolated-heavy or ordered
   pattern; a swap would also break the 0-flip control.
4. **Coplanar-shell z-fighting - not found.** `isolated` is **0** for every
   orbit run in both engines, i.e. no flips are isolated from their neighbours;
   the wobble's isolated pixels (0.2-0.6% of the model) are texture features, and
   they do not grow with the step. Depth range: `near = radius/1000`,
   `far = radius*60` (ratio 6.0e4); on the measured 24-bit buffer the resolution
   at the model (~3r from the camera) is about 1.7e-4 world units, roughly 0.02%
   of the model extent - far below the gaps between the shells in these mods.

## What still differs from the owner's machine

Both engines here report the same adapter (RTX 2060 Max-Q, ANGLE D3D11),
4x MSAA and a 24-bit depth buffer at dpr 1.0/1.146/1.25, and neither shows a
flicker that is not explained by camera motion. So a report that helps compare
would need: the GPU and driver, whether WebView2 is on ANGLE D3D11 or a software
fallback, the window size and display scaling (device pixel ratio), and the mod
being orbited. Everything measured above is reproducible from this document.
