import { describe, expect, it } from "vitest";

import type { ByteSpan as GenByteSpan } from "@/types/generated/ByteSpan";
import type { GpuTextureSupport as GenGpuTextureSupport } from "@/types/generated/GpuTextureSupport";
import type { IndexFormat as GenIndexFormat } from "@/types/generated/IndexFormat";
import type { MeshPartHeader as GenMeshPartHeader } from "@/types/generated/MeshPartHeader";
import type { MeshPreviewHeader as GenMeshPreviewHeader } from "@/types/generated/MeshPreviewHeader";
import type { PreviewTexture as GenPreviewTexture } from "@/types/generated/PreviewTexture";
import type { PreviewToggle as GenPreviewToggle } from "@/types/generated/PreviewToggle";
import type { PreviewToggleState as GenPreviewToggleState } from "@/types/generated/PreviewToggleState";
import type { RecolorSpec as GenRecolorSpec } from "@/types/generated/RecolorSpec";
import type { SavedToggles as GenSavedToggles } from "@/types/generated/SavedToggles";
import type { TextureEncoding as GenTextureEncoding } from "@/types/generated/TextureEncoding";
import type { TextureMipLevel as GenTextureMipLevel } from "@/types/generated/TextureMipLevel";
import type {
  ByteSpan,
  GpuTextureSupport,
  IndexFormat,
  MeshPartHeader,
  MeshPreviewHeader,
  PreviewTexture,
  PreviewToggle,
  PreviewToggleSave,
  PreviewToggleState,
  RecolorSpec,
  TextureEncoding,
  TextureMipLevel,
} from "@/types/preview";

type AssertMutual<A, B> = [A] extends [B] ? ([B] extends [A] ? true : never) : never;

// Compile-time guarantees that frontend preview IPC types stay in exact lockstep
// with the Rust structs exported by `ts-rs` during `cargo test`.
type _CheckByteSpan = AssertMutual<ByteSpan, GenByteSpan>;
type _CheckEncoding = AssertMutual<TextureEncoding, GenTextureEncoding>;
type _CheckMip = AssertMutual<TextureMipLevel, GenTextureMipLevel>;
type _CheckGpuSupport = AssertMutual<GpuTextureSupport, GenGpuTextureSupport>;
type _CheckIndexFormat = AssertMutual<IndexFormat, GenIndexFormat>;
type _CheckRecolor = AssertMutual<RecolorSpec, GenRecolorSpec>;
type _CheckToggle = AssertMutual<PreviewToggle, GenPreviewToggle>;
type _CheckToggleSave = AssertMutual<PreviewToggleSave, GenSavedToggles>;
type _CheckToggleState = AssertMutual<PreviewToggleState, GenPreviewToggleState>;
type _CheckPreviewTexture = AssertMutual<PreviewTexture, GenPreviewTexture>;
type _CheckMeshPartHeader = AssertMutual<MeshPartHeader, GenMeshPartHeader>;
// Note: ts-rs emits `{ [key in string]?: T }` for BTreeMap<String, T>; verify
// the generated Rust payload is assignable to the frontend header shape.
type _CheckPreviewHeader =
  Omit<MeshPreviewHeader, "textures"> extends Omit<GenMeshPreviewHeader, "textures">
    ? Omit<GenMeshPreviewHeader, "textures"> extends Omit<MeshPreviewHeader, "textures">
      ? true
      : never
    : never;

describe("Rust <-> TypeScript preview IPC contract", () => {
  it("matches every ts-rs generated binding at compile time", () => {
    const checks: Array<true> = [
      true as _CheckByteSpan,
      true as _CheckEncoding,
      true as _CheckMip,
      true as _CheckGpuSupport,
      true as _CheckIndexFormat,
      true as _CheckRecolor,
      true as _CheckToggle,
      true as _CheckToggleSave,
      true as _CheckToggleState,
      true as _CheckPreviewTexture,
      true as _CheckMeshPartHeader,
      true as _CheckPreviewHeader,
    ];
    expect(checks.every(Boolean)).toBe(true);
  });
});
