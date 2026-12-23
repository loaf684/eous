/** Types mirroring `src-tauri/src/mesh_loader/model.rs` and `src-tauri/src/texture/mod.rs`. */

/**
 * The index codec the backend encoded a part's `indices` with: the triangle
 * codec packs 16-bit indices, the sequence codec carries 32-bit ones.
 */
export type IndexFormat = "u16" | "u32";

/** Pixel format of bytes returned by `load_preview_texture_bytes`. */
export type TextureEncoding = "rgba" | "bc1" | "bc3" | "bc5" | "bc7";

/** One mip level inside a GPU-compressed texture byte payload. */
export interface TextureMipLevel {
  width: number;
  height: number;
  byteLength: number;
}

/** WebGL2 compressed texture capabilities probed once per session. */
export interface GpuTextureSupport {
  bc1: boolean;
  bc1Srgb: boolean;
  bc3: boolean;
  bc3Srgb: boolean;
  bc5: boolean;
  bc7: boolean;
  bc7Srgb: boolean;
  maxTextureSize: number;
}

/** Byte span inside the binary tail of a `ZZMP` preview payload. */
export interface ByteSpan {
  offset: number;
  length: number;
}

/** Wire JSON metadata for one mesh part inside a `ZZMP` binary preview envelope. */
export interface MeshPartHeader {
  name: string;
  vertexCount: number;
  triangleCount: number;
  positions: ByteSpan;
  normals: ByteSpan;
  uvs: ByteSpan;
  indices: ByteSpan;
  indexFormat: IndexFormat;
  texture: string | null;
  normal: string | null;
  lightMap: string | null;
  materialMap: string | null;
  recolor: RecolorSpec | null;
  opacity: number | null;
}

/** Wire JSON header carried at the front of a `ZZMP` binary preview envelope. */
export interface MeshPreviewHeader {
  modFolder: string;
  importer: string;
  parts: MeshPartHeader[];
  textures: Record<string, PreviewTexture>;
  warnings: string[];
  togglesApplied: boolean;
  toggles: PreviewToggle[];
}

export interface MeshPart {
  name: string;
  vertexCount: number;
  triangleCount: number;
  /**
   * Zero-copy view of a meshoptimizer-encoded stream of f32 xyz vertices,
   * decoded with `@/features/preview/meshopt`.
   */
  positions: Uint8Array;
  /** The same, for vertex normals. */
  normals: Uint8Array;
  /** The same, for f32 uv pairs; zero-length when the part has no UVs. */
  uvs: Uint8Array;
  /** Zero-copy view of a meshoptimizer-encoded index stream, read with `indexFormat`. */
  indices: Uint8Array;
  /** Which index codec encoded `indices`. */
  indexFormat: IndexFormat;
  /**
   * Key into `MeshPreview.textures` for the colour map this part is painted
   * with, when the mod ships one. Parts that bind one file share its entry.
   */
  texture: string | null;
  /**
   * Key into `MeshPreview.textures` for the mod's normal map for this part,
   * when it ships one that clearly belongs to it. The viewer hands it to the
   * material so the surface keeps the relief the game shows.
   */
  normal: string | null;
  /** Key into `MeshPreview.textures` for the linear LightMap (AO / specular mask). */
  lightMap: string | null;
  /** Key into `MeshPreview.textures` for the linear MaterialMap (metalness / gloss). */
  materialMap: string | null;
  /**
   * The mod's own recolour pass over that colour map (`StudioSliders/
   * recolor.hlsl` of a Modding Studio mod), when it runs one. The viewer applies
   * the same transform, so the part shows the colour the mod means it to.
   */
  recolor: RecolorSpec | null;
  /**
   * Draw opacity below 1 when the mod draws this part through the TTLib
   * transparency API (Dracaene's see-through dress), `null` for opaque.
   */
  opacity: number | null;
}

/** One Modding Studio recolour pass, as the mod's constants declare it. */
export interface RecolorSpec {
  /** 0 hue/saturation/lightness, 1 luminance × tint, 2 shadow→tint→highlight. */
  mode: number;
  hue: number;
  saturation: number;
  lightness: number;
  /** Blend between the source texel and the transformed one. */
  strength: number;
  contrast: number;
  shadow: [number, number, number];
  highlight: [number, number, number];
}

