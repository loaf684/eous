import * as THREE from "three";

import { api } from "@/lib/api";
import type { PreviewTexture } from "@/types/preview";

/**
 * Uploaded textures keyed by Rust texture key, with a small LRU retention pool
 * so flipping a variant toggle A → B → A reuses GPU textures instantaneously
 * without re-transferring 32–64 MiB over IPC.
 */
interface Entry {
  view: PreviewTexture;
  texture: THREE.DataTexture;
  lastUsed: number;
}

const textures = new Map<string, Entry>();
const MAX_RETAINED_UNUSED = 16;
let useClock = 0;

let uploaded: (() => void) | null = null;

export function onTextureUploaded(listener: (() => void) | null): void {
  uploaded = listener;
}

/** Warm neutral clay standing in for diffuse maps until bytes arrive (no black flash). */
const CLAY_PLACEHOLDER_TEXEL = new Uint8Array([201, 177, 154, 255]);
/** Flat tangent-space normal standing in for normal maps until bytes arrive. */
const FLAT_NORMAL_TEXEL = new Uint8Array([128, 128, 255, 255]);

export function textureFor(
  key: string,
  view: PreviewTexture,
  maxAnisotropy: number,
): THREE.Texture {
  const cached = textures.get(key);

  if (
    cached &&
    cached.view.width === view.width &&
    cached.view.height === view.height &&
    cached.view.srgb === view.srgb &&
    cached.view.hasAlpha === view.hasAlpha
  ) {
    cached.view = view;
    cached.lastUsed = ++useClock;
    return cached.texture;
  }

  cached?.texture.dispose();

  const texture = new THREE.DataTexture(
    view.srgb ? CLAY_PLACEHOLDER_TEXEL : FLAT_NORMAL_TEXEL,
    1,
    1,
    THREE.RGBAFormat,
    THREE.UnsignedByteType,
  );
  texture.colorSpace = view.srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
  texture.anisotropy = maxAnisotropy;
  texture.generateMipmaps = true;
  texture.minFilter = THREE.LinearMipmapLinearFilter;
  texture.magFilter = THREE.LinearFilter;
  texture.wrapS = THREE.RepeatWrapping;
  texture.wrapT = THREE.RepeatWrapping;

  const entry: Entry = { view, texture, lastUsed: ++useClock };
  textures.set(key, entry);
  void upload(key, view, entry);

  return texture;
}

async function upload(key: string, view: PreviewTexture, entry: Entry): Promise<void> {
  try {
    const buffer = await api.preview.bytes(key);
    if (textures.get(key) !== entry) return;

    const data = new Uint8Array(buffer);
    if (data.length !== view.width * view.height * 4) {
      return;
    }

    entry.texture.image = { data, width: view.width, height: view.height };
    // Release the CPU backing buffer deterministically right after Three.js
    // actually uploads `gl.texImage2D`, avoiding the rAF race when a part is
    // temporarily hidden.
    entry.texture.onUpdate = () => {
      const image = entry.texture.image as { data?: Uint8Array } | null;
      if (image?.data) {
        delete image.data;
      }
      entry.texture.onUpdate = () => {};
    };
    entry.texture.needsUpdate = true;
    uploaded?.();
  } catch {
    // Keep placeholder if bytes fail to arrive; the mesh stays usable.
  }
}

/**
 * Evict excess unused GPU textures LRU-style while keeping recent variants warm
 * so toggling A ↔ B stays instantaneous.
 */
export function releaseUnusedTextures(used: Set<string>): void {
  const unused: Array<[string, Entry]> = [];
  for (const [key, entry] of textures) {
    if (used.has(key)) {
      entry.lastUsed = ++useClock;
    } else {
      unused.push([key, entry]);
    }
  }
  if (unused.length <= MAX_RETAINED_UNUSED) return;

  unused.sort((a, b) => a[1].lastUsed - b[1].lastUsed);
  const toEvict = unused.length - MAX_RETAINED_UNUSED;
  for (let i = 0; i < toEvict; i += 1) {
    const [key, entry] = unused[i];
    entry.texture.dispose();
    textures.delete(key);
  }
}

/** Drop the whole GPU texture cache when the viewer unmounts. */
export function releaseAllTextures(): void {
  for (const entry of textures.values()) entry.texture.dispose();
  textures.clear();
}
