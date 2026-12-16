import { useEffect, useState } from "react";
import * as THREE from "three";

import { api } from "@/lib/api";
import type { PreviewTexture, TextureEncoding } from "@/types/preview";

/**
 * Uploaded GPU textures keyed by Rust texture key, with a small LRU retention
 * pool so flipping a variant toggle A → B → A reuses GPU textures instantly
 * without re-transferring bytes over IPC.
 */
interface Entry {
  view: PreviewTexture;
  texture: THREE.Texture | null;
  inFlight: boolean;
  lastUsed: number;
  listeners: Set<() => void>;
}

const textures = new Map<string, Entry>();
const MAX_RETAINED_UNUSED = 16;
let useClock = 0;

let uploaded: (() => void) | null = null;

export function onTextureUploaded(listener: (() => void) | null): void {
  uploaded = listener;
}

/** Shared 1x1 warm neutral clay placeholder until diffuse bytes arrive (no black flash). */
let clayPlaceholder: THREE.DataTexture | null = null;
/** Shared 1x1 flat tangent-space normal placeholder until normal bytes arrive. */
let flatNormalPlaceholder: THREE.DataTexture | null = null;

function placeholderFor(srgb: boolean): THREE.DataTexture {
  if (srgb) {
    if (!clayPlaceholder) {
      clayPlaceholder = new THREE.DataTexture(
        new Uint8Array([201, 177, 154, 255]),
        1,
        1,
        THREE.RGBAFormat,
        THREE.UnsignedByteType,
      );
      clayPlaceholder.colorSpace = THREE.SRGBColorSpace;
      clayPlaceholder.needsUpdate = true;
    }
    return clayPlaceholder;
  }
  if (!flatNormalPlaceholder) {
    flatNormalPlaceholder = new THREE.DataTexture(
      new Uint8Array([128, 128, 255, 255]),
      1,
      1,
      THREE.RGBAFormat,
      THREE.UnsignedByteType,
    );
    flatNormalPlaceholder.colorSpace = THREE.NoColorSpace;
    flatNormalPlaceholder.needsUpdate = true;
  }
  return flatNormalPlaceholder;
}

/** Map a backend GPU-compressed encoding to Three.js's WebGL2 pixel format constant. */
export function threeCompressedFormat(
  encoding: TextureEncoding,
): THREE.CompressedPixelFormat | null {
  switch (encoding) {
    case "bc1":
      return THREE.RGBA_S3TC_DXT1_Format;
    case "bc3":
      return THREE.RGBA_S3TC_DXT5_Format;
    case "bc5":
      return THREE.RED_GREEN_RGTC2_Format;
    case "bc7":
      return THREE.RGBA_BPTC_Format;
    default:
      return null;
  }
}

const EMPTY_BYTES = new Uint8Array(0);

/**
 * Construct a ready-to-upload `THREE.CompressedTexture` (for BC1/BC3/BC5/BC7
 * GPU-native DDS payloads) or `THREE.DataTexture` (for CPU RGBA fallback) from
 * the raw `ArrayBuffer` returned by `load_preview_texture_bytes`.
 */
