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
import { onTextureUploaded, releaseAllTextures, releaseUnusedTextures, textureFor } from "./textures";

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

/** A soft key that follows the viewer, kept weak so the environment leads. */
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

  return <directionalLight ref={light} intensity={0.3} />;
}

/**
 * The light the model is lit by: a bright white sky over a dim slate floor,
 * baked into a prefiltered environment map once per canvas.
 *
 * It is what the game gives a surface besides the sun - light from every
 * direction - and it is white, so a texel comes out the colour it was painted.
 * The rough reflection it leaves on the model is the only thing between the
 * renderer and the mod's own atlas; there is no lamp to catch at an angle.
 *
 * The intensity below is the master gain of the room: with it, a lit white
 * texel lands near 224 and pale skin near 243, and nothing in the model reaches
 * the ceiling (the whole frame tops out at 246 of 255).
 */
function StudioEnvironment() {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const invalidate = useThree((state) => state.invalidate);

  useEffect(() => {
    // PMREM sizes its cube from the source width (width / 4), so this has to be
    // a real equirect resolution, not the handful of texels a height-only
    // gradient strictly needs: at 32 px the whole environment bakes down to an
    // 8 px cube and the refiltered irradiance comes out near black.
    const width = 512;
    const height = 256;
    const data = new Uint16Array(width * height * 4);

    // Radiance by height: zenith to horizon to floor, smooth across the horizon
    // so the sky/ground edge cannot read as a band on a curved surface.
    const radiance = (v: number) => {
      if (v < 0.45) return 1.1 - (0.25 * v) / 0.45;
      if (v < 0.55) return 0.85 - ((v - 0.45) / 0.1) * 0.3;
      return 0.55 - ((v - 0.55) / 0.45) * 0.49;
    };

    for (let y = 0; y < height; y += 1) {
      const value = THREE.DataUtils.toHalfFloat(radiance((y + 0.5) / height));
      for (let x = 0; x < width; x += 1) {
        const o = (y * width + x) * 4;
        data[o] = value;
        data[o + 1] = value;
        data[o + 2] = value;
        data[o + 3] = THREE.DataUtils.toHalfFloat(1);
      }
    }

    const equirect = new THREE.DataTexture(data, width, height, THREE.RGBAFormat, THREE.HalfFloatType);
    equirect.colorSpace = THREE.LinearSRGBColorSpace;
    equirect.mapping = THREE.EquirectangularReflectionMapping;
    equirect.needsUpdate = true;

    const pmrem = new THREE.PMREMGenerator(gl);
    const target = pmrem.fromEquirectangular(equirect);
    scene.environment = target.texture;
    scene.environmentIntensity = 1.8;
    // The bake lands after the frame that drew the model, and a demand-driven
    // canvas does not draw again on its own.
    invalidate();

    equirect.dispose();
    pmrem.dispose();

    return () => {
      if (scene.environment === target.texture) scene.environment = null;
      scene.environmentIntensity = 1;
      target.dispose();
    };
  }, [gl, scene, invalidate]);

  return null;
}

/** Puts the camera in front of the character when the mod changes. */
function CameraRig({ frameKey, radius }: { frameKey: string; radius: number }) {
  const camera = useThree((state) => state.camera);
  const invalidate = useThree((state) => state.invalidate);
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
    // Same reason as the environment: the move happens outside a render, and
    // `controls.update()` only announces a change it made itself.
    invalidate();
  }, [camera, controls, frameKey, radius, invalidate]);

  return null;
}

/**
 * The colour maps arrive from Rust after the frame that drew their placeholders,
 * so this hands the canvas' own `invalidate` to the texture cache: without it a
 * demand-driven preview would keep the model untextured until the next orbit.
 */
function RedrawOnTextureUpload() {
  const invalidate = useThree((state) => state.invalidate);

  useEffect(() => {
    onTextureUploaded(invalidate);
    return () => onTextureUploaded(null);
  }, [invalidate]);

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
 * Lighting is a white studio environment - bright sky, dim floor - that reaches
 * the model from every direction, plus a weak key from the viewer's side for
 * shape: light comes from all round instead of from one lamp, so a surface has
 * form without a hard lit side, a dark far side or a highlight that can catch the
 * camera at the wrong angle. The environment is white and the material carries
 * the mod's own texel as its albedo, so what is drawn is the mod's colour under
 * the game's light; the neutral tone map rolls the very top off instead of
 * flattening pale skin.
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
        // A cool pool of light behind the character falling away at the edges, so
        // the silhouette reads without a flat black card. Deeper than the model's
        // own shading: the character carries the light, the backdrop stays under
        // it.
        "relative h-[560px] w-full border border-ink-700/90 bg-[radial-gradient(115%_85%_at_50%_38%,#1d242c_0%,#161c23_50%,#0d1017_100%)]",
        className,
      )}
    >
      <Canvas
        dpr={[1, 2]}
        // A still model needs no animation loop: drawing on demand keeps the
        // preview at zero CPU while it sits there, and orbit damping, part
        // toggles and texture loads each invalidate the frame they need.
        frameloop="demand"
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
          // Tuned with the environment and the key below for this material: a lit
          // white texel lands at 224, rolled off by the curve so white cloth keeps
          // its folds, and no pixel of the model reaches the ceiling.
          gl.toneMappingExposure = 1.2;
        }}
      >
        <CameraRig frameKey={frameKey} radius={radius} />
        <RedrawOnTextureUpload />

        {/* The environment lights the model from every direction and leaves a
            broad, dim reflection on it; the weak key adds the direction that
            tells a shape from a silhouette. Neither can outshine a texel. */}
        <StudioEnvironment />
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
