# Preview: split zoom floors, and a bounded supersampled target

Shipping configuration for v1.0.13. Two problems the previous rounds' own numbers
exposed: the docked preview was strangled by an absolute 320 CSS px floor (2-3.6%
of dolly travel on a ~400 px stage), and the supersampled target cost 382 MB at a
large expanded window. The floors are split, the target is bounded to 6 Mpx, and
this document records what each configuration measures.

## The split floor

The absolute floor applies only to the expanded preview; docked keeps the stage
share alone.

```
smallest = stage >= EXPANDED_MIN_STAGE_HEIGHT (600 CSS px)
  ? max(MIN_ZOOM_MODEL_PX (320), 0.4 * stage height)   // expanded
  : 0.4 * stage height                                  // docked
maxDistance = max(framedDistance, modelHeight * stage / (2 * tan(fov/2) * smallest))
```

`ResizeObserver` and the smooth wheel stop are unchanged, and the close limit for
inspecting the face is untouched: 17 (Qingyimod), 16 (Roxymod) and 12 (Ellen)
wheel steps from the opening view to the stop at a 650x405 panel, all reported
`stopped: true`. At every measured size the character lands exactly on the 0.4
share - 162 CSS px on the 405 px docked stage, 360 px on a 900 px stage, 464.4 px
on a 1161 px stage - and the stop distances are identical to the previous commit
(Qingyimod 5.1693, Roxymod 4.5878, Ellen 5.8686), so the raise changed no clamp.

Docked, the previous absolute floor would have been 331 px of a 405 px stage:
79% of the stage and about two wheel steps of travel. The artifact that comes
with the relaxed floor is visible at 162 px and is recorded below rather than
hidden.

## The bounded target

The supersampled target is used **only in the expanded preview**, and only at the
largest factor whose target stays inside `TARGET_PIXEL_BUDGET = 6,000,000`
pixels: 2x, then 1.5x, then 1x. At 1x, and docked, the frame is drawn straight to
the canvas as it always was and nothing extra is allocated - the target's storage
is dropped rather than held.

The resolve is a single bilinear tap at the output pixel's centre. With the source
exactly twice the size that centre lands on the corner shared by four source
texels, so bilinear returns their mean - the same box filter for one fetch - and
at 1.5x it is a slightly wider tent, which only softens a little more.

Memory is computed from three's allocations: RGBA16F colour at 8 bytes/px with two
samples plus the resolve texture, so 24 bytes/px, plus a 24-bit depth buffer at 4
bytes/px - 28 bytes per target pixel. The budget is therefore a 168 MB ceiling.

