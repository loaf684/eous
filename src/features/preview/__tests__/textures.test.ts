import * as THREE from "three";
import { describe, expect, it } from "vitest";

import {
  buildTextureFromBuffer,
  threeCompressedFormat,
} from "@/features/preview/textures";
import type { PreviewTexture } from "@/types/preview";

describe("GPU texture construction", () => {
  it("maps backend encodings to Three.js WebGL2 compressed formats", () => {
    expect(threeCompressedFormat("bc1")).toBe(THREE.RGBA_S3TC_DXT1_Format);
    expect(threeCompressedFormat("bc3")).toBe(THREE.RGBA_S3TC_DXT5_Format);
    expect(threeCompressedFormat("bc5")).toBe(THREE.RED_GREEN_RGTC2_Format);
    expect(threeCompressedFormat("bc7")).toBe(THREE.RGBA_BPTC_Format);
    expect(threeCompressedFormat("rgba")).toBeNull();
  });

  it("builds a single-mip BC7 CompressedTexture with LinearFilter so WebGL2 never renders black", () => {
    const view: PreviewTexture = {
      width: 4,
      height: 4,
      srgb: true,
      hasAlpha: false,
      encoding: "bc7",
      mipLevels: [{ width: 4, height: 4, byteLength: 16 }],
      rebuildNormalZ: false,
    };

    const tex = buildTextureFromBuffer(new ArrayBuffer(16), view, 16);
    expect(tex).toBeInstanceOf(THREE.CompressedTexture);
    const compressed = tex as THREE.CompressedTexture;
    expect(compressed.format).toBe(THREE.RGBA_BPTC_Format);
    expect(compressed.colorSpace).toBe(THREE.SRGBColorSpace);
    expect(compressed.minFilter).toBe(THREE.LinearFilter);
    expect(compressed.anisotropy).toBe(1);
    expect(compressed.generateMipmaps).toBe(false);
    expect(compressed.flipY).toBe(false);
    expect(compressed.mipmaps).toHaveLength(1);
  });

  it("builds a multi-mip BC5 normal CompressedTexture with trilinear filtering and linear color space", () => {
    const view: PreviewTexture = {
      width: 8,
      height: 8,
      srgb: false,
      hasAlpha: false,
      encoding: "bc5",
      mipLevels: [
        { width: 8, height: 8, byteLength: 64 },
        { width: 4, height: 4, byteLength: 16 },
        { width: 2, height: 2, byteLength: 16 },
        { width: 1, height: 1, byteLength: 16 },
      ],
      rebuildNormalZ: true,
    };

    const tex = buildTextureFromBuffer(new ArrayBuffer(112), view, 8);
    expect(tex).toBeInstanceOf(THREE.CompressedTexture);
    const compressed = tex as THREE.CompressedTexture;
    expect(compressed.format).toBe(THREE.RED_GREEN_RGTC2_Format);
    expect(compressed.colorSpace).toBe(THREE.NoColorSpace);
    expect(compressed.minFilter).toBe(THREE.LinearMipmapLinearFilter);
    expect(compressed.anisotropy).toBe(8);
    expect(compressed.mipmaps).toHaveLength(4);
    expect(compressed.mipmaps?.[0].data.byteLength).toBe(64);
    expect(compressed.mipmaps?.[3].data.byteLength).toBe(16);
  });

  it("falls back cleanly to DataTexture for RGBA payloads and rejects truncated buffers", () => {
    const rgbaView: PreviewTexture = {
      width: 2,
      height: 2,
      srgb: true,
      hasAlpha: true,
      encoding: "rgba",
      mipLevels: [],
      rebuildNormalZ: false,
    };

    const tex = buildTextureFromBuffer(new ArrayBuffer(16), rgbaView, 4);
    expect(tex).toBeInstanceOf(THREE.DataTexture);
    expect(tex?.generateMipmaps).toBe(true);
    expect(tex?.colorSpace).toBe(THREE.SRGBColorSpace);

    expect(buildTextureFromBuffer(new ArrayBuffer(8), rgbaView, 4)).toBeNull();
  });
});
