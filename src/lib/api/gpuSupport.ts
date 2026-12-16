import type { GpuTextureSupport } from "@/types/preview";

const NO_GPU_SUPPORT: GpuTextureSupport = {
  bc1: false,
  bc1Srgb: false,
  bc3: false,
  bc3Srgb: false,
  bc5: false,
  bc7: false,
  bc7Srgb: false,
  maxTextureSize: 4096,
};

let cachedSupport: GpuTextureSupport | null = null;

/**
 * Probe the WebView2 WebGL2 context once per session for native BCn compressed
 * texture extensions (S3TC, RGTC, BPTC) and `MAX_TEXTURE_SIZE`.
 *
 * Keeps zero dependency on Three.js so it can run from the API/store layer
 * without pulling the 3D bundle into startup.
 */
export function probeGpuTextureSupport(): GpuTextureSupport {
  if (cachedSupport) return cachedSupport;
  if (typeof document === "undefined") return NO_GPU_SUPPORT;

  try {
    const canvas = document.createElement("canvas");
    canvas.width = 1;
    canvas.height = 1;
    const gl = canvas.getContext("webgl2", {
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: false,
    });
    if (!gl) {
      cachedSupport = NO_GPU_SUPPORT;
      return cachedSupport;
    }

    const s3tc = Boolean(gl.getExtension("WEBGL_compressed_texture_s3tc"));
    const s3tcSrgb = Boolean(gl.getExtension("WEBGL_compressed_texture_s3tc_srgb"));
    const rgtc = Boolean(gl.getExtension("EXT_texture_compression_rgtc"));
    const bptc = Boolean(gl.getExtension("EXT_texture_compression_bptc"));
    const maxSize = Number(gl.getParameter(gl.MAX_TEXTURE_SIZE)) || 4096;

    // Immediately release the probe context so it never counts against WebGL context limits.
    gl.getExtension("WEBGL_lose_context")?.loseContext();

    cachedSupport = {
      bc1: s3tc,
      bc1Srgb: s3tcSrgb,
      bc3: s3tc,
      bc3Srgb: s3tcSrgb,
      bc5: rgtc,
      bc7: bptc,
      bc7Srgb: bptc,
      maxTextureSize: maxSize,
    };
    return cachedSupport;
  } catch {
    cachedSupport = NO_GPU_SUPPORT;
    return cachedSupport;
  }
}