export function buildTextureFromBuffer(
  buffer: ArrayBuffer,
  view: PreviewTexture,
  maxAnisotropy: number,
): THREE.Texture | null {
  const compressedFormat = threeCompressedFormat(view.encoding);
  if (compressedFormat !== null) {
    if (view.mipLevels.length === 0) return null;

    const mipmaps: THREE.CompressedTextureMipmap[] = [];
    let offset = 0;
    for (const level of view.mipLevels) {
      if (offset + level.byteLength > buffer.byteLength) {
        return null;
      }
      mipmaps.push({
        data: new Uint8Array(buffer, offset, level.byteLength),
        width: level.width,
        height: level.height,
      });
      offset += level.byteLength;
    }

    const texture = new THREE.CompressedTexture(
      mipmaps,
      view.width,
      view.height,
      compressedFormat,
    );
    texture.colorSpace = view.srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
    texture.flipY = false;
    texture.generateMipmaps = false;
    texture.magFilter = THREE.LinearFilter;
    // WebGL2 treats single-mip compressed textures with mipmap minFilter as
    // incomplete (renders black); only enable trilinear + anisotropy when the
    // DDS actually ships an embedded mip chain.
    if (mipmaps.length > 1) {
      texture.minFilter = THREE.LinearMipmapLinearFilter;
      texture.anisotropy = maxAnisotropy;
    } else {
      texture.minFilter = THREE.LinearFilter;
      texture.anisotropy = 1;
    }
    texture.wrapS = THREE.RepeatWrapping;
    texture.wrapT = THREE.RepeatWrapping;
    texture.onUpdate = () => {
      // Release JS heap references to the compressed ArrayBuffer immediately
      // after `compressedTexSubImage2D` uploads every mip level to VRAM.
      for (const mip of texture.mipmaps ?? []) {
        mip.data = EMPTY_BYTES;
      }
      texture.onUpdate = () => {};
    };
    texture.needsUpdate = true;
    return texture;
  }

  const data = new Uint8Array(buffer);
  if (data.byteLength !== view.width * view.height * 4) {
    return null;
  }

  const texture = new THREE.DataTexture(
    data,
    view.width,
    view.height,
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
  texture.onUpdate = () => {
    const image = texture.image as { data?: Uint8Array } | null;
    if (image?.data) {
      delete image.data;
    }
    texture.onUpdate = () => {};
  };
  texture.needsUpdate = true;
  return texture;
}

function sameView(a: PreviewTexture, b: PreviewTexture): boolean {
  return (
    a.width === b.width &&
    a.height === b.height &&
    a.srgb === b.srgb &&
    a.hasAlpha === b.hasAlpha &&
    a.encoding === b.encoding &&
    a.mipLevels.length === b.mipLevels.length
  );
}

function ensureEntry(
  key: string,
  view: PreviewTexture,
  maxAnisotropy: number,
): Entry {
  const existing = textures.get(key);
  if (existing && sameView(existing.view, view)) {
    existing.view = view;
    existing.lastUsed = ++useClock;
    return existing;
  }

  existing?.texture?.dispose();

  const entry: Entry = {
    view,
    texture: null,
    inFlight: true,
    lastUsed: ++useClock,
    listeners: existing?.listeners ?? new Set(),
  };
  textures.set(key, entry);
  void upload(key, view, maxAnisotropy, entry);
  return entry;
}

async function upload(
  key: string,
  view: PreviewTexture,
  maxAnisotropy: number,
  entry: Entry,
): Promise<void> {
  try {
    const buffer = await api.preview.bytes(key);
    if (textures.get(key) !== entry) return;

    const built = buildTextureFromBuffer(buffer, view, maxAnisotropy);
    entry.inFlight = false;
    if (!built) return;

    entry.texture = built;
    for (const listener of entry.listeners) {
      listener();
    }
    uploaded?.();
  } catch {
    entry.inFlight = false;
    // Keep shared placeholder if bytes fail to arrive; the mesh stays usable.
  }
}

/**
 * Subscribe a mesh part to one texture key. Returns a shared 1x1 placeholder
 * immediately so materials never toggle `USE_MAP`/`USE_NORMALMAP` or allocate
 * immutable `texStorage2D` prematurely, then swaps to the final
 * `CompressedTexture` or `DataTexture` the moment bytes arrive.
 */
export function usePreviewTexture(
  key: string | null,
  view: PreviewTexture | null,
  maxAnisotropy: number,
): THREE.Texture | null {
  const [, setVersion] = useState(0);

  const entry = key && view ? ensureEntry(key, view, maxAnisotropy) : null;

  useEffect(() => {
    if (!entry) return;
    const notify = () => setVersion((v) => v + 1);
    entry.listeners.add(notify);
    // Catch an upload that completed between render and effect commit.
    if (entry.texture) {
      notify();
    }
    return () => {
      entry.listeners.delete(notify);
    };
  }, [entry]);

  if (!key || !view || !entry) return null;
  return entry.texture ?? placeholderFor(view.srgb);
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
    entry.texture?.dispose();
    textures.delete(key);
  }
}

/** Drop the whole GPU texture cache when the viewer unmounts. */
export function releaseAllTextures(): void {
  for (const entry of textures.values()) entry.texture?.dispose();
  textures.clear();
}
