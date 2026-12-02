# Preview: minimum-zoom clamp, and a 2-sample supersampled target

The owner picked the clamp. `zoom-out-noise.md` established that the remaining
noise is geometric - at ~200 px tall the ink hairline and the hair strands are
one to two pixels wide and no sampler resolves them - so instead of sampling
harder, the preview no longer lets the character get that small. The render
target also drops from 4x MSAA to 2 samples.

## The clamp

`src/features/preview/ModelViewer.tsx`. A perspective camera projects a world
height `h` at distance `d` to `h * stageHeight / (2 * d * tan(fov / 2))` pixels,
so the largest distance that keeps the character at the smallest allowed height
is solved directly:

```
smallest  = max(320 CSS px, 0.4 * stage height)      // MIN_ZOOM_MODEL_PX, MIN_ZOOM_STAGE_SHARE
maxDistance = max(framedDistance, modelHeight * stageHeight / (2 * tan(fov/2) * smallest))
```

- `modelHeight` is the model's extent on the up axis (`bounds.size` on the axis
  the orientation group puts on world Y), `framedDistance` is the distance
  `CameraRig` frames at (`radius * hypot(1, 0.12)`), so the cap can never push the
  camera closer than the preview starts.
- The stage height comes from a `ResizeObserver` on the canvas container, so the
  cap follows a window resize and the docked/expanded switch instead of freezing
  at whatever size the preview mounted with.
- It is handed to `OrbitControls` as `maxDistance`, so OrbitControls itself
  stops the dolly at the limit: the wheel converges on it and stops, with no
  overshoot and no snap. `minDistance` (the close limit for inspecting the face)
  is untouched.

### Measured, Qingyimod (the tightest of the three mods)

