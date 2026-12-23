import {
  Component,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentRef,
  type MutableRefObject,
  type ReactNode,
} from "react";
import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { ContactShadows, OrbitControls } from "@react-three/drei";
import * as THREE from "three";

type OrbitControlsImpl = ComponentRef<typeof OrbitControls>;

import { cn } from "@/lib/cn";
import type {
  CameraPreset,
  MeshPart,
  PreviewTexture,
  ShadingMode,
  StageBackdrop,
} from "@/types/preview";
import {
  CAMERA_FOV,
  MAX_ORBIT_DISTANCE,
  MIN_ORBIT_DISTANCE,
  cameraPoseFor,
  frameModel,
  orientationFor,
  type Framing,
} from "./framing";
import { Ink } from "./ink";
import { buildGeometry, buildMaterial, partPositions, partRenderKey } from "./part";
import { updateMaterialAuxMaps, updateMaterialShadingMode } from "./recolor";
import {
  onTextureUploaded,
  releaseAllTextures,
  releaseUnusedTextures,
  usePreviewTexture,
} from "./textures";

function usePerMod<T>(key: string, build: () => T): T {
  const cache = useRef<{ key: string; value: T } | null>(null);
  if (cache.current === null || cache.current.key !== key) {
    cache.current = { key, value: build() };
  }
  return cache.current.value;
}

const BACKDROP_CLASS: Record<StageBackdrop, string> = {
  dark: "bg-[radial-gradient(120%_90%_at_50%_36%,#232b36_0%,#151b23_52%,#0b0e14_100%)]",
  neutral: "bg-[radial-gradient(120%_90%_at_50%_38%,#4b5360_0%,#343a44_55%,#22262e_100%)]",
  light: "bg-[radial-gradient(120%_90%_at_50%_36%,#eceff4_0%,#d4dae4_58%,#bcc4d1_100%)]",
};

/**
 * 3-point camera-relative studio light rig:
 * - Warm-white key light up and to the viewer's left (sculpts facial planes & folds)
 * - Soft cool fill light opposite the key (keeps shadows open & luminous)
 * - Crisp back-rim light separating dark fabrics/hair cleanly off dark backdrops
 *
 * Pre-allocates all vectors once so orbiting creates zero GC allocations.
 */
function ThreePointStudioLights({ shadingMode }: { shadingMode: ShadingMode }) {
  const keyRef = useRef<THREE.DirectionalLight>(null);
  const fillRef = useRef<THREE.DirectionalLight>(null);
  const rimRef = useRef<THREE.DirectionalLight>(null);
  const camera = useThree((state) => state.camera);

  const vForward = useMemo(() => new THREE.Vector3(), []);
  const vRight = useMemo(() => new THREE.Vector3(), []);
  const vUp = useMemo(() => new THREE.Vector3(), []);
  const vPos = useMemo(() => new THREE.Vector3(), []);

  useFrame(() => {
    camera.updateMatrixWorld();
    vRight.setFromMatrixColumn(camera.matrixWorld, 0).normalize();
    vUp.setFromMatrixColumn(camera.matrixWorld, 1).normalize();
    vForward.setFromMatrixColumn(camera.matrixWorld, 2).normalize(); // points from origin toward camera

    if (keyRef.current) {
      vPos
        .copy(vForward)
        .multiplyScalar(3.4)
        .addScaledVector(vRight, -2.1)
        .addScaledVector(vUp, 2.5);
      keyRef.current.position.copy(vPos);
    }
    if (fillRef.current) {
      vPos
        .copy(vForward)
        .multiplyScalar(2.2)
        .addScaledVector(vRight, 3.0)
        .addScaledVector(vUp, 0.8);
      fillRef.current.position.copy(vPos);
    }
    if (rimRef.current) {
      vPos
        .copy(vForward)
        .multiplyScalar(-3.2)
        .addScaledVector(vRight, 1.4)
        .addScaledVector(vUp, 2.2);
      rimRef.current.position.copy(vPos);
    }
  });

  const isStudio = shadingMode === "studio";
  return (
    <>
      <directionalLight
        ref={keyRef}
        intensity={isStudio ? 0.92 : 0.35}
        color="#fffaf2"
      />
      <directionalLight
        ref={fillRef}
        intensity={isStudio ? 0.36 : 0.15}
        color="#dce9ff"
      />
      <directionalLight
        ref={rimRef}
        intensity={isStudio ? 0.62 : 0.25}
        color="#e2eeff"
      />
    </>
  );
}

