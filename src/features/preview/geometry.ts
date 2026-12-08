import * as THREE from "three";

import type { MeshPart } from "@/types/preview";
import { decodeFloat32, decodeUint32 } from "./binary";

/**
 * Views into the preview's buffer blob.
 *
 * The backend sends every part's vertex and index buffers as one blob and the
 * payload describes them with byte offsets, so an attribute is a typed-array
 * view over bytes that are already in the webview: no base64 to inflate, no
 * copy, and no second string-shaped version of the mesh in the heap.
 */
interface PartBuffers {
  positions: Float32Array;
  /** Undefined until read; null when the buffer does not match the vertex count. */
  normals?: Float32Array | null;
  uvs?: Float32Array | null;
}

/**
 * One decode per part per buffer, shared by framing and by the geometry build.
 *
 * Framing reads every position to find the model's bounds, and the mesh build
 * then reads the same buffer again as a vertex attribute; a 60k-vertex part
 * costs a few MB of base64 either way, and the preview rebuilds on every toggle
 * flip, so the decode is cached against the part object Rust sent.
 */
const buffers = new WeakMap<MeshPart, PartBuffers>();

function cacheFor(part: MeshPart): PartBuffers {
  const cached = buffers.get(part);
  if (cached) return cached;
  const entry: PartBuffers = { positions: decodeFloat32(part.positions) };
  buffers.set(part, entry);
  return entry;
}

/** Vertex positions, decoded once. */
export function partPositions(part: MeshPart): Float32Array {
  return cacheFor(part).positions;
}

/** Vertex normals, or null when the buffer does not match the vertex count. */
export function partNormals(part: MeshPart): Float32Array | null {
  const entry = cacheFor(part);
  if (entry.normals === undefined) {
    const normals = decodeFloat32(part.normals);
    entry.normals = normals.length === part.vertexCount * 3 ? normals : null;
  }
  return entry.normals ?? null;
}

/** Texture coordinates, or null when the buffer does not match the vertex count. */
export function partUvs(part: MeshPart): Float32Array | null {
  const entry = cacheFor(part);
  if (entry.uvs === undefined) {
    const uvs = part.uvs.length > 0 ? decodeFloat32(part.uvs) : null;
    entry.uvs = uvs && uvs.length === part.vertexCount * 2 ? uvs : null;
  }
  return entry.uvs ?? null;
}

export interface Bounds {
  center: THREE.Vector3;
  radius: number;
  /** Extent of the combined mesh on each local axis. */
  size: THREE.Vector3;
}

/** Bounding box and sphere of a set of parts, ignoring non-finite vertices. */
export function boundsOf(parts: MeshPart[]): Bounds {
  const min = new THREE.Vector3(Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY);
  const max = new THREE.Vector3(Number.NEGATIVE_INFINITY, Number.NEGATIVE_INFINITY, Number.NEGATIVE_INFINITY);

  for (const part of parts) {
    const positions = partPositions(part);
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

/**
 * Drop triangles whose indices point past the vertex array. A mis-decoded index
 * buffer would otherwise make WebGL draw garbage or throw on the whole part.
 */
function sanitizeIndices(indices: Uint32Array, vertexCount: number): Uint32Array {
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

/** A drawable geometry for one part: positions, normals, uvs and indices. */
export function buildPartGeometry(part: MeshPart): THREE.BufferGeometry {
  const geometry = new THREE.BufferGeometry();

  geometry.setAttribute("position", new THREE.BufferAttribute(partPositions(part), 3));

  const normals = partNormals(part);
  if (normals) {
    geometry.setAttribute("normal", new THREE.BufferAttribute(normals, 3));
  } else {
    // Rust always sends normals; this is a belt-and-braces fallback.
    geometry.computeVertexNormals();
  }

  const uvs = partUvs(part);
  if (uvs) geometry.setAttribute("uv", new THREE.BufferAttribute(uvs, 2));

  const vertexCount = Math.floor(partPositions(part).length / 3);
  geometry.setIndex(
    new THREE.BufferAttribute(sanitizeIndices(decodeUint32(part.indices), vertexCount), 1),
  );
  geometry.computeBoundingSphere();

  return geometry;
}
