import * as THREE from "three";

import type { MeshPart, ShadingMode } from "@/types/preview";
import { decodeIndices, decodeNormals, decodePositions, decodeUvs } from "./meshopt";
import { applyPreviewShader } from "./recolor";

interface Decoded {
  positions: Float32Array;
  normals: Float32Array | null;
  uvs: Float32Array | null;
  indices: Uint16Array | Uint32Array;
}

/**
 * Content-keyed decode cache (LRU-bounded) so toggle rebuilds that return fresh
 * `MeshPart` JSON objects for unchanged parts never re-run WASM meshopt decoding.
 */
const MAX_DECODED_CACHE = 96;
const decodedBySignature = new Map<string, Decoded>();

function partSignature(part: MeshPart): string {
  const posHead = part.positions.slice(0, 24);
  const posTail = part.positions.slice(-16);
  const idxHead = part.indices.slice(0, 24);
  const idxTail = part.indices.slice(-16);
  const uvHead = part.uvs.slice(0, 16);
  return `${part.vertexCount}:${part.triangleCount}:${part.indexFormat}:${part.positions.length}:${posHead}:${posTail}:${part.indices.length}:${idxHead}:${idxTail}:${part.uvs.length}:${uvHead}`;
}

export function partPositions(part: MeshPart): Float32Array {
  return decode(part).positions;
}

function decode(part: MeshPart): Decoded {
  const sig = partSignature(part);
  const cached = decodedBySignature.get(sig);
  if (cached) {
    // Refresh LRU order.
    decodedBySignature.delete(sig);
    decodedBySignature.set(sig, cached);
    return cached;
  }

  const positions = decodePositions(part);
  const normals = decodeNormals(part);
  const uvs = part.uvs.length > 0 ? decodeUvs(part) : null;
  const vertexCount = Math.floor(positions.length / 3);
  const indices = sanitize(decodeIndices(part), vertexCount);

  const entry: Decoded = {
    positions,
    normals: normals.length === part.vertexCount * 3 ? normals : null,
    uvs: uvs && uvs.length === part.vertexCount * 2 ? uvs : null,
    indices,
  };

  decodedBySignature.set(sig, entry);
  if (decodedBySignature.size > MAX_DECODED_CACHE) {
    const oldest = decodedBySignature.keys().next().value;
    if (oldest !== undefined) decodedBySignature.delete(oldest);
  }
  return entry;
}

function sanitize(
  indices: Uint16Array | Uint32Array,
  vertexCount: number,
): Uint16Array | Uint32Array {
  let outOfRange = false;
  for (const value of indices) {
    if (value >= vertexCount) {
      outOfRange = true;
      break;
    }
  }
  if (!outOfRange) return indices;

  const kept: number[] = [];
  for (let triangle = 0; triangle + 2 < indices.length; triangle += 3) {
    const a = indices[triangle];
    const b = indices[triangle + 1];
    const c = indices[triangle + 2];
    if (a < vertexCount && b < vertexCount && c < vertexCount) kept.push(a, b, c);
  }
  return Uint32Array.from(kept);
}

export function buildGeometry(part: MeshPart): THREE.BufferGeometry {
  const { positions, normals, uvs, indices } = decode(part);
  const geometry = new THREE.BufferGeometry();

  geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
  if (normals) {
    geometry.setAttribute("normal", new THREE.BufferAttribute(normals, 3));
  } else {
    geometry.computeVertexNormals();
  }
  if (uvs) geometry.setAttribute("uv", new THREE.BufferAttribute(uvs, 2));

  geometry.setIndex(new THREE.BufferAttribute(indices, 1));
  geometry.computeBoundingSphere();

  return geometry;
}

export interface MaterialOptions {
  map: THREE.Texture | null;
  normalMap: THREE.Texture | null;
  /** Alpha cutout for hair, lace and leaves. */
  cutout: boolean;
  wireframe: boolean;
  shadingMode: ShadingMode;
  /** Active XXMI importer (`WWMI` uses Unreal DirectX normal-Y polarity). */
  importer?: string;
}

/**
 * Normal-map Y-channel convention per engine:
 * - Unity games (ZZMI, GIMI, SRMI, HIMI, EFMI): OpenGL `+G = up` → since
 *   D3D/3DMigoto DataTexture UVs have `v = 0` at top (`+v` down), Three.js's
 *   derivative bitangent points down, so `(1, -1)` aligns the relief.
 * - Unreal Engine (WWMI): DirectX `+G = down` → aligns directly with `(1, 1)`.
 */
function normalScaleForImporter(importer?: string): THREE.Vector2 {
  const isUnreal = importer?.toUpperCase() === "WWMI";
  return new THREE.Vector2(1, isUnreal ? 1 : -1);
}

export function buildMaterial(
  part: MeshPart,
  { map, normalMap, cutout, wireframe, shadingMode, importer }: MaterialOptions,
): THREE.MeshStandardMaterial {
  const material = new THREE.MeshStandardMaterial({
    color: new THREE.Color(map ? "#ffffff" : "#c9b19a"),
    // Balanced satin roughness (0.72 vs chalky 0.90) lets the 3-point softbox
    // studio HDRI carve subtle form & fabric sheen without plastic hot spots.
    roughness: map ? 0.72 : 0.78,
    metalness: 0.04,
    wireframe,
    alphaTest: cutout ? 0.5 : 0,
    side: THREE.DoubleSide,
    ...(map ? { map } : {}),
    ...(normalMap
      ? {
          normalMap,
          normalScale: normalScaleForImporter(importer),
        }
      : {}),
  });

  applyPreviewShader(material, part.recolor, shadingMode);
  return material;
}
