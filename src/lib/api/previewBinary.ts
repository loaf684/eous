import type { ByteSpan, MeshPart, MeshPreview, MeshPreviewHeader } from "@/types/preview";

const MAGIC_Z = 0x5a; // 'Z'
const MAGIC_M = 0x4d; // 'M'
const MAGIC_P = 0x50; // 'P'

const utf8Decoder = new TextDecoder("utf-8");

function sliceSpan(
  buffer: ArrayBuffer,
  tailOffset: number,
  tailLength: number,
  span: ByteSpan,
  label: string,
): Uint8Array {
  if (span.length === 0) {
    return new Uint8Array(0);
  }
  const end = span.offset + span.length;
  if (span.offset < 0 || span.length < 0 || end > tailLength) {
    throw new Error(
      `Corrupt preview payload: ${label} span (${span.offset}+${span.length}) exceeds stream tail (${tailLength}).`,
    );
  }
  return new Uint8Array(buffer, tailOffset + span.offset, span.length);
}

/**
 * Unpack the `ZZMP` binary preview IPC envelope returned by `load_mod_preview`:
 * `[4B "ZZMP"][4B headerLen LE][UTF-8 MeshPreviewHeader JSON][raw meshopt streams...]`.
 *
 * Each mesh part receives zero-copy `Uint8Array` views directly into `buffer`,
 * avoiding base64 inflation, JSON string parsing, and `atob()` loops.
 */
export function parsePreviewBinary(buffer: ArrayBuffer): MeshPreview {
  if (buffer.byteLength < 8) {
    throw new Error("Preview payload is truncated (missing header).");
  }

  const head = new Uint8Array(buffer, 0, 4);
  if (
    head[0] !== MAGIC_Z ||
    head[1] !== MAGIC_Z ||
    head[2] !== MAGIC_M ||
    head[3] !== MAGIC_P
  ) {
    throw new Error("Preview payload has an invalid binary header.");
  }

  const view = new DataView(buffer);
  const headerLen = view.getUint32(4, true);
  const tailOffset = 8 + headerLen;
  if (tailOffset > buffer.byteLength) {
    throw new Error("Preview payload metadata length exceeds buffer size.");
  }

  const headerJson = utf8Decoder.decode(new Uint8Array(buffer, 8, headerLen));
  const header = JSON.parse(headerJson) as MeshPreviewHeader;
  const tailLength = buffer.byteLength - tailOffset;

  const parts: MeshPart[] = header.parts.map((part) => ({
    name: part.name,
    vertexCount: part.vertexCount,
    triangleCount: part.triangleCount,
    positions: sliceSpan(buffer, tailOffset, tailLength, part.positions, `${part.name}.positions`),
    normals: sliceSpan(buffer, tailOffset, tailLength, part.normals, `${part.name}.normals`),
    uvs: sliceSpan(buffer, tailOffset, tailLength, part.uvs, `${part.name}.uvs`),
    indices: sliceSpan(buffer, tailOffset, tailLength, part.indices, `${part.name}.indices`),
    indexFormat: part.indexFormat,
    texture: part.texture,
    normal: part.normal,
    lightMap: part.lightMap ?? null,
    materialMap: part.materialMap ?? null,
    recolor: part.recolor,
    opacity: part.opacity ?? null,
  }));

  return {
    modFolder: header.modFolder,
    importer: header.importer,
    parts,
    textures: header.textures,
    warnings: header.warnings,
    togglesApplied: header.togglesApplied,
    toggles: header.toggles,
  };
}
