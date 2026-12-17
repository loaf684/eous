import * as THREE from "three";
import { describe, expect, it } from "vitest";

import { createInkMaterial, INK_RENDER_ORDER } from "@/features/preview/ink";

interface OpaqueItem {
  label: string;
  kind: "part" | "ink";
  renderOrder: number;
  materialId: number;
}

/** Matches Three.js `WebGLRenderLists.painterSortStable` for same-group opaque meshes. */
function sortOpaque(items: OpaqueItem[]): OpaqueItem[] {
  return [...items].sort((a, b) => {
    if (a.renderOrder !== b.renderOrder) return a.renderOrder - b.renderOrder;
    return a.materialId - b.materialId;
  });
}

describe("ink outline render ordering and material initialization", () => {
  it("always draws every opaque surface part before every ink hull, even after toggle swaps allocate higher material IDs", () => {
    // Initial load: Part 0 -> Ink 0 -> Part 1 -> Ink 1 -> Part 2 -> Ink 2
    const initialPartMats = [
      new THREE.MeshStandardMaterial(),
      new THREE.MeshStandardMaterial(),
      new THREE.MeshStandardMaterial(),
    ];
    const inkMats = initialPartMats.map(() =>
      createInkMaterial({
        width: 800,
        height: 500,
        map: null,
        cutout: false,
        compressedAlpha: false,
        texelSize: [1 / 2048, 1 / 2048],
      }),
    );

    // Simulate a toggle swap: retained <Part> components allocate fresh
    // MeshStandardMaterials whose IDs are now strictly higher than the existing
    // <Ink> ShaderMaterials (which stay mounted across toggle rebuilds).
    const swappedPartMats = [
      new THREE.MeshStandardMaterial(),
      new THREE.MeshStandardMaterial(),
      new THREE.MeshStandardMaterial(),
    ];
    for (let i = 0; i < swappedPartMats.length; i += 1) {
      expect(swappedPartMats[i].id).toBeGreaterThan(inkMats[i].id);
    }

    const queue: OpaqueItem[] = [
      ...inkMats.map((m, i) => ({
        label: `ink-${i}`,
        kind: "ink" as const,
        renderOrder: INK_RENDER_ORDER,
        materialId: m.id,
      })),
      ...swappedPartMats.map((m, i) => ({
        label: `part-${i}`,
        kind: "part" as const,
        renderOrder: 0,
        materialId: m.id,
      })),
    ];

    const sorted = sortOpaque(queue);
    expect(sorted.slice(0, 3).every((item) => item.kind === "part")).toBe(true);
    expect(sorted.slice(3).every((item) => item.kind === "ink")).toBe(true);

    for (const m of [...initialPartMats, ...swappedPartMats, ...inkMats]) m.dispose();
  });

  it("initializes ink material depth state and uniforms on first frame", () => {
    const tex = new THREE.DataTexture(new Uint8Array([255, 255, 255, 255]), 1, 1);
    const mat = createInkMaterial({
      width: 1280,
      height: 720,
      map: tex,
      cutout: true,
      compressedAlpha: true,
      texelSize: [1 / 4096, 1 / 4096],
    });

    expect(INK_RENDER_ORDER).toBeGreaterThan(0);
    expect(mat.side).toBe(THREE.BackSide);
    expect(mat.transparent).toBe(false);
    expect(mat.depthFunc).toBe(THREE.LessDepth);
    expect(mat.depthWrite).toBe(true);
    expect((mat.uniforms.resolution.value as THREE.Vector2).toArray()).toEqual([1280, 720]);
    expect(mat.uniforms.map.value).toBe(tex);
    expect(mat.uniforms.hasMap.value).toBe(1);
    expect(mat.uniforms.cutout.value).toBe(1);
    expect(mat.uniforms.compressedAlpha.value).toBe(1);
    expect((mat.uniforms.texelSize.value as THREE.Vector2).toArray()).toEqual([
      1 / 4096,
      1 / 4096,
    ]);

    mat.dispose();
    tex.dispose();
  });
});