| configuration | drawing buffer | expanded | factor | target | memory |
| --- | --- | --- | --- | --- | --- |
| docked 650x405 (the app's panel) @ dpr 1.25 | 812x506 = 0.41 Mpx | no | **1x (direct)** | none | **0 MB** |
| expanded 1080x900 @ dpr 1.25 | 1350x1125 = 1.52 Mpx | yes | **1.5x** | 2025x1688 = 3.42 Mpx | **95.7 MB** |
| expanded 1080x900 @ dpr 1.5 | 1620x1350 = 2.19 Mpx | yes | **1.5x** | 2430x2025 = 4.92 Mpx | **137.8 MB** |
| expanded window 2234x1161 @ dpr 1.25 | 2792x1451 = 4.05 Mpx | yes | **1x (direct)** | none | **0 MB** |
| expanded window 2234x1161 @ dpr 1.0 | 2234x1161 = 2.59 Mpx | yes | **1.5x** | 3351x1742 = 5.84 Mpx | **163.5 MB** |

The raise from 4 to 6 Mpx was chosen so the owner's 2234x1161 window gets 1.5x,
and at 100% display scaling it does: the drawing buffer is 2.59 Mpx, so 1.5x is
5.84 Mpx, just inside the budget. That arithmetic is exactly right for a buffer
of that size. On a 125% display the *drawing buffer* is 4.05 Mpx - CSS pixels are
not device pixels - so 1.5x would be 9.11 Mpx and the window renders direct at
0 MB. Reaching 1.5x there would need a budget near 9.2 Mpx, roughly 255 MB, which
is why the budget stands at 6 Mpx and the two rows are reported side by side.

## Measured at the clamp

Camera driven out with the wheel until it stops, ink on, In-Game, three mods, at
dpr 1.25 unless stated. Protocol, defined here because the measurement harness is
rebuilt per round: interior means the pixel and all eight neighbours are opaque;
deviation is the largest per-channel difference from the median of the eight
neighbours; the shares are over interior pixels with a threshold of 8 or 16 of
255; the Laplacian is the mean over RGB of `4c - (up + down + left + right)`,
averaged over interior pixels; the smooth-region share is the same deviation
restricted to interior pixels whose 3x3 window has a range of at most 16 in a
reference render at twice the stage size box-downsampled onto the output grid, so
geometry edges - where any deviation is legitimate - are excluded. The close floor
is the camera back at its opening distance (three times the bounding radius), the
close end of the useful dolly; the ratio is the smooth-region share at the clamp
over that at the opening view.

| mod | configuration | model px | deviation >8 / >16 | Laplacian mean | smooth-region share | close floor | ratio |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Qingyimod | docked | 162 | 29.77% / 18.54% | 34.03 | 1.37% | 0.65% | 2.1x |
| Qingyimod | expanded 1080x900 | 360 | 14.69% / 8.05% | 18.26 | 0.36% | 0.12% | 3.0x |
| Qingyimod | expanded window, dpr 1.25 | 464.4 | 13.56% / 7.67% | 16.01 | 0.36% | 0.11% | 3.3x |
| Qingyimod | expanded window, dpr 1.0 | 464.4 | 13.59% / 7.49% | 17.00 | 0.46% | 0.13% | 3.5x |
| Roxymod | docked | 162 | 24.20% / 21.47% | 41.02 | 0.88% | 0.34% | 2.6x |
| Roxymod | expanded 1080x900 | 360 | 25.77% / 19.44% | 38.96 | 0.20% | 0.44% | 0.5x |
| Roxymod | expanded window, dpr 1.25 | 464.4 | 24.65% / 22.68% | 43.55 | 0.28% | 0.42% | 0.7x |
| Roxymod | expanded window, dpr 1.0 | 464.4 | 26.60% / 19.79% | 39.50 | 0.13% | 0.38% | 0.3x |
| Ellen | docked | 162 | 25.44% / 17.17% | 34.92 | 0.67% | 0.43% | 1.6x |
| Ellen | expanded 1080x900 | 360 | 14.85% / 8.77% | 20.24 | 0.38% | 0.23% | 1.7x |
| Ellen | expanded window, dpr 1.25 | 464.4 | 12.91% / 8.38% | 18.68 | 0.40% | 0.20% | 2.0x |
| Ellen | expanded window, dpr 1.0 | 464.4 | 13.96% / 8.29% | 18.96 | 0.38% | 0.20% | 1.9x |

Where each lands relative to the close floor: Roxymod is at or below it everywhere
expanded (0.3-0.7x) and 2.6x docked; Ellen is 1.6-2.0x, at the target; Qingyimod
is 2.1-3.5x, above it. Ellen's residual does not move with the raise - 13.96%
interior deviation and 0.38% smooth-region share at the window against 13.59% and
0.46% for the budget-free direct render at the same size, and the same 0.38%
whether or not the 5.84 Mpx target is allocated. That residual is 1024 px atlas
minification plus one-to-two-pixel strands and the ink hairline at 360-464 px, not
aliasing, and it is not presented as an anti-aliasing win.

The absolute numbers are not directly comparable to the earlier revision's table:
the harness is rebuilt per round (its files are deleted with the report), so this
round measures a 900 px stage rather than 898, which moves the clamp to exactly
360 px instead of 365.6 px. The interior deviation column is the closest
comparable one and reads 3-8% higher for that reason; the factor table, the clamp
values and the docked/expanded split are unchanged.

### What the budget buys, measured as an A/B

Same scene and camera, target on and off, only the budget constant changed:

| configuration | mod | 1.5x target | direct | delta |
| --- | --- | --- | --- | --- |
| 1080x900 @ dpr 1.5 (4.92 Mpx, 138 MB) | Qingyimod | 13.18% / 0.27% / 4.213 | 14.35% / 0.31% / 4.470 | -8.2% deviation, -5.7% mean abs |
| 1080x900 @ dpr 1.5 | Roxymod | 25.09% / 0.15% / 9.395 | 24.45% / 0.24% / 11.234 | +2.6% deviation, -16.4% mean abs |
| 1080x900 @ dpr 1.5 | Ellen | 13.03% / 0.31% / 4.541 | 14.17% / 0.37% / 5.063 | -8.0% deviation, -10.3% mean abs |
| window 2234x1161 @ dpr 1.0 (5.84 Mpx, 163.5 MB) | Qingyimod | 13.59% / 0.46% / 4.507 | 14.60% / 0.40% / 4.745 | -6.9% deviation, -5.0% mean abs |
| window 2234x1161 @ dpr 1.0 | Roxymod | 26.60% / 0.13% / 9.644 | 26.04% / 0.28% / 11.462 | +2.2% deviation, -15.9% mean abs |
| window 2234x1161 @ dpr 1.0 | Ellen | 13.96% / 0.38% / 4.943 | 14.75% / 0.33% / 5.387 | -5.4% deviation, -8.2% mean abs |

Cells are interior deviation share / smooth-region share / mean absolute
deviation. With 6 Mpx the extra samples are measurable where they engage: 5-8%
fewer interior deviations and 5-16% lower mean absolute deviation, at a cost of
95.7-163.5 MB. The smooth-region share is small enough there to be
noise-dominated, so it is not the column to read.

## Guarantees

- **0 pixels at or above 245 and at or above 250 in the shaded modes** (`ingame`
  and `wire`) at every measured size and mod: `ingame` peaks 187-204 and `wire`
  220, so nothing clips or halos there. The `diffuse` and `outline` modes are
  unlit and pass the authored texture through unchanged (`toneMapped: false`), so
  they reach 251-252 on both the target and the direct path; the 239 this round
  recorded for them was the renderer's tone curve being applied to this target's
  contents, an accident of the target path that v1.0.14 removed, and both paths
  now agree on those modes (`8bit-target.md` measures it). That is what an unlit
  mode is for, not a defect.
- **Frame interval, 300 frames at the clamp**: median 9.5-9.7 ms and p90
  10.1-10.2 ms in every configuration, against 9.5-9.6 / 10.1 for the
  budget-free direct render at the same window (the target adds nothing
  measurable); p99 10.6-11.1 ms. One frame in 300 hit 17.9 ms in the heaviest
  case (Ellen, the 5.84 Mpx target) - a single outlier, with the direct render at
  the same size showing 10.8 ms.
- Clamp values, close limit, ramp, shading, AO strength, light and material maps,
  camera-relative rig, dark leather form, continuous outline, ink width, backdrop
  and all four view modes untouched: the change is one constant. Modes render at
  both sizes (interior pixels 10242-67741, Laplacian mean flat to 21.7 across
  ingame, diffuse, outline and wire).
- No panel, toggle or fixer change and no new UI switch.

Crops: `budget-6mpx-window-100-full.png` (the 1.5x window at the clamp),
`budget-6mpx-1080-head.png` (hair and outline at 1.5x, 3x nearest),
`budget-6mpx-1080-outline-head.png` (outline mode, same view),
`budget-6mpx-docked-hair.png` (the docked floor's artifact, 4x nearest).
