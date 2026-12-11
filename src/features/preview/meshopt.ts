/**
 * The viewer's half of the preview's mesh codec.
 *
 * Rust packs every part's streams with meshoptimizer and ships base64 of the
 * encoded bytes; this module runs the same library's WebAssembly decoder over
 * them (three bundles it, and it is the decoder glTF's `EXT_meshopt_compression`
 * uses). The Wasm is loaded on demand - it is never needed until a preview is
 * opened - and instantiated once per session, after which a decode is
 * synchronous.
 *
 * The backend pins the vertex codec to format version 0 for exactly this
 * reason: the decoder three ships predates the version 1 codec.
 */
import type { IndexFormat } from "@/types/preview";

/** The shape of three's decoder, as far as this module uses it. */
interface MeshoptDecoder {
  ready: Promise<void>;
  decodeVertexBuffer(
    target: Uint8Array,
    count: number,
    size: number,
    source: Uint8Array,
  ): void;
  decodeIndexBuffer(
    target: Uint8Array,
    count: number,
    size: number,
    source: Uint8Array,
  ): void;
  decodeIndexSequence(
    target: Uint8Array,
    count: number,
    size: number,
    source: Uint8Array,
  ): void;
}

let decoder: MeshoptDecoder | null = null;
let pending: Promise<void> | null = null;

/**
 * Fetch and instantiate the decoder. The preview store awaits this once per
 * session before it hands a payload to the viewer, so every later decode is
 * synchronous.
 */
export function whenMeshoptReady(): Promise<void> {
  pending ??= import("three/examples/jsm/libs/meshopt_decoder.module.js").then(
    async (module) => {
      await module.MeshoptDecoder.ready;
      decoder = module.MeshoptDecoder as MeshoptDecoder;
    },
  );
  return pending;
}

function instance(): MeshoptDecoder {
  if (!decoder) {
    throw new Error(
      "The preview decoder is not loaded yet; whenMeshoptReady() has to finish first.",
    );
  }
  return decoder;
}

/** base64 of little-endian bytes, as the Rust preview commands send them. */
function toBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return bytes;
}

/**
 * Decode one vertex stream into its own array.
 *
 * `stride` is the stream's element size in bytes (12 for a position or normal,
 * 8 for a UV pair), and the decoder writes exactly `count * stride` bytes.
 */
function decodeVertex(base64: string, count: number, stride: number): Uint8Array {
  const bytes = new Uint8Array(count * stride);
  if (count > 0) {
    instance().decodeVertexBuffer(bytes, count, stride, toBytes(base64));
  }
  return bytes;
}

export function decodePositions(part: {
  positions: string;
  vertexCount: number;
}): Float32Array {
  return new Float32Array(
    decodeVertex(part.positions, part.vertexCount, 12).buffer,
  );
}

export function decodeNormals(part: {
  normals: string;
  vertexCount: number;
}): Float32Array {
  return new Float32Array(decodeVertex(part.normals, part.vertexCount, 12).buffer);
}

export function decodeUvs(part: {
  uvs: string;
  vertexCount: number;
}): Float32Array {
  return new Float32Array(decodeVertex(part.uvs, part.vertexCount, 8).buffer);
}

/**
 * Decode a part's index stream. The triangle codec packs 16-bit indices and the
 * sequence codec carries 32-bit ones, which is what `format` says; the narrower
 * one halves what the geometry holds.
 */
export function decodeIndices(part: {
  indices: string;
  indexFormat: IndexFormat;
  triangleCount: number;
}): Uint16Array | Uint32Array {
  const count = part.triangleCount * 3;
  const width = part.indexFormat === "u16" ? 2 : 4;
  const bytes = new Uint8Array(count * width);
  if (count > 0) {
    const source = toBytes(part.indices);
    const target = instance();
    if (part.indexFormat === "u16") {
      target.decodeIndexBuffer(bytes, count, width, source);
    } else {
      target.decodeIndexSequence(bytes, count, width, source);
    }
  }
  return part.indexFormat === "u16"
    ? new Uint16Array(bytes.buffer)
    : new Uint32Array(bytes.buffer);
}
