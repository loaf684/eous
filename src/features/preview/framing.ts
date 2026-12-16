import * as THREE from "three";

import type { CameraPreset, MeshPart } from "@/types/preview";

/** Canonical normalized world height of every framed model, resting on y = 0. */
export const CANONICAL_HEIGHT = 2.0;

/** Vertical field of view of the preview camera, in degrees. */
export const CAMERA_FOV = 36;

/** Camera distance bounds in canonical normalized units (model height = 2.0). */
export const MIN_ORBIT_DISTANCE = 0.32;
export const MAX_ORBIT_DISTANCE = 8.5;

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
  min: THREE.Vector3;
  max: THREE.Vector3;
  center: THREE.Vector3;
  radius: number;
  /** Extent of the combined mesh on each local axis. */
  size: THREE.Vector3;
}

/** Bounding box and sphere of a set of parts, ignoring non-finite vertices. */
export function boundsOf(parts: MeshPart[], positionsOf: (part: MeshPart) => Float32Array): Bounds {
  const min = new THREE.Vector3(
    Number.POSITIVE_INFINITY,
    Number.POSITIVE_INFINITY,
    Number.POSITIVE_INFINITY,
  );
  const max = new THREE.Vector3(
    Number.NEGATIVE_INFINITY,
    Number.NEGATIVE_INFINITY,
    Number.NEGATIVE_INFINITY,
  );

  for (const part of parts) {
    const positions = positionsOf(part);
    for (let index = 0; index + 2 < positions.length; index += 3) {
      const x = positions[index];
      const y = positions[index + 1];
      const z = positions[index + 2];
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
    return {
      min: new THREE.Vector3(-0.5, 0, -0.5),
      max: new THREE.Vector3(0.5, 1, 0.5),
      center: new THREE.Vector3(0, 0.5, 0),
      radius: 1,
      size: new THREE.Vector3(1, 1, 1),
    };
  }

  const size = max.clone().sub(min);
  const center = min.clone().add(max).multiplyScalar(0.5);
  return { min, max, center, radius: Math.max(size.length() * 0.5, 0.001), size };
}

/** Which local axis is the character's height. */
export type UpAxis = "y" | "z";

export interface Framing {
  bounds: Bounds;
  upAxis: UpAxis;
  /** Uniform scale bringing the model's height (or max span) to `CANONICAL_HEIGHT`. */
  unitScale: number;
  /** Normalized world-space bounding radius after scaling to canonical height. */
  worldRadius: number;
  /** Normalized world-space height (typically `CANONICAL_HEIGHT` = 2.0). */
  worldHeight: number;
}

/**
 * Frame the model uniformly across all XXMI games:
 * - Unity (ZZZ) and Unreal (WWMI) dump Z-up; Genshin/HSR/HI3/Endfield dump Y-up.
 * - Bounding-box proportions still override when a third-party export uses the
 *   opposite up-axis.
 * - Normalizes every game's coordinate units (Unity meters ~1.6, Unreal cm ~170,
 *   quantized SNORM16 [-1, 1]) to a canonical 2.0-unit height resting on y = 0.
 */
export function frameModel(
  parts: MeshPart[],
  positionsOf: (part: MeshPart) => Float32Array,
  importer?: string,
): Framing {
  const bounds = boundsOf(framingParts(parts), positionsOf);
  const imp = importer?.toUpperCase();
  const prefersYUp = imp === "GIMI" || imp === "SRMI" || imp === "HIMI" || imp === "EFMI";

  const upAxis: UpAxis = prefersYUp
    ? bounds.size.z > bounds.size.y * 1.3
      ? "z"
      : "y"
    : bounds.size.y > bounds.size.z * 1.3
      ? "y"
      : "z";

  const rawHeight = upAxis === "y" ? bounds.size.y : bounds.size.z;
  const dominant = Math.max(rawHeight, bounds.size.x * 0.75, 0.001);
  const unitScale = CANONICAL_HEIGHT / dominant;
  const worldRadius = Math.max(bounds.radius * unitScale, 0.25);
  const worldHeight = Math.max(rawHeight * unitScale, 0.2);

  return { bounds, upAxis, unitScale, worldRadius, worldHeight };
}

export interface Orientation {
  rotation: [number, number, number];
  scale: [number, number, number];
  position: [number, number, number];
}

/**
 * Compute world transform placing the character upright, un-mirrored (Unity/UE
 * left-handed → Three.js right-handed via negative X scale), scaled to
 * canonical height, centered on X/Z = 0, with feet resting on Y = 0.
 */
export function orientationFor(framing: Framing): Orientation {
  const { bounds, upAxis, unitScale } = framing;
  const s = unitScale;
  const { center, min } = bounds;

  if (upAxis === "y") {
    // World = (-s*x + tx, s*y + ty, s*z + tz); min.y -> 0, center.x/z -> 0
    return {
      rotation: [0, 0, 0],
      scale: [-s, s, s],
      position: [center.x * s, -min.y * s, -center.z * s],
    };
  }

  // Rotation (-PI/2 around X) maps local (x, y, z) -> (x, z, -y);
  // scale (-s, s, s) maps local -> (-s*x, s*z, -s*y);
  // min.z -> 0, center.x/y -> 0.
  return {
    rotation: [-Math.PI / 2, 0, 0],
    scale: [-s, s, s],
    position: [center.x * s, -min.z * s, center.y * s],
  };
}

export interface CameraPose {
  position: [number, number, number];
  target: [number, number, number];
}

/** Default framing distance in canonical units so the full model fills ~76% of the stage. */
export function framedDistance(framing: Framing): number {
  const halfFovRad = THREE.MathUtils.degToRad(CAMERA_FOV * 0.5);
  const byHeight = (framing.worldHeight * 0.5) / Math.tan(halfFovRad) * 1.32;
  return Math.max(byHeight, framing.worldRadius * 2.35, 1.8);
}

/** Canonical camera poses for quick-view preset buttons. */
export function cameraPoseFor(preset: CameraPreset, framing: Framing): CameraPose {
  const d = framedDistance(framing);
  const midY = framing.worldHeight * 0.52;

  switch (preset) {
    case "back":
      return {
        position: [0, midY + framing.worldHeight * 0.05, -d],
        target: [0, midY, 0],
      };
    case "left":
      return {
        position: [-d, midY + framing.worldHeight * 0.04, 0],
        target: [0, midY, 0],
      };
    case "right":
      return {
        position: [d, midY + framing.worldHeight * 0.04, 0],
        target: [0, midY, 0],
      };
    case "face": {
      const headY = framing.worldHeight * 0.83;
      const closeDist = Math.max(framing.worldHeight * 0.58, 0.9);
      return {
        position: [0, headY + 0.03, closeDist],
        target: [0, headY, 0],
      };
    }
    case "front":
    default:
      return {
        position: [0, midY + framing.worldHeight * 0.05, d],
        target: [0, midY, 0],
      };
  }
}
