# Preview: spatial noise when zoomed out

The owner reports noise that is visible **while standing still** and appears
**when zooming out** in the expanded preview. A frame-to-frame metric cannot see
that (a still noisy frame has zero flips), so this measures noise *inside one
still frame* at the zoom levels where it is reported.

## Metric

Rendered by the real `ModelViewer` in a throwaway harness page (not part of the
app bundle), expanded stage, In-Game mode, ink on, on mods that ship alpha-tested
cutouts. Over pixels whose whole 3x3 neighbourhood is inside the model
(alpha >= 8):

- `lapVar` / `lapAbs` - variance and mean of the 3x3 Laplacian of luminance.
- `median8` / `median16` - pixels differing from the median of their eight
  neighbours by more than 8 / 16 (out of 255).
- `holes` - transparent pixels with all eight neighbours opaque: alpha-test
  speckle, which is static and therefore matches the report.
- **`alias`** - the same frame against a **supersampled reference**: the same
  camera rendered at 2x resolution and box-filtered back down. Reported over all
  interior pixels and, separately, restricted to pixels whose 3x3 window is
  *smooth in the reference* (range <= 16), which excludes geometry edges: a
  deviation there is a filtering defect, not a sampler resolving an edge.

Mods: `Qingyimod` (its hair-card diffuse is **75.2%** alpha-cut texels - the
hair/lace case), `EvelynMod` (1.3% of texels below 245, none below 128), and
`Roxymod` (52.5%) as further candidates. The alpha shares come from decoding the
installed colour maps directly.

## Zoom trend (Qingyimod, 1080x900, dpr 1.25)

| zoom | camera distance | interior px | median8 | median8 share | holes | alias meanAbs | alias share8 | smooth px | smooth meanAbs | smooth share8 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| close 0.5x | 1.26 | 404,858 | 13,261 | 3.3% | 2 | 2.56 | 6.5% | 354,207 | 0.63 | 0.68% |
| mid 1x | 2.51 | 144,110 | 11,022 | 7.6% | 9 | 5.11 | 14.4% | 106,642 | 1.01 | 1.46% |
| **min 4x** | 10.05 | 9,687 | 2,266 | **23.4%** | 6 | **12.78** | **36.2%** | 3,565 | 2.46 | **5.30%** |

`EvelynMod` shows the same trend, with the Laplacian included: `lapVar`
538 -> 1,428 -> 5,564 and `lapAbs` 5.76 -> 13.47 -> 41.62, alias meanAbs
2.20 -> 5.09 -> 15.18, alias share8 4.8% -> 11.7% -> 34.8%, smooth share8
0.34% -> 1.54% -> 4.76% (interior 372,574 -> 117,164 -> 7,865).

So the still-frame noise does rise sharply as the model shrinks: at minimum zoom
the figure is ~180 px tall in a 1347x1122 buffer, about a third of its interior
pixels differ from a supersampled reference by more than 8/255, and a quarter of
the *smooth* interior pixels do.

## The four causes, one at a time (Qingyimod, minimum zoom)

| variant | meanAbs | share8 | smooth meanAbs | smooth share8 | holes |
| --- | --- | --- | --- | --- | --- |
| baseline (as shipped) | 12.781 | 36.16% | 2.455 | 5.30% | 6 |
| (a) `alphaTest = 0` (no cutout at all) | 12.777 | 36.24% | 2.459 | 5.40% | 6 |
| (a) mip chain off (`LinearFilter`) | 13.279 | 36.98% | 2.579 | 6.76% | 6 |
| (b) `ClampToEdgeWrapping` | 12.765 | 36.13% | 2.465 | 5.37% | 6 |
| (c) anisotropy 8 (+ clamp) | 12.765 | 36.12% | 2.466 | 5.37% | 6 |
| (c) anisotropy 4 (+ clamp) | 12.776 | 36.25% | 2.475 | 5.31% | 6 |
| (d) baked data maps off | 13.799 | 36.16% | 2.260 | 4.19% | - |
| ink outline off | **9.335** | **25.76%** | 2.060 | **3.53%** | 0 |