| stage (CSS) | dpr | required height | `maxDistance` | wheel stops at | model height at the clamp |
| --- | --- | --- | --- | --- | --- |
| expanded 898 | 1 | 359.2 | 5.1693 | 5.1693 (16 steps) | **366 CSS px** |
| expanded 898 | 1.5 | 359.2 | 5.1693 | 5.1693 | 366.7 CSS px |
| docked 396 | 1 | 320 | 2.5588 | 2.5588 (2 steps) | **331 CSS px** |
| docked 396 | 1.5 | 320 | 2.5588 | 2.5588 | 330.7 CSS px |
| expanded 1159 (the app's window) | 1 | 463.6 | 5.1693 | 5.1693 (16 steps) | **472 CSS px** |
| expanded 1159 | 1.5 | 463.6 | 5.1693 | 5.1693 | 471.3 CSS px |
| docked 403 (the app's panel) | 1 | 320 | 2.6041 | 2.6041 (2 steps) | **331 CSS px** |
| docked 403 | 1.5 | 320 | 2.6041 | 2.6041 | 330.7 CSS px |

The height is identical at both dprs - the rule is in CSS pixels, so a scaled
display changes how many device pixels that is, not how big the character looks.
Per mod the cap differs (Roxymod 4.5878 lands at 365.6 CSS px, Ellen 5.8686 at
406.4 CSS px) because it is computed from each model's own height, not from a
fixed distance.

Two consequences worth stating plainly:

- **Docked, the clamp leaves almost no zoom-out**: the docked stage is ~400 CSS
  px tall, so the 320 px floor is 80% of it; the framed distance is 2.5141 and
  the cap 2.5588-2.6041, i.e. 2-3.6% of travel. If the docked preview should be
  allowed to shrink further, the floor has to be a smaller absolute value (the
  stage share of 0.4 only reaches 160 px there, far below 320).
- **The artifact case is now unreachable**: setting the camera past the cap
  through the controls' own state snaps back to `maxDistance` on the next
  update (measured on Ellen: a request for 4x the framed distance, 14.41, came
  back at the 5.8686 cap).

## Re-measurement at the new floor

Still frame, expanded 1080x900, In-Game, ink on, dpr 1.25, 2-sample target,
camera driven out with the wheel until it stops. `median8Pct`/`median16Pct` are
the share of model-interior pixels differing from the median of their eight
neighbours by more than 8/255 and 16/255; `lapAbs` is the mean 3x3 Laplacian;
`smoothShare8` is the share over 8/255 restricted to pixels whose 3x3 window is
smooth in the supersampled reference.

| mod | model px at the clamp | interior | median8Pct | median16Pct | lapAbs | smoothShare8 | old floor (unclamped, 4-sample) median8Pct / smoothShare8 | close-zoom smoothShare8 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Qingyimod | 365.6 | 34,997 | **13.26** | 6.38 | 20.60 | **2.84** | 23.39 / 4.69 | 0.70 |
| Roxymod | 365.6 | 33,005 | **24.04** | 17.79 | 36.88 | **0.35** | 27.56 / 0.73 | 0.48 |
| Ellen | 406.4 | 41,364 | **14.11** | 8.07 | 23.52 | **1.86** | 27.21 / 4.77 | 0.25 |

Like for like on the target change alone (both at the old minimum distance,
Qingyimod): 4 samples 19.64% against 2 samples 21.03%, i.e. the clamp is by far
the dominant term (23.39 -> 13.26 at 2 samples is 21.03 -> 13.26).

Distance from the close-zoom floor: the smooth-region share at the clamp is
0.35% (Roxymod, at the floor), 1.86% (Ellen) and 2.84% (Qingyimod) against
0.25-0.70% at close zoom - so one to four times the floor, against seven to
eight times before the clamp. The interior deviation share is 13-24% at the
clamp against 3-17% at close zoom, and the remaining difference is that the
close-zoom model is far larger than the frame while the clamped one is a 366-406
px figure. The artifact the owner saw - a ~200 px character - is no longer
reachable.

## The 2-sample target

`SUPERSAMPLE = 2` and the four-tap box resolve are unchanged; the target's MSAA
drops from `samples: 4` to `samples: 2`. Cost, computed from three's allocations
(RGBA16F = 8 bytes/px; one multisample buffer, one resolve texture, plus a
24-bit depth buffer), not read from the driver:

| stage | drawing buffer (dpr 1.25) | target (2x) | 2 samples: resolve + 2x colour + depth | 4 samples |
| --- | --- | --- | --- | --- |
| docked 638x398 | 795x495 | 1590x990 | 12.6 + 25.2 + 6.3 = **44 MB** | 69 MB |
| expanded 1080x900 | 1347x1122 | 2694x2244 | 48.4 + 96.7 + 24.2 = **169 MB** | 266 MB |
| expanded, the app's window | 2560x1331 | 5120x2662 | 109 + 218 + 54.5 = **382 MB** | 600 MB |

Colour is RGBA16F (8 bytes/px: one resolve texture plus the multisampled colour
buffers) and the depth buffer is 24-bit (4 bytes/px). The 2-sample target is
about half the previous allocation at every size, which is the owner's pick; the
task's estimate (about 121 MB expanded, 30 MB docked) matches the colour buffers
alone - the resolve texture and depth add the rest. The earlier note in
`antialiasing.md` quoted colour only, hence its 242 MB against 266 MB here.

**Frame interval is unchanged**: 200-frame median 9.5-9.6 ms (p90 10.0-10.2),
measured at the clamped minimum docked and expanded, and at every distance in the
previous round; the scene is far from GPU-bound.

## Guarantees

- **0 model pixels at or above 245 and 250 in the shaded modes** (`ingame` and
  `wire`) at the clamped minimum on all three mods (peak 186-200); the unlit
  modes reach 251-252 on both paths by design (`8bit-target.md`).
- The clamp only limits zooming out: the close limit is unchanged
  (`minDistance = radius * 0.35`), the wheel still reaches it in 43 steps, and
  `clamp-ellen-closest-face.png` shows the face at that distance.
- Ramp, shading, AO strength, light/material maps, camera-relative rig, ink
  outline width, backdrop and all four view modes untouched; no panel, toggle or
  fixer change and no new UI switch.
- Crops: `clamp-qingyimod-min.png`, `clamp-roxymod-min.png`, `clamp-ellen-min.png`
  (the same 240x240 box that `antialias-after-min.png` used at the old, now
  unreachable minimum, 4x nearest), and `clamp-ellen-closest-face.png`.
