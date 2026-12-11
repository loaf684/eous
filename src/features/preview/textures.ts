import * as THREE from "three";

import { api } from "@/lib/api";
import type { PreviewTexture } from "@/types/preview";

/**
 * Uploaded colour maps, keyed by the Rust-side texture key.
 *
 * One mod can bind one atlas to many parts, and a toggle flip rebuilds the
 * preview with the same keys: without the cache the same pixels would be
 * uploaded once per part and once per rebuild. Entries the current preview no
 * longer uses are disposed on every commit, so the cache never outgrows the
 * model on screen.
 *
 * The pixels arrive as raw RGBA over the bridge and go straight to the GPU: no
 * base64 to inflate, no PNG for the webview to decode, and the loader's work -
 * full-resolution decode, box filter, mask repair - is what the shader samples.
 */
interface Entry {
  /** The payload this texture was built for; a rebuild replaces it. */
  view: PreviewTexture;
  texture: THREE.DataTexture;
}

const textures = new Map<string, Entry>();

/**
 * Asked for a frame once a map's pixels are up, because a canvas that draws on
 * demand is never redrawn for work that happens outside React: the bytes arrive
 * after the frame that drew the placeholder. The viewer owns the renderer's
 * store, so it registers the callback here.
 */
let uploaded: (() => void) | null = null;

export function onTextureUploaded(listener: (() => void) | null): void {
  uploaded = listener;
}

/** One transparent texel, standing in until a colour map's bytes arrive. */
const TRANSPARENT_TEXEL = new Uint8Array([0, 0, 0, 0]);
/**
 * A flat normal, standing in until a normal map's bytes arrive. A transparent
 * texel would decode to a zero-length normal and shade the whole part black.
 */
const FLAT_NORMAL_TEXEL = new Uint8Array([128, 128, 255, 255]);

export function textureFor(
  key: string,
  view: PreviewTexture,
  maxAnisotropy: number,
): THREE.Texture {
  const cached = textures.get(key);

  // The key names the atlas; the view is only its description. A toggle flip
  // rebuilds the preview and hands back fresh description objects for the very
  // same atlases, and comparing object identity there threw away a perfectly good
  // GPU texture, dropped the map to a transparent placeholder and re-fetched its
  // bytes: the model went black on every switch. Identity is the key plus the
  // shape and colour space it was uploaded with.
  if (
    cached &&
    cached.view.width === view.width &&
    cached.view.height === view.height &&
    cached.view.srgb === view.srgb &&
    cached.view.hasAlpha === view.hasAlpha
  ) {
    // Keep the newer description so later comparisons see the current payload.
    cached.view = view;
    return cached.texture;
  }

  cached?.texture.dispose();

  const texture = new THREE.DataTexture(
    view.srgb ? TRANSPARENT_TEXEL : FLAT_NORMAL_TEXEL,
    1,
    1,
    THREE.RGBAFormat,
    THREE.UnsignedByteType,
  );
  // The diffuse is the mod's colour as authored, in the space the file stores.
  // A normal map is data: decoding it as sRGB would bend every slope.
  texture.colorSpace = view.srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
  texture.anisotropy = maxAnisotropy;
  texture.generateMipmaps = true;
  texture.minFilter = THREE.LinearMipmapLinearFilter;
  // A DataTexture defaults to nearest magnification, which turns a 2K atlas read
  // at 2x into visible blocks; the game smooths the same texels.
  texture.magFilter = THREE.LinearFilter;
  // Game shaders sample with wrap addressing: hair, cloth and scales use UVs
  // that tile outside 0..1. Three's default clamp would smear the last texel
  // across those triangles, which reads as bright edge streaks.
  //
  // A data texture also already maps its first row to v = 0, which is the
  // top-left origin both D3D textures and 3DMigoto UVs use.
  texture.wrapS = THREE.RepeatWrapping;
  texture.wrapT = THREE.RepeatWrapping;

  const entry: Entry = { view, texture };
  textures.set(key, entry);
  void upload(key, view, entry);

  return texture;
}

async function upload(key: string, view: PreviewTexture, entry: Entry): Promise<void> {
  try {
    const buffer = await api.preview.bytes(key);
    // A rebuild of the same mod can replace the entry while the bytes are in
    // flight, and a late arrival must not paint the newer texture.
    if (textures.get(key) !== entry) return;

    const data = new Uint8Array(buffer);
    if (data.length !== view.width * view.height * 4) {
      // Sizes are prepared together with the payload, so a mismatch means the
      // two sides disagree about this map: leave the placeholder rather than
      // upload a texture whose rows do not line up.
      return;
    }

    entry.texture.image = { data, width: view.width, height: view.height };
    entry.texture.needsUpdate = true;
    uploaded?.();

    // Hand the pixels to the GPU and let the CPU copy go: three uploads once, and
    // a preview that reopens re-reads the bytes from the loader's cache. Keeping
    // the buffer here would hold several megabytes per map for the whole session.
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        const image = entry.texture.image as { data?: Uint8Array } | null;
        if (image) delete image.data;
      }),
    );
  } catch {
    // A map that fails to arrive stays transparent; the rest of the model is
    // already drawn and stays usable.
  }
}

/** Dispose every map the last commit stopped using. */
export function releaseUnusedTextures(used: Set<string>): void {
  for (const [key, entry] of textures) {
    if (used.has(key)) continue;
    entry.texture.dispose();
    textures.delete(key);
  }
}

/** Drop the whole cache; used when the viewer unmounts. */
export function releaseAllTextures(): void {
  for (const entry of textures.values()) entry.texture.dispose();
  textures.clear();
}
