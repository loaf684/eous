import * as THREE from "three";

import type { MeshPart } from "@/types/preview";

/** A stage at least this tall is the expanded preview. */
const EXPANDED_MIN_STAGE_HEIGHT = 600;
/** The smallest the character may get on screen, in CSS pixels… */
const MIN_ZOOM_MODEL_PX = 320;
/** …or as a share of the stage, whichever is larger. */
const MIN_ZOOM_STAGE_SHARE = 0.4;

/** Vertical field of view of the preview camera, in degrees. */
export const CAMERA_FOV = 38;

/**
 * Depth range, as multiples of the model's bounding radius. The orbit never
 * comes closer than 1.1R, so this clips nothing while keeping enough precision
 * that two surfaces a hair apart do not fight for the same depth.
 */
export const NEAR_DEPTH_RATIO = 0.1;
export const FAR_DEPTH_RATIO = 16;
export const MIN_ORBIT_RATIO = 1.1;

/** Part with no colour map: a neutral clay, not a grey that reads as "failed". */
export const CLAY_COLOR = "#c9b19a";

/**
 * The parts that carry the model. A stray prop (an untextured cloak, an
 * accessory authored in another orientation) must not decide the framing.
 */
export function framingParts(parts: MeshPart[]): MeshPart[] {
  if (parts.length <= 1) return parts;

  const largest = parts.reduce((max, part) => Math.max(max, part.triangleCount), 0);
  const threshold = Math.max(largest * 0.02, 1);
  const main = parts.filter((part) => part.triangleCount >= threshold);

  return main.length > 0 ? main : parts;
}

export interface Bounds {
  center: THREE.Vector3;
  radius: number;
  /** Extent of the combined mesh on each local axis. */
  size: THREE.Vector3;
}

/** Bounding box and sphere of a set of parts, ignoring non-finite vertices. */
export function boundsOf(parts: MeshPart[], positionsOf: (part: MeshPart) => Float32Array): Bounds {
  const min = new THREE.Vector3(Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY);
  const max = new THREE.Vector3(Number.NEGATIVE_INFINITY, Number.NEGATIVE_INFINITY, Number.NEGATIVE_INFINITY);

  for (const part of parts) {
    const positions = positionsOf(part);
    for (let index = 0; index + 2 < positions.length; index += 3) {
      const x = positions[index];
      const y = positions[index + 1];
      const z = positions[index + 2];
      // A corrupt buffer can carry NaN or infinities; one such vertex would
      // otherwise blow up the bounds and leave the viewport empty.
      if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(z)) continue;
      if (min.x > x) min.x = x;
      if (min.y > y) min.y = y;
      if (min.z > z) min.z = z;
      if (max.x < x) max.x = x;
      if (max.y < y) max.y = y;
      if (max.z < z) max.z = z;
    }
  }

  if (!Number.isFinite(min.x) || !Number.isFinite(max.x)) {
    return { center: new THREE.Vector3(), radius: 1, size: new THREE.Vector3(1, 1, 1) };
  }

  const size = max.clone().sub(min);
  const center = min.clone().add(max).multiplyScalar(0.5);
  return { center, radius: Math.max(size.length() * 0.5, 0.001), size };
}

/** Which local axis is the character's height. */
export type UpAxis = "y" | "z";

export interface Framing {
  bounds: Bounds;
  upAxis: UpAxis;
}

/**
 * Frame the model from the parts that carry it. YZZ/ZZZ buffers are Z-up, but
 * imported Genshin-style mods keep Y-up; pick the axis that is clearly the
 * height, with a margin so a coat or outstretched arm cannot flip a normal
 * Z-up model.
 */
export function frameModel(parts: MeshPart[], positionsOf: (part: MeshPart) => Float32Array): Framing {
  const bounds = boundsOf(framingParts(parts), positionsOf);
  return { bounds, upAxis: bounds.size.y > bounds.size.z * 1.3 ? "y" : "z" };
}

/** Where the group sits in world space once the handedness flip is applied. */
export interface Orientation {
  rotation: [number, number, number];
  scale: [number, number, number];
  position: [number, number, number];
}

/**
 * ZZZ authors in Unity's left-handed space while three.js is right-handed:
 * drawing the data as-is mirrors the character. Flipping X on the group is the
 * handedness conversion - three.js flips the winding for a negative-determinant
 * object, so the ink and culling stay right - and the translation cancels the
 * mirrored centre.
 */
export function orientationFor(upAxis: UpAxis, center: THREE.Vector3): Orientation {
  return upAxis === "y"
    ? { rotation: [0, 0, 0], scale: [-1, 1, 1], position: [center.x, -center.y, -center.z] }
    : { rotation: [-Math.PI / 2, 0, 0], scale: [-1, 1, 1], position: [center.x, -center.z, center.y] };
}

/** Distance at which the camera frames the character on the whole stage. */
export function framedDistance(radius: number): number {
  return radius * Math.hypot(1, 0.12);
}

/**
 * Far limit of the orbit dolly: the distance at which the character would shrink
 * to the smallest readable height, never inside the framing distance.
 */
export function zoomOutLimit(radius: number, modelHeight: number, stageHeight: number): number {
  const framed = framedDistance(radius);
  if (stageHeight <= 0 || modelHeight <= 0) return radius * 12;

  const smallest =
    stageHeight >= EXPANDED_MIN_STAGE_HEIGHT
      ? Math.max(MIN_ZOOM_MODEL_PX, stageHeight * MIN_ZOOM_STAGE_SHARE)
      : stageHeight * MIN_ZOOM_STAGE_SHARE;
  const distance =
    (modelHeight * stageHeight) / (2 * Math.tan(THREE.MathUtils.degToRad(CAMERA_FOV / 2)) * smallest);

  return Math.max(framed, distance);
}
