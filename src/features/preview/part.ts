import * as THREE from "three";

import type { MeshPart } from "@/types/preview";
import { decodeIndices, decodeNormals, decodePositions, decodeUvs } from "./meshopt";
import { applyRecolor } from "./recolor";

/**
 * Geometry and material for one draw range.
 *
 * Every buffer arrives base64 of meshoptimizer-encoded bytes because that is
 * both the smallest and the only binary channel a JSON payload gives the
 * webview; each is decoded once per part and cached against the payload object,
 * because framing reads every position before the mesh is built and a toggle
 * rebuild hands back the same parts again.
 */
interface Decoded {
  positions: Float32Array;
  normals: Float32Array | null;
  uvs: Float32Array | null;
}

const decoded = new WeakMap<MeshPart, Decoded>();

export function partPositions(part: MeshPart): Float32Array {
  return decode(part).positions;
}

function decode(part: MeshPart): Decoded {
  const cached = decoded.get(part);
  if (cached) return cached;

  const positions = decodePositions(part);
  const normals = decodeNormals(part);
  const uvs = part.uvs.length > 0 ? decodeUvs(part) : null;

  const entry: Decoded = {
    positions,
    // Rust always sends normals, and uvs only for a part that binds a map; a
    // buffer that does not match the vertex count is treated as absent.
    normals: normals.length === part.vertexCount * 3 ? normals : null,
    uvs: uvs && uvs.length === part.vertexCount * 2 ? uvs : null,
  };
  decoded.set(part, entry);
  return entry;
}

/**
 * Drop triangles whose indices point past the vertex array: the backend drops
 * them too, so this only ever catches a malformed payload - without it one bad
 * index would draw garbage or throw for the whole part.
 */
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
  const { positions, normals, uvs } = decode(part);
  const geometry = new THREE.BufferGeometry();

  geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
  if (normals) {
    geometry.setAttribute("normal", new THREE.BufferAttribute(normals, 3));
  } else {
    geometry.computeVertexNormals();
  }
  if (uvs) geometry.setAttribute("uv", new THREE.BufferAttribute(uvs, 2));

  const vertexCount = Math.floor(positions.length / 3);
  geometry.setIndex(
    new THREE.BufferAttribute(sanitize(decodeIndices(part), vertexCount), 1),
  );
  geometry.computeBoundingSphere();

  return geometry;
}

export interface MaterialOptions {
  map: THREE.Texture | null;
  normalMap: THREE.Texture | null;
  /** Alpha cutout for hair, lace and leaves. */
  cutout: boolean;
  wireframe: boolean;
}

/**
 * A physically based material lit by the studio environment.
 *
 * The albedo is still the mod's own texel and nothing else; what the environment
 * adds is the light every surface actually receives - a diffuse fill all round,
 * plus the broad, dim sheen of a rough surface. That sheen is what keeps dark
 * leather and stockings off the floor instead of crushing to black. Roughness is
 * high and metalness is zero, so the reflected lobe stays wide and weak: no
 * Fresnel patch on a smooth thigh, and nothing the mod did not paint can reach
 * the top of the range.
 */
export function buildMaterial(
  part: MeshPart,
  { map, normalMap, cutout, wireframe }: MaterialOptions,
): THREE.MeshStandardMaterial {
  const material = new THREE.MeshStandardMaterial({
    // With a diffuse map the base colour stays white so the map's own colours
    // are shown unmodified; a part with no colour map is drawn in clay.
    color: new THREE.Color(map ? "#ffffff" : "#c9b19a"),
    roughness: 0.9,
    metalness: 0,
    wireframe,
    alphaTest: cutout ? 0.5 : 0,
    // ZZZ meshes are not consistently wound, so render both faces.
    side: THREE.DoubleSide,
    // Absent maps are left out rather than passed as undefined, which three
    // warns about on every material it builds.
    ...(map ? { map } : {}),
    ...(normalMap
      ? {
          normalMap,
          // ZZZ's maps are authored for DirectX, which stores the green channel
          // the other way up: without the flip the relief lights from the wrong
          // side and creases read as dark blotches.
          normalScale: new THREE.Vector2(1, -1),
        }
      : {}),
  });

  applyRecolor(material, part.recolor);
  return material;
}