- **(a) Alpha-test speckle from mipmaps: not present.** Disabling the test
  entirely changes nothing (12.777 vs 12.781) and `holes` stays at 6, so those
  are not cutout speckles. Dropping the mip chain makes the metric *worse*
  (13.28, smooth 6.76%), i.e. the mip chain is helping, not thinning alpha into
  holes. `alphaHash`/depth-prepass variants were therefore not pursued: there is
  no speckle to remove.
- **(b) Atlas seam bleed: not present.** `ClampToEdgeWrapping` on every texture
  moves the metric by 0.02 (12.765 vs 12.781) and the smooth share by 0.07
  points.
- **(c) Anisotropy: not the cause.** 16 (as shipped), 8 and 4 differ by 0.016.
- **(d) Data maps added by the baked-shadow PR: correct, and slightly
  beneficial.** `LightMap` and `MaterialMap` report `colorSpace: ""`
  (`NoColorSpace` = linear, not sRGB), `generateMipmaps: true`,
  `minFilter: 1008` (`LinearMipmapLinear`) and `anisotropy: 16`, i.e. they are
  linear, mipmapped and filtered like an atlas should be. Turning them **off**
  *raises* the error (13.80 vs 12.78, maxDiff 200.8 vs 175.8): they add no noise.

The only variant that moves the number is **turning the ink outline off**, which
removes 27% of the deviation (and drops `holes` to 0). The outline is a constant
1.25 CSS px hairline; at minimum zoom it is a large fraction of a ~180 px figure
and its internal contours alias against the pixel grid.

## Display scaling

Same measurement at dpr 1.25, 1.5 and 2.0 (Qingyimod, minimum zoom):

| dpr | buffer | alias meanAbs | alias share8 | smooth share8 | frame interval median |
| --- | --- | --- | --- | --- | --- |
| 1.25 | 1347x1122 | 12.78 | 36.2% | 5.30% | 9.5 ms |
| 1.5 | 1617x1347 | 12.47 | 34.6% | 5.06% | 9.5 ms |
| 2.0 | 2156x1796 | 12.95 | 33.2% | 7.33% | 9.5 ms |

Display scaling does not change the artifact.

## The installed v1.0.12 build

Launched the shipped `%LOCALAPPDATA%\ZZMM\zzmm.exe` with a CDP endpoint, opened
the Qingyimod preview, switched to 3D, expanded it and wheeled out to the
minimum. Its drawing buffer cannot be read back (`preserveDrawingBuffer: false`,
and a CDP init script does not reach the Tauri document, so the harness's
readback patch cannot be installed), so the shipped binary was compared on
**composited crops** instead: the same 700x700 centred clip of the expanded
stage at 2234x1203 CSS and dpr 1.146.

| | median8 in the crop | share | median16 | lapVar |
| --- | --- | --- | --- | --- |
| installed v1.0.12 | 4,218 | 0.66% | 1,902 | 46.4 |
| this branch, maps off, same crop | 3,350 | 0.52% | 1,374 | 32.6 |

Both are the same order of magnitude (the branch is 21% lower; the clip is 21 px
lower in the frame, so it is not an exact like-for-like), and the installed
build's picture at minimum zoom shows the same character as the harness: the ink
line and the thin strands breaking into dashes rather than continuous strokes.

## Conclusion

**The cause is not the preview's texture sampling.** None of the four named
causes - mip-thinned alpha, atlas seam bleed, anisotropy, the new data maps -
moves the still-frame metric; two of them are measurably helping. What is left is
geometric: at minimum zoom the model is ~180 px tall, a 1.25 CSS px ink hairline
and hair strands and straps are sub-pixel there, and 4x MSAA at 1x cannot resolve
them. The outline accounts for about a third of the deviation, the rest is edge
aliasing that no texture filter can remove. No fix is applied, per the brief: a
fix would have to change how the *outline* is drawn at small screen sizes (its
width or its presence), which is a look change, not a sampling fix.

Environment for comparison: Chromium (omp-managed) and WebView2 Edge 158, both
ANGLE/D3D11 on the same RTX 2060 Max-Q, 24-bit depth, 4x MSAA, dpr 1.25/1.5/2.0
and the shipped build's 1.146, stages 1080x900 and 2234x1203, mods with 75%/52%/
1.3% alpha-cut colour maps. If the owner still sees noise, the remaining
difference to name is the GPU driver version and whether their WebView2 is on
ANGLE D3D11 or a software fallback.
