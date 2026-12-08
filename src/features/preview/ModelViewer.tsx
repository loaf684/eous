import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { OrbitControls } from "@react-three/drei";
import * as THREE from "three";

import { cn } from "@/lib/cn";
import type { MeshPart, PreviewTexture } from "@/types/preview";
import {
  CAMERA_FOV,
  FAR_DEPTH_RATIO,
  MIN_ORBIT_RATIO,
  NEAR_DEPTH_RATIO,
  frameModel,
  orientationFor,
  zoomOutLimit,
  type Framing,
} from "./framing";
import { Ink } from "./ink";
import { buildGeometry, buildMaterial, partPositions } from "./part";
import { releaseAllTextures, releaseUnusedTextures, textureFor } from "./textures";

/**
 * A value built once per mod rather than once per rebuild: a toggle flip
 * rebuilds the geometry with the same mod, and re-framing there would throw away
 * the orbit the user set up.
 */
function usePerMod<T>(key: string, build: () => T): T {
  const cache = useRef<{ key: string; value: T } | null>(null);
  if (cache.current === null || cache.current.key !== key) {
    cache.current = { key, value: build() };
  }
  return cache.current.value;
}

/** The stage's height in CSS pixels, tracked through docking and resizing. */
function useStageHeight(ref: RefObject<HTMLDivElement | null>): number {
  const [height, setHeight] = useState(0);

  useEffect(() => {
    const node = ref.current;
    if (!node) return;

    setHeight(node.clientHeight);
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry) setHeight(entry.contentRect.height);
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, [ref]);

  return height;
}

/** A soft key that follows the viewer, kept weak so the sky/ground pair leads. */
function SoftKey() {
  const light = useRef<THREE.DirectionalLight>(null);
  const camera = useThree((state) => state.camera);

  useFrame(() => {
    const target = light.current;
    if (!target) return;
    // Up and to the viewer's left, at half the camera distance: a large softbox
    // rather than a hard lamp, and always on the side being looked at.
    target.position
      .copy(camera.position)
      .multiplyScalar(0.5)
      .add(new THREE.Vector3(0, camera.position.length() * 0.35, 0));
  });

  return <directionalLight ref={light} intensity={0.45} />;
}

/** Puts the camera in front of the character when the mod changes. */
function CameraRig({ frameKey, radius }: { frameKey: string; radius: number }) {
  const camera = useThree((state) => state.camera);
  const controls = useThree((state) => state.controls) as
    | { target: THREE.Vector3; update: () => void }
    | null;

  useEffect(() => {
    camera.position.set(0, radius * 0.12, radius * 3.0);
    camera.near = Math.max(radius * NEAR_DEPTH_RATIO, 0.001);
    camera.far = Math.max(radius * FAR_DEPTH_RATIO, 10);
    camera.updateProjectionMatrix();
    controls?.target.set(0, 0, 0);
    controls?.update();
  }, [camera, controls, frameKey, radius]);

  return null;
}

interface PartProps {
  part: MeshPart;
  texture: PreviewTexture | null;
  normal: PreviewTexture | null;
  visible: boolean;
  wireframe: boolean;
  ink: boolean;
}

/** One draw range: its geometry, its material, and its ink shell. */
function Part({ part, texture, normal, visible, wireframe, ink }: PartProps) {
  const maxAnisotropy = useThree((state) => state.gl.capabilities.getMaxAnisotropy());
  const hasUvs = part.uvs.length > 0;

  const geometry = useMemo(() => buildGeometry(part), [part]);
  useEffect(() => () => geometry.dispose(), [geometry]);

  // Shared across parts and rebuilds; the viewer releases what a commit stopped
  // using, so nothing here may dispose it.
  const map = useMemo(
    () => (texture && hasUvs ? textureFor(part.texture ?? "", texture, maxAnisotropy) : null),
    [part.texture, texture, hasUvs, maxAnisotropy],
  );
  const normalMap = useMemo(
    () => (normal && part.normal ? textureFor(part.normal, normal, maxAnisotropy) : null),
    [part.normal, normal, maxAnisotropy],
  );

  const cutout = map !== null && (texture?.hasAlpha ?? false);

  const material = useMemo(
    () => buildMaterial(part, { map, normalMap, cutout, wireframe }),
    [part, map, normalMap, cutout, wireframe],
  );
  useEffect(() => () => material.dispose(), [material]);

  return (
    <mesh geometry={geometry} material={material} visible={visible}>
      {ink ? <Ink geometry={geometry} visible={visible} map={map} cutout={cutout} /> : null}
    </mesh>
  );
}