/**
 * Procedural 3-point softbox studio HDRI baked once via PMREM (~2ms, zero per-frame cost).
 *
 * Explicitly writes zenith at the top of the equirectangular map (`flipY = true`,
 * fixing the old upside-down environment that uplit every model from the floor)
 * with three soft studio panels: warm overhead-left key softbox, cool right fill
 * bounce, and a gentle rim highlight over a dark slate studio floor.
 */
function StudioEnvironment() {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const invalidate = useThree((state) => state.invalidate);

  useEffect(() => {
    const width = 512;
    const height = 256;
    const data = new Uint16Array(width * height * 4);
    const dir = new THREE.Vector3();

    // Directions of the 3 softbox panels in world space.
    const keyDir = new THREE.Vector3(-0.48, 0.68, 0.55).normalize();
    const fillDir = new THREE.Vector3(0.75, 0.24, 0.61).normalize();
    const rimDir = new THREE.Vector3(0.28, 0.56, -0.78).normalize();

    const toHalf = THREE.DataUtils.toHalfFloat;
    const oneHalf = toHalf(1);

    for (let y = 0; y < height; y += 1) {
      // With flipY = true, y = 0 is top (zenith, phi = 0, dir.y = +1)
      // and y = height - 1 is bottom (nadir, phi = PI, dir.y = -1).
      const v = (y + 0.5) / height;
      const phi = v * Math.PI;
      const sinPhi = Math.sin(phi);
      const cosPhi = Math.cos(phi);

      // Base vertical studio dome: clean bright ceiling, neutral horizon, soft dark floor.
      const skyMix = THREE.MathUtils.smoothstep(cosPhi, -0.35, 0.65);
      const baseR = THREE.MathUtils.lerp(0.16, 0.86, skyMix);
      const baseG = THREE.MathUtils.lerp(0.18, 0.88, skyMix);
      const baseB = THREE.MathUtils.lerp(0.22, 0.92, skyMix);

      for (let x = 0; x < width; x += 1) {
        const u = (x + 0.5) / width;
        const theta = (u - 0.5) * Math.PI * 2.0;
        dir.set(sinPhi * Math.sin(theta), cosPhi, sinPhi * Math.cos(theta));

        // Softbox lobes (smooth cosine powers — soft reflections, zero harsh hotspots).
        const keyLobe = Math.pow(Math.max(0, dir.dot(keyDir)), 5.0) * 1.15;
        const fillLobe = Math.pow(Math.max(0, dir.dot(fillDir)), 4.0) * 0.45;
        const rimLobe = Math.pow(Math.max(0, dir.dot(rimDir)), 7.0) * 0.85;

        const r = baseR + keyLobe * 1.04 + fillLobe * 0.88 + rimLobe * 0.92;
        const g = baseG + keyLobe * 1.0 + fillLobe * 0.95 + rimLobe * 0.97;
        const b = baseB + keyLobe * 0.95 + fillLobe * 1.06 + rimLobe * 1.08;

        const o = (y * width + x) * 4;
        data[o] = toHalf(r);
        data[o + 1] = toHalf(g);
        data[o + 2] = toHalf(b);
        data[o + 3] = oneHalf;
      }
    }

    const equirect = new THREE.DataTexture(
      data,
      width,
      height,
      THREE.RGBAFormat,
      THREE.HalfFloatType,
    );
    equirect.flipY = true;
    equirect.colorSpace = THREE.LinearSRGBColorSpace;
    equirect.mapping = THREE.EquirectangularReflectionMapping;
    equirect.minFilter = THREE.LinearFilter;
    equirect.magFilter = THREE.LinearFilter;
    equirect.needsUpdate = true;

    const pmrem = new THREE.PMREMGenerator(gl);
    const target = pmrem.fromEquirectangular(equirect);
    scene.environment = target.texture;
    scene.environmentIntensity = 1.05;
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

/** Subtle radial-faded studio stage disc resting at y = 0 beneath the character. */
function StudioStageFloor({ backdrop }: { backdrop: StageBackdrop }) {
  const material = useMemo(() => {
    return new THREE.ShaderMaterial({
      transparent: true,
      depthWrite: false,
      uniforms: {
        uInner: { value: new THREE.Color("#2a3342") },
        uRing: { value: new THREE.Color("#7a8da8") },
        uOpacity: { value: 0.42 },
      },
      vertexShader: /* glsl */ `
        varying vec2 vUv;
        void main() {
          vUv = uv * 2.0 - 1.0;
          gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
        }
      `,
      fragmentShader: /* glsl */ `
        uniform vec3 uInner;
        uniform vec3 uRing;
        uniform float uOpacity;
        varying vec2 vUv;
        void main() {
          float r = length(vUv);
          if (r > 1.0) discard;
          float fade = smoothstep(1.0, 0.15, r);
          float ring = smoothstep(0.025, 0.0, abs(r - 0.62)) * 0.28;
          vec3 col = mix(uInner, uRing, ring * 2.0);
          gl_FragColor = vec4(col, (fade * fade * uOpacity) + ring * uOpacity);
        }
      `,
    });
  }, []);

  useEffect(() => () => material.dispose(), [material]);

  useEffect(() => {
    if (backdrop === "light") {
      (material.uniforms.uInner.value as THREE.Color).set("#c1cad8");
      (material.uniforms.uRing.value as THREE.Color).set("#8c99ad");
      material.uniforms.uOpacity.value = 0.34;
    } else if (backdrop === "neutral") {
      (material.uniforms.uInner.value as THREE.Color).set("#3a424e");
      (material.uniforms.uRing.value as THREE.Color).set("#8e9bb0");
      material.uniforms.uOpacity.value = 0.36;
    } else {
      (material.uniforms.uInner.value as THREE.Color).set("#242d3a");
      (material.uniforms.uRing.value as THREE.Color).set("#6e829c");
      material.uniforms.uOpacity.value = 0.4;
    }
  }, [material, backdrop]);

  return (
    <mesh rotation={[-Math.PI / 2, 0, 0]} position={[0, -0.002, 0]} material={material}>
      <planeGeometry args={[3.8, 3.8]} />
    </mesh>
  );
}

/**
 * Manages camera framing, smooth damped preset transitions, dynamic near-plane
 * clamping (allowing close-up face inspection without Z-fighting), and
 * turntable auto-rotate cleanly under `frameloop="demand"`.
 */
function CameraController({
  frameKey,
  framing,
  cameraPreset,
  turntable,
}: {
  frameKey: string;
  framing: Framing;
  cameraPreset: { preset: CameraPreset; seq: number } | null;
  turntable: boolean;
}) {
  const camera = useThree((state) => state.camera) as THREE.PerspectiveCamera;
  const invalidate = useThree((state) => state.invalidate);
  const controlsRef = useRef<OrbitControlsImpl>(null);

  const transition = useRef<{
    goalPos: THREE.Vector3;
    goalTarget: THREE.Vector3;
  } | null>(null);
  const lastSeq = useRef<number>(-1);
  const lastFrameKey = useRef<string | null>(null);

  // Instant initial framing whenever a new mod opens (never on toggle rebuilds).
  useEffect(() => {
    if (lastFrameKey.current === frameKey) return;
    lastFrameKey.current = frameKey;
    transition.current = null;

    const pose = cameraPoseFor("front", framing);
    camera.position.set(...pose.position);
    camera.near = 0.03;
    camera.far = 45;
    camera.updateProjectionMatrix();

    const controls = controlsRef.current;
    if (controls) {
      controls.target.set(...pose.target);
      controls.update();
    }
    invalidate();
  }, [camera, frameKey, framing, invalidate]);

  // Smooth transition when the user clicks Front / Back / Left / Right / Face / Reset.
  useEffect(() => {
    if (!cameraPreset || cameraPreset.seq === lastSeq.current) return;
    lastSeq.current = cameraPreset.seq;

    const pose = cameraPoseFor(cameraPreset.preset, framing);
    transition.current = {
      goalPos: new THREE.Vector3(...pose.position),
      goalTarget: new THREE.Vector3(...pose.target),
    };
    invalidate();
  }, [cameraPreset, framing, invalidate]);

  // Kick demand-loop when turntable turns on.
  useEffect(() => {
    if (turntable) invalidate();
  }, [turntable, invalidate]);

  useFrame((_, delta) => {
    const controls = controlsRef.current;
    if (!controls) return;

    // Cancel camera preset animation if user grabs the canvas.
    if (transition.current) {
      const alpha = 1 - Math.exp(-11 * Math.min(delta, 0.05));
      camera.position.lerp(transition.current.goalPos, alpha);
      controls.target.lerp(transition.current.goalTarget, alpha);
      controls.update();

      const posDone = camera.position.distanceToSquared(transition.current.goalPos) < 1e-5;
      const targetDone = controls.target.distanceToSquared(transition.current.goalTarget) < 1e-5;
      if (posDone && targetDone) {
        camera.position.copy(transition.current.goalPos);
        controls.target.copy(transition.current.goalTarget);
        controls.update();
        transition.current = null;
      } else {
        invalidate();
      }
    }

    if (turntable) {
      controls.update();
      invalidate();
    }

    // Dynamic near plane keeps close-up face zoom crisp with high depth precision.
    const dist = camera.position.distanceTo(controls.target);
    const desiredNear = THREE.MathUtils.clamp(dist * 0.035, 0.015, 0.15);
    if (Math.abs(camera.near - desiredNear) > 0.004) {
      camera.near = desiredNear;
      camera.updateProjectionMatrix();
    }
  });

  return (
    <OrbitControls
      ref={controlsRef}
      makeDefault
      enableDamping
      dampingFactor={0.09}
      autoRotate={turntable}
      autoRotateSpeed={1.6}
      minDistance={MIN_ORBIT_DISTANCE}
      maxDistance={MAX_ORBIT_DISTANCE}
      onStart={() => {
        transition.current = null;
      }}
    />
  );
}

function RedrawOnSceneChange({
  parts,
  textures,
  hiddenParts,
}: {
  parts: MeshPart[];
  textures: Record<string, PreviewTexture>;
  hiddenParts: string[];
}) {
  const invalidate = useThree((state) => state.invalidate);

  useEffect(() => {
    onTextureUploaded(invalidate);
    return () => onTextureUploaded(null);
  }, [invalidate]);

  useEffect(() => {
    invalidate();
  }, [parts, textures, hiddenParts, invalidate]);

  return null;
}

function SnapshotBridge({
  captureRef,
}: {
  captureRef?: MutableRefObject<(() => Promise<Uint8Array | null>) | null>;
}) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const camera = useThree((state) => state.camera);

  useEffect(() => {
    if (!captureRef) return;
    captureRef.current = async () => {
      // Render synchronously right before reading the canvas so snapshots work
      // reliably under `frameloop="demand"` without `preserveDrawingBuffer`.
      gl.render(scene, camera);
      const blob = await new Promise<Blob | null>((resolve) => {
        gl.domElement.toBlob((value) => resolve(value), "image/png");
      });
      if (!blob) return null;
      return new Uint8Array(await blob.arrayBuffer());
    };
    return () => {
      captureRef.current = null;
    };
  }, [captureRef, gl, scene, camera]);

  return null;
}

interface PartProps {
  part: MeshPart;
  texture: PreviewTexture | null;
  normal: PreviewTexture | null;
  light: PreviewTexture | null;
  materialTex: PreviewTexture | null;
  pbrMaps: boolean;
  visible: boolean;
  wireframe: boolean;
  ink: boolean;
  shadingMode: ShadingMode;
  importer?: string;
}

function Part({
  part,
  texture,
  normal,
  light,
  materialTex,
  pbrMaps,
  visible,
  wireframe,
  ink,
  shadingMode,
  importer,
}: PartProps) {
  const maxAnisotropy = useThree((state) => state.gl.capabilities.getMaxAnisotropy());
  const invalidate = useThree((state) => state.invalidate);
  const hasUvs = part.uvs.byteLength > 0;

  const geometry = useMemo(() => buildGeometry(part), [part]);
  useEffect(() => () => geometry.dispose(), [geometry]);

  const map = usePreviewTexture(
    texture && hasUvs ? part.texture : null,
    texture && hasUvs ? texture : null,
    maxAnisotropy,
  );
  const normalMap = usePreviewTexture(
    normal && hasUvs ? part.normal : null,
    normal && hasUvs ? normal : null,
    maxAnisotropy,
  );
  const lightMap = usePreviewTexture(
    pbrMaps && light && hasUvs ? part.lightMap : null,
    pbrMaps && light && hasUvs ? light : null,
    maxAnisotropy,
  );
  const materialMap = usePreviewTexture(
    pbrMaps && materialTex && hasUvs ? part.materialMap : null,
    pbrMaps && materialTex && hasUvs ? materialTex : null,
    maxAnisotropy,
  );

  const hasMap = texture !== null && hasUvs && part.texture !== null;
  const hasNormal = normal !== null && hasUvs && part.normal !== null;
  const opacity = part.opacity ?? 1;
  const translucent = opacity < 0.999;
  const cutout = hasMap && (texture?.hasAlpha ?? false);
  const compressedAlpha = cutout && texture !== null && texture.encoding !== "rgba";
  const texelSize: [number, number] | undefined =
    texture && texture.width > 0 && texture.height > 0
      ? [1 / texture.width, 1 / texture.height]
      : undefined;
  const rebuildNormalZ = hasNormal && (normal?.rebuildNormalZ ?? false);

  // Build material once per (part, hasMap, hasNormal, cutout, compressedAlpha, rebuildNormalZ, importer);
  // swapping placeholder -> uploaded CompressedTexture/DataTexture mutates the
  // sampler bindings in-place with zero disposal or shader recompilation.
  const material = useMemo(
    () =>
      buildMaterial(part, {
        map,
        normalMap,
        lightMap: pbrMaps ? lightMap : null,
        materialMap: pbrMaps ? materialMap : null,
        cutout,
        wireframe,
        shadingMode,
        importer,
        rebuildNormalZ,
        compressedAlpha,
        texelSize,
        opacity,
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [part, hasMap, hasNormal, cutout, compressedAlpha, rebuildNormalZ, importer, opacity, texture?.width, texture?.height],
  );
  useEffect(() => () => material.dispose(), [material]);

  useEffect(() => {
    material.map = map;
    material.normalMap = normalMap;
    material.wireframe = wireframe;
    updateMaterialShadingMode(material, shadingMode);
    updateMaterialAuxMaps(material, lightMap, materialMap, pbrMaps);
    invalidate();
  }, [
    material,
    geometry,
    visible,
    ink,
    map,
    normalMap,
    lightMap,
    materialMap,
    pbrMaps,
    wireframe,
    shadingMode,
    invalidate,
  ]);

  return (
    <mesh
      geometry={geometry}
      material={material}
      visible={visible}
      renderOrder={translucent ? 1 : 0}
    >
      {ink && !translucent ? (
        <Ink
          geometry={geometry}
          visible={visible}
          map={map}
          cutout={cutout}
          compressedAlpha={compressedAlpha}
          texelSize={texelSize}
        />
      ) : null}
    </mesh>
  );
}

class CanvasErrorBoundary extends Component<
  { children: ReactNode; resetKey: string },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidUpdate(prevProps: { resetKey: string }) {
    if (prevProps.resetKey !== this.props.resetKey && this.state.failed) {
      this.setState({ failed: false });
    }
  }

  render() {
    if (this.state.failed) {
      return (
        <div className="flex h-full w-full flex-col items-center justify-center gap-2 p-6 text-center text-[12px] text-zinc-400">
          <p className="font-medium text-zinc-200">3D WebGL context could not be initialized.</p>
          <p className="text-[11px] text-zinc-500">
            Try switching to another mod or rebuilding the preview.
          </p>
        </div>
      );
    }
    return this.props.children;
  }
}

export interface ModelViewerProps {
  parts: MeshPart[];
  textures: Record<string, PreviewTexture>;
  hiddenParts: string[];
  wireframe: boolean;
  outline: boolean;
  pbrMaps?: boolean;
  shadingMode?: ShadingMode;
  backdrop?: StageBackdrop;
  turntable?: boolean;
  showFloor?: boolean;
  yawOffset?: number;
  cameraPreset?: { preset: CameraPreset; seq: number } | null;
  captureRef?: MutableRefObject<(() => Promise<Uint8Array | null>) | null>;
  importer?: string;
  frameKey: string;
  className?: string;
}

export function ModelViewer({
  parts,
  textures,
  hiddenParts,
  wireframe,
  outline,
  pbrMaps = true,
  shadingMode = "studio",
  backdrop = "dark",
  turntable = false,
  showFloor = true,
  yawOffset = 0,
  cameraPreset = null,
  captureRef,
  importer,
  frameKey,
  className,
}: ModelViewerProps) {
  const [contextLost, setContextLost] = useState(false);

  const framing: Framing = usePerMod(frameKey, () =>
    frameModel(parts, partPositions, importer),
  );
  const orientation = useMemo(() => orientationFor(framing), [framing]);
  const initialPose = useMemo(() => cameraPoseFor("front", framing), [framing]);

  // Outline hides only during wireframe inspection (where surfaces write edge
  // depth only, so an inverted-hull shell would fill the silhouette solid).
  const ink = outline && !wireframe;

  // Release excess unused GPU textures only when `parts` changes (keeps LRU pool warm).
  useEffect(() => {
    const used = new Set<string>();
    for (const part of parts) {
      if (part.texture) used.add(part.texture);
      if (part.normal) used.add(part.normal);
      if (part.lightMap) used.add(part.lightMap);
      if (part.materialMap) used.add(part.materialMap);
    }
    releaseUnusedTextures(used);
  }, [parts]);

  useEffect(() => () => releaseAllTextures(), []);

  // Re-bake the 1-frame contact shadow only when the visible silhouette changes.
  const shadowKey = useMemo(
    () => `${frameKey}:${parts.length}:${hiddenParts.join(",")}:${yawOffset}`,
    [frameKey, parts.length, hiddenParts, yawOffset],
  );

  return (
    <div
      className={cn(
        "relative h-[560px] w-full overflow-hidden border border-ink-700/90 transition-colors duration-200",
        BACKDROP_CLASS[backdrop],
        className,
      )}
    >
      <CanvasErrorBoundary resetKey={frameKey}>
        {contextLost ? (
          <div className="flex h-full w-full items-center justify-center text-[12px] text-zinc-400">
            WebGL context lost — restoring…
          </div>
        ) : (
          <Canvas
            dpr={[1, 2]}
            frameloop="demand"
            gl={{
              antialias: true,
              alpha: true,
              powerPreference: "high-performance",
            }}
            camera={{
              position: initialPose.position,
              fov: CAMERA_FOV,
              near: 0.03,
              far: 45,
            }}
            onCreated={({ gl }) => {
              gl.outputColorSpace = THREE.SRGBColorSpace;
              gl.toneMapping = THREE.NeutralToneMapping;
              gl.toneMappingExposure = 1.08;

              const canvas = gl.domElement;
              canvas.addEventListener("webglcontextlost", (e) => {
                e.preventDefault();
                setContextLost(true);
              });
              canvas.addEventListener("webglcontextrestored", () => {
                setContextLost(false);
              });
            }}
          >
            <CameraController
              frameKey={frameKey}
              framing={framing}
              cameraPreset={cameraPreset}
              turntable={turntable}
            />
            <RedrawOnSceneChange
              parts={parts}
              textures={textures}
              hiddenParts={hiddenParts}
            />
            <SnapshotBridge captureRef={captureRef} />

            <StudioEnvironment />
            <ThreePointStudioLights shadingMode={shadingMode} />

            {/* Optional outer yaw turn (0/90/180/270 deg) for sideways third-party exports */}
            <group rotation={[0, yawOffset, 0]}>
              <group
                position={orientation.position}
                rotation={orientation.rotation}
                scale={orientation.scale}
              >
                {parts.map((part, index) => (
                  <Part
                    key={partRenderKey(part, index)}
                    part={part}
                    texture={part.texture ? textures[part.texture] ?? null : null}
                    normal={part.normal ? textures[part.normal] ?? null : null}
                    light={part.lightMap ? textures[part.lightMap] ?? null : null}
                    materialTex={part.materialMap ? textures[part.materialMap] ?? null : null}
                    pbrMaps={pbrMaps}
                    visible={!hiddenParts.includes(part.name)}
                    wireframe={wireframe}
                    ink={ink}
                    shadingMode={shadingMode}
                    importer={importer}
                  />
                ))}
              </group>
            </group>

            {showFloor ? (
              <>
                <StudioStageFloor backdrop={backdrop} />
                <ContactShadows
                  key={shadowKey}
                  position={[0, 0.001, 0]}
                  opacity={backdrop === "light" ? 0.36 : 0.48}
                  scale={3.6}
                  blur={2.4}
                  far={2.6}
                  resolution={256}
                  frames={1}
                  color="#05070b"
                />
              </>
            ) : null}
          </Canvas>
        )}
      </CanvasErrorBoundary>
    </div>
  );
}
