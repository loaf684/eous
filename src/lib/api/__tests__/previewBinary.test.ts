import { describe, expect, it } from "vitest";

import { parsePreviewBinary } from "@/lib/api/previewBinary";
import type { MeshPreviewHeader } from "@/types/preview";

function buildEnvelope(header: MeshPreviewHeader, tail: Uint8Array): ArrayBuffer {
  const headerBytes = new TextEncoder().encode(JSON.stringify(header));
  const total = 8 + headerBytes.byteLength + tail.byteLength;
  const buf = new ArrayBuffer(total);
  const out = new Uint8Array(buf);
  out.set([0x5a, 0x5a, 0x4d, 0x50], 0); // "ZZMP"
  new DataView(buf).setUint32(4, headerBytes.byteLength, true);
  out.set(headerBytes, 8);
  out.set(tail, 8 + headerBytes.byteLength);
  return buf;
}

describe("parsePreviewBinary", () => {
  it("unpacks header metadata and zero-copy Uint8Array part streams", () => {
    const tail = new Uint8Array([1, 2, 3, 4, 10, 20, 30, 40, 50, 99]);
    const header: MeshPreviewHeader = {
      modFolder: "Lindverne Lunabelle 1.0",
      importer: "ZZMI",
      parts: [
        {
          name: "Body",
          vertexCount: 3,
          triangleCount: 1,
          positions: { offset: 0, length: 4 },
          normals: { offset: 4, length: 2 },
          uvs: { offset: 6, length: 2 },
          indices: { offset: 8, length: 2 },
          indexFormat: "u16",
          texture: "tex_body",
          normal: "tex_norm",
          lightMap: "tex_light",
          materialMap: null,
          recolor: null,
          opacity: 0.8,
        },
        {
          name: "NoUvPart",
          vertexCount: 3,
          triangleCount: 1,
          positions: { offset: 0, length: 4 },
          normals: { offset: 4, length: 2 },
          uvs: { offset: 0, length: 0 },
          indices: { offset: 8, length: 2 },
          indexFormat: "u32",
          texture: null,
          normal: null,
          lightMap: null,
          materialMap: null,
          recolor: null,
          opacity: null,
        },
      ],
      textures: {
        tex_body: {
          width: 4096,
          height: 2048,
          srgb: true,
          hasAlpha: false,
          encoding: "bc7",
          mipLevels: [{ width: 4096, height: 2048, byteLength: 8_388_608 }],
          rebuildNormalZ: false,
        },
        tex_norm: {
          width: 2048,
          height: 1024,
          srgb: false,
          hasAlpha: false,
          encoding: "bc5",
          mipLevels: [{ width: 2048, height: 1024, byteLength: 2_097_152 }],
          rebuildNormalZ: true,
        },
      },
      warnings: [],
      togglesApplied: true,
      toggles: [{ name: "skirt", label: "Skirt", value: "0", options: ["0", "1"] }],
    };

    const envelope = buildEnvelope(header, tail);
    const parsed = parsePreviewBinary(envelope);

    expect(parsed.modFolder).toBe("Lindverne Lunabelle 1.0");
    expect(parsed.importer).toBe("ZZMI");
    expect(parsed.parts).toHaveLength(2);

    const body = parsed.parts[0];
    expect(Array.from(body.positions)).toEqual([1, 2, 3, 4]);
    expect(Array.from(body.normals)).toEqual([10, 20]);
    expect(Array.from(body.uvs)).toEqual([30, 40]);
    expect(Array.from(body.indices)).toEqual([50, 99]);
    // Zero-copy view shares the backing ArrayBuffer directly.
    expect(body.positions.buffer).toBe(envelope);
    expect(body.lightMap).toBe("tex_light");
    expect(body.materialMap).toBeNull();
    expect(body.opacity).toBe(0.8);
    expect(parsed.parts[1].opacity).toBeNull();

    expect(parsed.parts[1].uvs.byteLength).toBe(0);
    expect(parsed.textures.tex_body.encoding).toBe("bc7");
    expect(parsed.textures.tex_norm.rebuildNormalZ).toBe(true);
  });

  it("rejects invalid magic bytes and truncated payloads", () => {
    expect(() => parsePreviewBinary(new ArrayBuffer(4))).toThrow(/truncated/i);

    const badMagic = new Uint8Array([0x00, 0x01, 0x02, 0x03, 0, 0, 0, 0]).buffer;
    expect(() => parsePreviewBinary(badMagic)).toThrow(/invalid binary header/i);
  });

  it("rejects out-of-bounds stream spans", () => {
    const header: MeshPreviewHeader = {
      modFolder: "BadSpan",
      importer: "ZZMI",
      parts: [
        {
          name: "Broken",
          vertexCount: 3,
          triangleCount: 1,
          positions: { offset: 0, length: 999 },
          normals: { offset: 0, length: 0 },
          uvs: { offset: 0, length: 0 },
          indices: { offset: 0, length: 0 },
          indexFormat: "u16",
          texture: null,
          normal: null,
          lightMap: null,
          materialMap: null,
          recolor: null,
          opacity: null,
        },
      ],
      textures: {},
      warnings: [],
      togglesApplied: false,
      toggles: [],
    };

    expect(() => parsePreviewBinary(buildEnvelope(header, new Uint8Array(8)))).toThrow(
      /exceeds stream tail/i,
    );
  });
});