export interface ModelViewerProps {
  parts: MeshPart[];
  /** The colour maps the parts point at, keyed by `MeshPart.texture`. */
  textures: Record<string, PreviewTexture>;
  hiddenParts: string[];
  wireframe: boolean;
  outline: boolean;
  /** Identity of the mod being shown. */
  frameKey: string;
  className?: string;
}

/**
 * The 3D preview.
 *
 * Lighting is a soft sky/ground pair plus a low ambient fill: light comes from
 * above all round instead of from one studio key, which gives a surface its form
 * without a hard lit side, a dark far side or a highlight that can catch the
 * camera at the wrong angle. The lights are white and add up to about two, which
 * reads like the game; the neutral tone map rolls the very top off instead of
 * flattening pale skin, and the material is diffuse-only, so no highlight
 * outshines the texels.
 */
export function ModelViewer({
  parts,
  textures,
  hiddenParts,
  wireframe,
  outline,
  frameKey,
  className,
}: ModelViewerProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const stageHeight = useStageHeight(containerRef);

  const framing: Framing = usePerMod(frameKey, () => frameModel(parts, partPositions));
  const { bounds, upAxis } = framing;
  const { center, radius, size } = bounds;
  const modelHeight = upAxis === "y" ? size.y : size.z;

  const orientation = useMemo(() => orientationFor(upAxis, center), [upAxis, center]);
  const zoomLimit = useMemo(
    () => zoomOutLimit(radius, modelHeight, stageHeight),
    [radius, modelHeight, stageHeight],
  );

  // The ink is a filled back-face shell and Wire draws edges only: it would hide
  // the gaps the wireframe exists to show.
  const ink = outline && !wireframe;

  // Whatever this build does not point at any more goes back to the GPU driver.
  useEffect(() => {
    const used = new Set<string>();
    for (const part of parts) {
      if (part.texture) used.add(part.texture);
      if (part.normal) used.add(part.normal);
    }
    releaseUnusedTextures(used);
  });

  useEffect(() => () => releaseAllTextures(), []);

  return (
    <div
      ref={containerRef}
      className={cn(
        // Studio backdrop: a cool pool of light behind the character falling away
        // at the edges, so the silhouette reads without a flat black card.
        "relative h-[560px] w-full border border-ink-700/90 bg-[radial-gradient(120%_90%_at_50%_35%,#39434f_0%,#232b36_45%,#12161d_100%)]",
        className,
      )}
    >
      <Canvas
        dpr={[1, 2]}
        // Transparent so the CSS studio gradient behind the canvas shows through.
        gl={{ antialias: true, alpha: true }}
        camera={{
          position: [0, radius * 0.12, radius * 3.0],
          fov: CAMERA_FOV,
          near: Math.max(radius * NEAR_DEPTH_RATIO, 0.001),
          far: Math.max(radius * FAR_DEPTH_RATIO, 10),
        }}
        onCreated={({ gl }) => {
          gl.outputColorSpace = THREE.SRGBColorSpace;
          // Neutral keeps the midtones where the texels put them and only rolls
          // the very top off; ACES darkened every pale surface, which read as a
          // grey model next to the game.
          gl.toneMapping = THREE.NeutralToneMapping;
          // Tuned for this rig: a lit white texel lands near 240, rolled off by
          // the curve so white cloth keeps its folds instead of clipping.
          gl.toneMappingExposure = 1.2;
        }}
      >
        <CameraRig frameKey={frameKey} radius={radius} />

        {/* Sky above, floor below, a low ambient fill, and a weak key from the
            viewer's side so the visible half reads with form. Diffuse only: no
            part of the model can catch a reflection at any angle. */}
        <hemisphereLight args={["#ffffff", "#7c828c", 1.5]} />
        <ambientLight intensity={0.15} />
        <SoftKey />

        {/* World = T · R · S · local; the translation puts the rotated, mirrored
            centre on the origin so orbiting stays centred on the character. */}
        <group
          position={orientation.position}
          rotation={orientation.rotation}
          scale={orientation.scale}
        >
          {parts.map((part, index) => (
            <Part
              key={`${part.name}-${index}`}
              part={part}
              texture={part.texture ? textures[part.texture] ?? null : null}
              normal={part.normal ? textures[part.normal] ?? null : null}
              visible={!hiddenParts.includes(part.name)}
              wireframe={wireframe}
              ink={ink}
            />
          ))}
        </group>

        <OrbitControls
          makeDefault
          enableDamping
          dampingFactor={0.08}
          target={[0, 0, 0]}
          minDistance={radius * MIN_ORBIT_RATIO}
          maxDistance={zoomLimit}
        />
      </Canvas>
    </div>
  );
}
