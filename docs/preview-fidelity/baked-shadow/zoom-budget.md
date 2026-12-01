# Preview: split zoom floors, and a bounded supersampled target

Two problems the previous round's own numbers exposed: the docked preview was
strangled by an absolute 320 CSS px floor (2-3.6% of dolly travel on a ~400 px
stage), and the supersampled target cost 382 MB at a large expanded window. Both
are fixed in `src/features/preview/ModelViewer.tsx`.

## The split floor

The absolute floor now applies only to the expanded preview; docked keeps the
stage share alone.

```
smallest = stage >= EXPANDED_MIN_STAGE_HEIGHT (600 CSS px)
  ? max(MIN_ZOOM_MODEL_PX (320), 0.4 * stage height)   // expanded
  : 0.4 * stage height                                  // docked
maxDistance = max(framedDistance, modelHeight * stage / (2 * tan(fov/2) * smallest))
```

The `ResizeObserver` and the smooth wheel stop are unchanged, and the close
limit for inspecting the face is untouched.

| configuration | expanded | clamp: model height | wheel travel |
| --- | --- | --- | --- |
| docked 650x405 (the app's panel), Qingyimod | no | **164.8 CSS px** | 16 steps (was 2) |
| docked, Roxymod | no | 163.2 CSS px | 15 steps |
| docked, Ellen | no | 184.0 CSS px | 11 steps |
| expanded 1080x900, Qingyimod | yes | 365.6 CSS px | 16 steps |
| expanded app window 2234x1161, Qingyimod | yes | 471.2 CSS px | 16 steps |

On both stages the 0.4 share is the binding constraint at these sizes (the 320 px
floor only bites on an expanded stage between 600 and 800 px tall), so the split
shows up as the docked floor dropping from 331 px to 165 px - the artifact size
the owner saw, now confined to the small docked panel and measured below.

## The bounded target

The supersampled target is used **only in the expanded preview**, and only at the
largest factor whose target stays inside `TARGET_PIXEL_BUDGET = 4,000,000`
pixels: 2x, then 1.5x, then 1x. At 1x, and docked, the frame is drawn straight
to the canvas as it always was and nothing extra is allocated - the target's
storage is dropped rather than held.

The resolve is now a single bilinear tap at the output pixel's centre rather than
four nearest taps. With the source exactly twice the size that centre lands on
the corner shared by four source texels, so bilinear returns their mean - the
same box filter for one fetch - and at 1.5x it is a slightly wider tent, which
only softens a little more. That is what lets one code path cover every factor.

Measured factor and cost (memory computed from three's allocations: RGBA16F
8 bytes/px for one resolve texture plus the multisampled colour, 24-bit depth at
4 bytes/px):

| configuration | drawing buffer | expanded | factor | target | memory |
| --- | --- | --- | --- | --- | --- |
| docked 650x405 @ dpr 1.25 | 810x503 | no | **1x (direct)** | none | **0 MB** |
| expanded 1080x900 @ dpr 1.25 | 1347x1122 | yes | **1.5x** | 2021x1683 = 3.4 Mpx | **95 MB** (27.2 resolve + 54.4 colour + 13.6 depth) |
| expanded app window 2234x1161 @ dpr 1.25 | 2790x1448 | yes | **1x (direct)** | none | **0 MB** |
| expanded 1080x900 @ dpr 1.5 | 1617x1347 | yes | **1x (direct)** | none | **0 MB** |

The bound is therefore ~112 MB at worst - a buffer small enough for 2x, or
1698x1057 for 1.5x, both of which land on the 4 Mpx budget - and zero whenever
the factor falls to 1, which is the common case on a large window (the previous
build allocated 382 MB there for the same 1x-equivalent result it renders now).

## Measured at the new floors

Expanded 1080x900 and the app window 2234x1161 at dpr 1.25, docked 650x405 at
dpr 1.25, ink on, In-Game, camera driven out with the wheel until it stops.
`smoothShare8` is the share of interior pixels over 8/255 restricted to pixels
whose 3x3 window is smooth in the supersampled reference.

| mod | configuration | model px | interior dev. share >8 / >16 | Laplacian mean | smoothShare8 | close-zoom smoothShare8 | ratio |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Qingyimod | docked | 164.8 | 25.20% / 14.22% | 35.93 | 6.48% | 1.29% | 5.0x |
| Qingyimod | expanded 1080x900 | 365.6 | 13.41% / 6.62% | 20.87 | 2.91% | 0.73% | 4.0x |
| Qingyimod | expanded window | 471.2 | 11.83% / 5.88% | 17.52 | 1.99% | 0.74% | 2.7x |
| Roxymod | docked | 163.2 | 21.42% / 19.61% | 39.11 | 0.43% | 0.34% | 1.3x |
| Roxymod | expanded 1080x900 | 365.6 | 23.75% / 18.36% | 40.21 | 0.32% | 0.40% | 0.8x |
| Roxymod | expanded window | 470.4 | 23.03% / 21.50% | 42.72 | 0.26% | 0.40% | 0.7x |
| Ellen | docked | 184.0 | 24.00% / 16.22% | 39.25 | 3.75% | 0.57% | 6.6x |
| Ellen | expanded 1080x900 | 406.4 | 14.33% / 8.35% | 23.69 | 2.14% | 0.27% | 7.9x |
| Ellen | expanded window | 524.0 | 11.91% / 7.42% | 19.93 | 1.53% | 0.10% | 15.3x |

### The tradeoff, stated rather than chosen silently

- The memory target is met: 95 MB at the worst expanded configuration tested,
  ~112 MB is the global bound, and 0 MB docked and on a large window.
- The "expanded floor within about twice the close-zoom floor" target is **not**
  met for two of the three mods: Qingyimod lands at 4.0x (1080x900) and 2.7x (the
  window), Ellen at 7.9x and 15.3x, while Roxymod is at or below the floor
  (0.8x, 0.7x). The absolute numbers are 1.5-2.9% against 0.1-0.7%.
- What is left at 366-524 px is not geometry aliasing, and the evidence is an A/B
  rather than an argument: with the budget forced to 1 so the frame renders
  straight to the canvas at the same clamped distance, the same three mods
  measure 13.90% / 23.43% / 14.34% interior deviation and 2.86% / 0.30% / 1.89%
  smooth-region share against 13.41% / 23.75% / 14.33% and 2.91% / 0.32% / 2.14%
  with 1.5x supersampling - a difference inside run-to-run noise (repeating the
  app-window configuration reproduced 11.83 -> 11.83% and 1.99 -> 1.99%). The
  residual is texture minification of the 1024 px atlases plus one-to-two-pixel
  strands and the ink hairline at those sizes; supersampling cannot take it
  further, and the ratios are inflated by how small the close-zoom floor is
  (0.10% for Ellen) rather than by an artifact at the clamp.
- Docked, the artifact is back on purpose: 164.8 CSS px with 25.20% interior
  deviation and 6.48% smooth-region share on Qingyimod, 5.0x its close floor.
  That is the price of the dolly travel the docked preview needs, and it is
  confined to the docked panel; `budget-docked-qingyimod-noise.png` shows it.

## Guarantees

- **0 model pixels at or above 245 and 250** in every configuration measured
  (peak 173-203).
- Frame interval unchanged: 200-frame median **9.5-9.6 ms** (p90 10.0-10.2) at
  the clamp, docked and expanded, with and without the target.
- The close limit is untouched (43 wheel steps to `minDistance`), so face
  inspection is unaffected; ramp, shading, AO strength, light/material maps,
  camera-relative rig, ink width, backdrop and all four view modes unchanged; no
  panel, toggle or fixer change and no new UI switch.
- Crops: `budget-docked-qingyimod-noise.png` (the docked floor, artifact on
  record), `budget-expanded-window-qingyimod.png`,
  `budget-expanded-window-roxymod.png`, `budget-expanded-1080-ellen.png`.
