import { describe, expect, it } from "vitest";

import { cameraPoseFor, frameModel, orientationFor } from "@/features/preview/framing";
import { partRenderKey, partSignature } from "@/features/preview/part";
import type { MeshPart } from "@/types/preview";

function makePart(overrides: Partial<MeshPart> = {}): MeshPart {
  return {
    name: "Body",
    vertexCount: 3,
    triangleCount: 1,
    positions: new Uint8Array([1, 2, 3, 4, 5, 6]),
    normals: new Uint8Array([7, 8, 9]),
    uvs: new Uint8Array([10, 11]),
    indices: new Uint8Array([12, 13, 14]),
    indexFormat: "u16",
    texture: null,
    normal: null,
    lightMap: null,
    materialMap: null,
    recolor: null,
    ...overrides,
  };
}

describe("preview part signatures & framing", () => {
  it("produces stable signatures across identical binary streams and detects mutations", () => {
    const a = makePart();
    const b = makePart({ positions: new Uint8Array([1, 2, 3, 4, 5, 6]) });
    const c = makePart({ positions: new Uint8Array([1, 2, 3, 4, 5, 9]) });

    expect(partSignature(a)).toBe(partSignature(b));
    expect(partSignature(a)).not.toBe(partSignature(c));
  });

  it("changes partRenderKey when geometry changes at the same part name and index", () => {
    const a = makePart({ name: "b002 [602]", vertexCount: 6745, triangleCount: 9439 });
    const b = makePart({ name: "b002 [602]", vertexCount: 6560, triangleCount: 9253 });

    expect(partRenderKey(a, 4)).not.toBe(partRenderKey(b, 4));
  });

  it("frames upright models onto the studio floor and computes distinct camera presets", () => {
    const part = makePart();
    const positions = new Float32Array([
      -0.5, 0.0, 0.0,
       0.5, 0.0, 0.0,
       0.0, 1.8, 0.0,
    ]);

    const framing = frameModel([part], () => positions, "ZZMI");
    expect(framing.unitScale).toBeGreaterThan(0);
    expect(framing.worldHeight).toBeCloseTo(2.0, 2);

    const orientation = orientationFor(framing);
    expect(orientation.scale).toHaveLength(3);

    const front = cameraPoseFor("front", framing);
    const back = cameraPoseFor("back", framing);
    const face = cameraPoseFor("face", framing);

    // Front and back sit on opposite Z sides; face zooms closer and aims higher.
    expect(front.position[2]).toBeGreaterThan(0);
    expect(back.position[2]).toBeLessThan(0);
    expect(face.target[1]).toBeGreaterThan(front.target[1]);
  });
});