/** One prepared colour or data map, shared by every part that binds it. */
export interface PreviewTexture {
  /** Size of the base mip, which the viewer uploads as one GPU texture. */
  width: number;
  height: number;
  /**
   * True for a colour map, which is stored in sRGB and must be decoded to
   * linear before shading. Normal maps are data already in linear space.
   */
  srgb: boolean;
  /** True when the map has a non-opaque alpha channel (cutout hair/cloth). */
  hasAlpha: boolean;
  /** Encoding of bytes returned by `load_preview_texture_bytes`. */
  encoding: TextureEncoding;
  /** Per-mip layout when `encoding !== "rgba"`; empty for raw RGBA. */
  mipLevels: TextureMipLevel[];
  /**
   * True when a compressed normal map lacks a blue channel (BC5 or flat-B)
   * and the preview fragment shader reconstructs `Z` on the GPU.
   */
  rebuildNormalZ: boolean;
}

export type ShadingMode = "studio" | "anime" | "flat";
export type StageBackdrop = "dark" | "neutral" | "light";
export type CameraPreset = "front" | "back" | "left" | "right" | "face";

export interface MeshPreview {
  modFolder: string;
  /** Importer id of the active game profile (`ZZMI`, `GIMI`, `SRMI`, `WWMI`, `EFMI`, `HIMI`). */
  importer?: string;
  parts: MeshPart[];
  /** Every colour/normal map the parts point at, keyed by `MeshPart.texture` / `normal`. */
  textures: Record<string, PreviewTexture>;
  warnings: string[];
  /** True when alternative variants were hidden from the saved toggle state. */
  togglesApplied: boolean;
  /** Mod toggles the viewer may change; only ones proven to alter the mesh. */
  toggles: PreviewToggle[];
}

/** One `$variable` that gates a binding, with the values the INI gives it. */
export interface PreviewToggle {
  /** Lower-cased variable name without the `$`. */
  name: string;
  /** Display label derived from the variable name. */
  label: string;
  /** Value the preview is currently rendered with. */
  value: string;
  /** Known numeric values, sorted; always at least two entries. */
  options: string[];
}

/**
 * What saving the preview choices wrote. `missing` are toggles this mod does
 * not declare (or whose value is not numeric); `ambiguous` are declared by more
 * than one INI, so the loader namespace cannot be decided without guessing.
 */
export interface PreviewToggleSave {
  /** d3dx_user.ini (or 3DUser.ini) that was written. */
  file: string;
  /** Backup kept on the first write of a session. */
  backup: string | null;
  written: string[];
  missing: string[];
  ambiguous: string[];
  /**
   * True when the game was running at save time. Eous then watches
   * `d3dx_user.ini` and re-applies only its own keys after 3DMigoto rewrites
   * the file, bounded so it cannot fight the game.
   */
  gameRunning: boolean;
}

/**
 * One status from the backend watcher that keeps saved toggle values in
 * `d3dx_user.ini` while the game runs. `applied` means a rewrite was repaired,
 * `bound` means the watcher stopped after the re-application limit, `locked`
 * means the file could not be written, and `done` means the game exited with
 * the values in place.
 */
export interface PreviewToggleSync {
  /** d3dx_user.ini (or 3DUser.ini) the watcher is looking after. */
  file: string;
  state: "applied" | "bound" | "locked" | "done";
  /** How many times the watcher has re-applied the saved values. */
  reapplications: number;
  /** Human-readable explanation, used as the status tooltip. */
  message: string;
}

/**
 * The toggle values the app remembers for one mod. `values` are keyed by the
 * lower-cased variable name; `dropped` names values forgotten because the mod
 * no longer declares them, and `migrated` names values adopted from the game's
 * own `d3dx_user.ini` because they predate this store.
 */
export interface PreviewToggleState {
  values: Array<{ name: string; value: string }>;
  dropped: string[];
  migrated: string[];
  /** The store file the values live in. */
  file: string;
}
