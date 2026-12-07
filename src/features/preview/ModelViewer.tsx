import { useEffect, useMemo, useRef, useState } from "react";
import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { OrbitControls } from "@react-three/drei";
import * as THREE from "three";

import { cn } from "@/lib/cn";
import type { MeshPart, PreviewTexture, RecolorSpec } from "@/types/preview";

/** Decode base64 little-endian binary into typed arrays without copying twice. */
function decodeFloat32(base64: string): Float32Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return new Float32Array(bytes.buffer);
}

function decodeUint32(base64: string): Uint32Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return new Uint32Array(bytes.buffer);
}

interface Bounds {
  center: THREE.Vector3;
  radius: number;
  /** Extent of the combined mesh on each local axis. */
  size: THREE.Vector3;
}

function boundsOf(parts: MeshPart[]): Bounds {
  const min = new THREE.Vector3(Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY);
  const max = new THREE.Vector3(Number.NEGATIVE_INFINITY, Number.NEGATIVE_INFINITY, Number.NEGATIVE_INFINITY);

  for (const part of parts) {
    const positions = decodeFloat32(part.positions);
    for (let index = 0; index + 2 < positions.length; index += 3) {
      const x = positions[index];
      const y = positions[index + 1];
      const z = positions[index + 2];
      // A corrupt buffer can carry NaN or infinities; one such vertex would
      // otherwise blow up the bounds and leave the viewport empty.
      if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(z)) {
        continue;
      }
      if (min.x > x) min.x = x;
      if (min.y > y) min.y = y;
      if (min.z > z) min.z = z;
      if (max.x < x) max.x = x;
      if (max.y < y) max.y = y;
      if (max.z < z) max.z = z;
    }
  }

  if (!Number.isFinite(min.x) || !Number.isFinite(max.x)) {
    return {
      center: new THREE.Vector3(0, 0, 0),
      radius: 1,
      size: new THREE.Vector3(1, 1, 1),
    };
  }

  const size = max.clone().sub(min);
  const center = min.clone().add(max).multiplyScalar(0.5);
  const radius = Math.max(size.length() * 0.5, 0.001);

  return { center, radius, size };
}

/**
 * Drop triangles whose indices point past the vertex array. A mis-decoded index
 * buffer would otherwise make WebGL draw garbage or throw on the whole part.
 */
function sanitizeIndices(indices: Uint32Array, vertexCount: number): Uint32Array {
  let outOfRange = false;
  for (const value of indices) {
    if (value >= vertexCount) {
      outOfRange = true;
      break;
    }
  }

  if (!outOfRange) return indices;

  const kept: number[] = [];
  for (let triangle = 0; triangle + 2 < indices.length; triangle += 3) {
    const a = indices[triangle];
    const b = indices[triangle + 1];
    const c = indices[triangle + 2];
    if (a < vertexCount && b < vertexCount && c < vertexCount) {
      kept.push(a, b, c);
    }
  }

  return Uint32Array.from(kept);
}

/**
 * Uploaded colour maps, keyed by the Rust-side texture key. One mod can bind one
 * atlas to many parts, and switching an in-game toggle rebuilds the preview with
 * the same keys: without this the same image would be decoded and uploaded once
 * per part and once per rebuild. Entries the current preview no longer uses are
 * disposed on every commit (see `ModelViewer`), so the cache never outgrows the
 * model on screen.
 */
const TEXTURES = new Map<string, { url: string; texture: THREE.Texture }>();

function textureFor(key: string, url: string, maxAnisotropy: number): THREE.Texture {
  const cached = TEXTURES.get(key);
  if (cached && cached.url === url) return cached.texture;

  cached?.texture.dispose();

  const texture = new THREE.TextureLoader().load(url);
  // The diffuse is the mod's colour as authored.
  texture.colorSpace = THREE.SRGBColorSpace;
  // D3D textures and 3DMigoto UVs both use a top-left origin.
  texture.flipY = false;
  texture.anisotropy = maxAnisotropy;
  // Game shaders sample with wrap addressing: hair, cloth and scales use UVs
  // that tile outside 0..1. Three's default clamp would smear the last texel
  // across those triangles, which reads as bright edge streaks.
  texture.wrapS = THREE.RepeatWrapping;
  texture.wrapT = THREE.RepeatWrapping;

  TEXTURES.set(key, { url, texture });
  return texture;
}

/** Dispose everything the last commit stopped using. */
function releaseUnusedTextures(used: Set<string>): void {
  for (const [key, entry] of TEXTURES) {
    if (used.has(key)) continue;
    entry.texture.dispose();
    TEXTURES.delete(key);
  }
}

/**
 * Ink contour. A back-face shell pushed out along the vertex normals: the model
 * gains the game's thin outline without a second post-processing pass, and the
 * mesh itself is untouched.
 *
 * The push happens in clip space, so `thickness` is a hairline of CSS pixels
 * rather than a world-space shell that would swamp a small prop and vanish on a
 * large one.
 */
const OUTLINE_COLOR = "#151a21";
/** CSS pixels. The reference ink is a hairline: ~1.2 px at a 1080-wide stage. */
const OUTLINE_THICKNESS = 1.25;
/** Masked parts (hair, lace) drop the shell over transparent texels too. */
/**
 * Alpha threshold for every masked texture — the body and its ink shell alike.
 *
 * A cutout's edge is anti-aliased, so a real mask is not binary: measured over
 * the installed library, a skin/leotard mask has ~4% partially transparent
 * texels and a hair card ~100%. Testing at 0.5 splits that anti-aliased ramp
 * per pixel, which reads as a dotted seam up close and shimmers as mip levels
 * average the ramp at a distance. At 0.08 a *binary* mask decides exactly as
 * before (0 or 255 are far from the threshold) and the ramp is kept whole, so
 * the edge is the mask's own outline. A soft mask is blended instead (see
 * `alphaBlend`), which is why one low threshold serves both.
 */
const ALPHA_TEST = 0.08;

const OUTLINE_VERTEX_SHADER = /* glsl */ `
  uniform float thickness;
  uniform vec2 resolution;
  varying vec2 vUv;

  void main() {
    vUv = uv;

    vec4 clipPosition = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
    vec4 clipNormal = projectionMatrix * modelViewMatrix * vec4(normal, 0.0);
    vec2 direction = clipNormal.xy;

    // A vertex whose normal points at the camera projects to zero length;
    // normalising that would poison the whole triangle with NaN. Such a face is
    // already covered by the surface it backs, so leaving it in place is free.
    if (dot(direction, direction) > 1e-8) {
      // offset_ndc = direction * thickness / resolution * 2, so after the
      // viewport divide the contour is one hairline wide whatever the canvas
      // size or the camera distance.
      clipPosition.xy += normalize(direction) * thickness / resolution * clipPosition.w * 2.0;
    }

    gl_Position = clipPosition;
  }
`;

const OUTLINE_FRAGMENT_SHADER = /* glsl */ `
  uniform vec3 color;
  uniform sampler2D map;
  uniform float hasMap;
  uniform float alphaTest;
  varying vec2 vUv;

  void main() {
    // Cutout parts must drop the shell's transparent texels too, otherwise the
    // outline would trace every hair card's quad instead of the hair.
    if (hasMap > 0.5 && texture2D(map, vUv).a < alphaTest) discard;

    gl_FragColor = vec4(color, 1.0);
    #include <colorspace_fragment>
  }
`;

interface PartOutlineProps {
  geometry: THREE.BufferGeometry;
  visible: boolean;
  /** The part's diffuse, so cutout cards keep their mask. */
  map: THREE.Texture | null;
  hasMap: boolean;
  /** The part's own threshold, so the shell traces the same edge. */
  alphaTest: number;
}

function PartOutline({
  geometry,
  visible,
  map,
  hasMap,
  alphaTest,
}: PartOutlineProps) {
  // The shader converts pixels to clipping offsets, so it needs the canvas size
  // and has to follow every resize (docking and expanding the preview).
  const size = useThree((state) => state.size);

  const material = useMemo(
    () =>
      new THREE.ShaderMaterial({
        // Only the shell's far side is drawn, which is what turns the offset
        // copy into a rim instead of a silhouette around the whole model.
        side: THREE.BackSide,
        // The ink carries its own colours, so no renderer pass is wanted on top.
        toneMapped: false,
        // Coplanar shells (a flat card facing the camera) must not fight the
        // surface for the same depth, and the rim of one part should never
        // occlude the rim of the next.
        depthFunc: THREE.LessDepth,
        depthWrite: false,
        // The shell shares the surface's depth; where a mask opens a hole (hair,
        // lace) or the camera sees a part's inside, the two would otherwise
        // z-fight into moire. Bias the shell behind by a fraction of a pixel so
        // the surface always wins a tie.
        polygonOffset: true,
        polygonOffsetFactor: 1,
        polygonOffsetUnits: 1,
        uniforms: {
          color: { value: new THREE.Color(OUTLINE_COLOR) },
          thickness: { value: OUTLINE_THICKNESS },
          resolution: { value: new THREE.Vector2(1, 1) },
          map: { value: null },
          hasMap: { value: 0 },
          alphaTest: { value: 0 },
        },
        vertexShader: OUTLINE_VERTEX_SHADER,
        fragmentShader: OUTLINE_FRAGMENT_SHADER,
      }),
    [],
  );

  useEffect(() => () => material.dispose(), [material]);

  useEffect(() => {
    const uniforms = material.uniforms;
    (uniforms.resolution.value as THREE.Vector2).set(size.width, size.height);
    uniforms.map.value = hasMap ? map : null;
    uniforms.hasMap.value = hasMap ? 1 : 0;
    uniforms.alphaTest.value = hasMap ? alphaTest : 0;
  }, [material, size.width, size.height, map, hasMap, alphaTest]);

  return <mesh geometry={geometry} material={material} visible={visible} />;
}

/**
 * The parts that carry the model. A stray prop (an untextured cloak, a
 * bone-parented accessory authored in another orientation) must not decide the
 * framing or tip the up-axis of the whole character.
 */
function framingParts(parts: MeshPart[]): MeshPart[] {
  if (parts.length <= 1) return parts;

  const largest = parts.reduce(
    (max, part) => Math.max(max, part.triangleCount),
    0,
  );
  const threshold = Math.max(largest * 0.02, 1);
  const main = parts.filter((part) => part.triangleCount >= threshold);

  return main.length > 0 ? main : parts;
}

/**
 * The preview's light, aimed from the viewer's upper left so the half of the
 * body facing the camera reads brighter than the far side, and rotated by the
 * camera every frame: the game lights the character relative to the view, so a
 * light pinned to the world put the visible half in shadow as soon as the orbit
 * moved.
 *
 * The two terms sum to exactly 1 on a surface facing the light, so a lit texel
 * is reproduced unchanged and the accent is carried by a fraction of it:
 */
const KEY_LIGHT = { direction: new THREE.Vector3(-0.4967, 0.5, 0.7094).normalize(), strength: 0.5 };
/** Ambient floor: with the key, a fully lit texel keeps its authored colour. */
const AMBIENT = 0.5;

const PART_VERTEX_SHADER = /* glsl */ `
  varying vec2 vUv;
  varying vec3 vWorldNormal;
  varying vec3 vViewOffset;

  void main() {
    vUv = uv;
    vec4 world = modelMatrix * vec4(position, 1.0);
    // The preview group only rotates and translates, so the model matrix is
    // safe to use for normals; no non-uniform scale is ever applied.
    vWorldNormal = normalize(mat3(modelMatrix) * normal);
    vViewOffset = cameraPosition - world.xyz;
    gl_Position = projectionMatrix * viewMatrix * world;
  }
`;

/**
 * The mod's own colour, shaded by one soft key light - no cel ramp, no rim, no
 * exposure curve, so what the viewer shows is what the mod ships (after the
 * mod's own recolour pass, when it runs one).
 */
const PART_FRAGMENT_SHADER = /* glsl */ `
  uniform sampler2D map;
  uniform float useMap;
  uniform float alphaTest;
  uniform float alphaBlend;
  uniform vec3 baseColor;
  uniform vec3 keyDirection;
  uniform float keyStrength;
  uniform float ambient;
  uniform float useRecolor;
  // The mod's recolour pass, in the same packing its shader uses:
  //   A = mode, hue, saturation, lightness
  //   B = strength, contrast, shadow R, shadow G
  //   C = shadow B, highlight R, highlight G, highlight B
  uniform vec4 recolorA;
  uniform vec4 recolorB;
  uniform vec4 recolorC;

  varying vec2 vUv;
  varying vec3 vWorldNormal;
  varying vec3 vViewOffset;

  // Modding Studio's recolour, transcribed from the mod's own
  // StudioSliders/recolor.hlsl so the preview shows the colour the mod's pass
  // produces instead of the raw texture (a "Black Dress" whose atlas is red).
  vec3 wheel(float h) {
    return clamp(abs(fract(h + vec3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
  }

  vec3 remap(vec3 v, float a) {
    return a < 0.0 ? v * (1.0 + a) : mix(v, vec3(1.0), a);
  }

  vec3 recolored(vec3 source) {
    vec3 rgb = clamp(source, 0.0, 1.0);
    vec3 offset = recolorA.yzw * 2.0 - 1.0;
    float contrast = exp2((recolorB.y - 0.5) * 4.0);
    vec3 result;

    if (recolorA.x < 0.5) {
      float high = max(rgb.r, max(rgb.g, rgb.b));
      float low = min(rgb.r, min(rgb.g, rgb.b));
      float chroma = high - low;
      float light = (high + low) * 0.5;
      float saturation = 0.0;
      float hue = 0.0;
      if (chroma > 1e-6) {
        saturation = chroma / (1.0 - abs(2.0 * light - 1.0));
        if (high == rgb.r) hue = (rgb.g - rgb.b) / chroma;
        else if (high == rgb.g) hue = (rgb.b - rgb.r) / chroma + 2.0;
        else hue = (rgb.r - rgb.g) / chroma + 4.0;
      }
      hue = fract(hue / 6.0 + offset.x * 0.5);
      saturation = chroma > 1e-6
        ? (offset.y < 0.0 ? saturation * (1.0 + offset.y) : mix(saturation, 1.0, offset.y))
        : 0.0;
      light = offset.z < 0.0 ? light * (1.0 + offset.z) : mix(light, 1.0, offset.z);
      result = clamp(
        (light + (wheel(hue) - 0.5) * (1.0 - abs(2.0 * light - 1.0)) * saturation - 0.5)
          * contrast + 0.5,
        0.0,
        1.0
      );
    } else {
      float luminance = clamp((dot(rgb, vec3(0.2126, 0.7152, 0.0722)) - 0.5) * contrast + 0.5, 0.0, 1.0);
      vec3 tint = mix(vec3(1.0), wheel(recolorA.y), recolorA.z);
      result = recolorA.x < 1.5
        ? luminance * tint
        : (luminance <= 0.5
          ? mix(vec3(recolorB.z, recolorB.w, recolorC.x), tint, luminance * 2.0)
          : mix(tint, recolorC.yzw, luminance * 2.0 - 1.0));
      result = remap(result, offset.z);
    }

    return clamp(mix(rgb, result, recolorB.x), 0.0, 1.0);
  }

  void main() {
    vec4 texel = useMap > 0.5 ? texture2D(map, vUv) : vec4(baseColor, 1.0);
    // Masks on hair, lace and leaves are binary in the game's shader; a cutout
    // test reproduces them without sorting transparent cards.
    if (useMap > 0.5 && texel.a < alphaTest) discard;

    vec3 albedo = useRecolor > 0.5 ? recolored(texel.rgb) : texel.rgb;

    // ZZZ meshes are rendered double sided and are not consistently wound;
    // flipping the normal on back faces keeps the lit side lit.
    vec3 normal = normalize(vWorldNormal);
    if (!gl_FrontFacing) normal = -normal;

    // Soft wrap rather than a hard terminator: a wide, gentle falloff is what
    // the game's own shading reads as, and it keeps a dark garment's form
    // without brightening or darkening the authored colour.
    float key = keyStrength * smoothstep(-0.35, 0.75, dot(normal, keyDirection));

    // A soft mask (veil, lace) keeps its own alpha so the layer stays
    // translucent and no texel near the cutout threshold punches a hole.
    float opacity = alphaBlend > 0.5 ? texel.a : 1.0;
    gl_FragColor = vec4(albedo * (ambient + key), opacity);
    #include <colorspace_fragment>
  }
`;

/** Keeps the camera-space key aimed at the viewer, in place, once per frame. */
function CameraRelativeKey({ direction }: { direction: THREE.Vector3 }) {
  const camera = useThree((state) => state.camera);

  useFrame(() => {
    // The camera orbits the character at the origin, so its orientation alone
    // gives the view axis: rotating the camera-space aim by the camera's
    // quaternion puts the lit side on the viewer's side at any azimuth.
    direction.copy(KEY_LIGHT.direction).applyQuaternion(camera.quaternion);
  });

  return null;
}

interface PartMeshProps {
  part: MeshPart;
  texture: PreviewTexture | null;
  visible: boolean;
  wireframe: boolean;
  /** Inked silhouette, already decided by the panel switch. */
  ink: boolean;
  /** Shared, rewritten every frame by `CameraRelativeKey`. */
  keyDirection: THREE.Vector3;
}

function PartMesh({
  part,
  texture,
  visible,
  wireframe,
  ink,
  keyDirection,
}: PartMeshProps) {
  const hasUvs = part.uvs.length > 0;
  const maxAnisotropy = useThree((state) => state.gl.capabilities.getMaxAnisotropy());

  const geometry = useMemo(() => {
    const built = new THREE.BufferGeometry();

    const positions = decodeFloat32(part.positions);
    built.setAttribute("position", new THREE.BufferAttribute(positions, 3));

    const normals = decodeFloat32(part.normals);
    if (normals.length === part.vertexCount * 3) {
      built.setAttribute("normal", new THREE.BufferAttribute(normals, 3));
    } else {
      // Rust always sends normals; this is a belt-and-braces fallback.
      built.computeVertexNormals();
    }

    if (part.uvs.length > 0) {
      const uvs = decodeFloat32(part.uvs);
      if (uvs.length === part.vertexCount * 2) {
        built.setAttribute("uv", new THREE.BufferAttribute(uvs, 2));
      }
    }

    const vertexCount = Math.floor(positions.length / 3);
    const indices = sanitizeIndices(decodeUint32(part.indices), vertexCount);
    built.setIndex(new THREE.BufferAttribute(indices, 1));
    built.computeBoundingSphere();

    return built;
  }, [part]);

  useEffect(() => () => geometry.dispose(), [geometry]);

  // Shared across parts and across rebuilds; the viewer releases what a commit
  // stopped using, so nothing here may dispose it.
  const mapped = useMemo(
    () =>
      texture && hasUvs ? textureFor(part.texture ?? "", texture.url, maxAnisotropy) : null,
    [part.texture, texture, hasUvs, maxAnisotropy],
  );

  // Rust leaves `uvs` empty when no texcoord buffer matched the mesh; mapping
  // the texture anyway would paint the whole part with a single texel.
  const usesMap = mapped !== null;
  const alphaBlend = Boolean(usesMap && texture?.alphaBlend);
  const alphaTest = usesMap && texture?.hasAlpha ? ALPHA_TEST : 0;

  const material = useMemo(() => {
    const spec: RecolorSpec | null = part.recolor;
    const built = new THREE.ShaderMaterial({
      side: THREE.DoubleSide,
      // See the fragment shader: the mod's colour is shown as authored, so the
      // renderer must not add an exposure curve of its own.
      toneMapped: false,
      wireframe,
      // A blended layer must not write depth, or it hides the body it covers.
      transparent: alphaBlend,
      depthWrite: !alphaBlend,
      uniforms: {
        map: { value: mapped },
        useMap: { value: usesMap ? 1 : 0 },
        alphaTest: { value: alphaTest },
        alphaBlend: { value: alphaBlend ? 1 : 0 },
        baseColor: { value: new THREE.Color(CLAY_COLOR) },
        keyDirection: { value: keyDirection },
        keyStrength: { value: KEY_LIGHT.strength },
        ambient: { value: AMBIENT },
        useRecolor: { value: spec ? 1 : 0 },
        recolorA: {
          value: new THREE.Vector4(
            spec?.mode ?? 0,
            spec?.hue ?? 0.5,
            spec?.saturation ?? 0.5,
            spec?.lightness ?? 0.5,
          ),
        },
        recolorB: {
          value: new THREE.Vector4(
            spec?.strength ?? 1,
            spec?.contrast ?? 0.5,
            spec?.shadow[0] ?? 0,
            spec?.shadow[1] ?? 0,
          ),
        },
        recolorC: {
          value: new THREE.Vector4(
            spec?.shadow[2] ?? 0,
            spec?.highlight[0] ?? 1,
            spec?.highlight[1] ?? 1,
            spec?.highlight[2] ?? 1,
          ),
        },
      },
      vertexShader: PART_VERTEX_SHADER,
      fragmentShader: PART_FRAGMENT_SHADER,
    });
    return built;
  }, [mapped, usesMap, alphaTest, alphaBlend, keyDirection, wireframe, part.recolor]);

  useEffect(() => () => material.dispose(), [material]);

  return (
    <mesh geometry={geometry} material={material} visible={visible}>
      {ink ? (
        <PartOutline
          geometry={geometry}
          visible={visible}
          map={mapped}
          hasMap={usesMap}
          alphaTest={alphaTest}
        />
      ) : null}
    </mesh>
  );
}

/** A part with no colour map is drawn in the clay stand-in. */
const CLAY_COLOR = "#c9b19a";

/** Vertical field of view of the preview camera, in degrees. */
const CAMERA_FOV = 38;

/**
 * Depth range, as multiples of the model's bounding radius.
 *
 * A 24-bit depth buffer spreads its precision over `far / near`: the previous
 * 0.001R–60R range was 60,000:1, which left two surfaces a hair apart — the ink
 * shell against the body, a seam between coplanar parts — fighting for the same
 * depth, and the fight grew worse the further the camera pulled back. The orbit
 * never comes closer than 1.1R, so 0.1R–16R (160:1, 375× more precision per
 * unit) clips nothing and ends the fighting.
 */
const NEAR_DEPTH_RATIO = 0.1;
const FAR_DEPTH_RATIO = 16;

/** Closest the orbit may come: just outside the bounding sphere. */
const MIN_ORBIT_RATIO = 1.1;
/**
 * A stage at least this tall is the expanded preview. The docked stage is the
 * panel's fixed 16:10 box, a few hundred pixels tall, while the expanded stage
 * fills a window whose minimum height is 700, so this separates them with room
 * to spare without the viewer having to be told which one it is in.
 */
const EXPANDED_MIN_STAGE_HEIGHT = 600;
/**
 * The smallest the character may get on screen. Below this the model's own
 * features are sub-pixel - the ink hairline and the hair strands are one to two
 * pixels wide and no sampler resolves them - which reads as noise. The limit is
 * whichever is larger: an absolute height, or a share of the stage, so a tall
 * window still frames a character large enough to read.
 */
const MIN_ZOOM_MODEL_PX = 320;
const MIN_ZOOM_STAGE_SHARE = 0.4;

interface ModelViewerProps {
  parts: MeshPart[];
  /** The colour maps the parts point at, keyed by `MeshPart.texture`. */
  textures: Record<string, PreviewTexture>;
  hiddenParts: string[];
  wireframe: boolean;
  outline: boolean;
  /**
   * Identity of the mod being shown. Framing (centre, radius, up axis) is
   * computed once per mod: a toggle rebuild swaps the geometry but must not
   * move the character or reset the camera.
   */
  frameKey: string;
  className?: string;
}

/** Puts the camera straight in front of the character and keeps it there. */
function CameraRig({ frameKey, radius }: { frameKey: string; radius: number }) {
  const camera = useThree((state) => state.camera);
  const controls = useThree((state) => state.controls) as
    | { target: THREE.Vector3; update: () => void }
    | null;

  useEffect(() => {
    // The group transform centres the model on the origin, so a camera on +Z
    // looks it in the face instead of from the side.
    camera.position.set(0, radius * 0.12, radius * 3.0);
    camera.near = Math.max(radius * NEAR_DEPTH_RATIO, 0.001);
    camera.far = Math.max(radius * FAR_DEPTH_RATIO, 10);
    camera.updateProjectionMatrix();
    controls?.target.set(0, 0, 0);
    controls?.update();
    // Only a different mod re-frames; a rebuild for the same mod leaves the
    // camera, the orbit and the damping state untouched.
  }, [camera, controls, frameKey, radius]);

  return null;
}

export function ModelViewer({
  parts,
  textures,
  hiddenParts,
  wireframe,
  outline,
  frameKey,
  className,
}: ModelViewerProps) {
  // Frame the camera and pick the up axis from the parts that carry the model,
  // so a stray prop (an untextured cloak, a bone-parented accessory authored in
  // another orientation) cannot shrink the character or tip it over.
  //
  // Keyed on the mod, not on `parts`: switching a toggle re-builds the preview,
  // and re-framing then would recentre the character and throw away the user's
  // orbit.
  const { bounds, upAxis } = useMemo(() => {
    const frameParts = framingParts(parts);
    const framed = boundsOf(frameParts);

    // YZZ/ZZZ position buffers are Z-up, but imported Genshin-style mods keep
    // the Y-up layout. Pick the axis that is clearly the height (with a margin,
    // so wide coats and outstretched arms do not flip a normal Z-up model).
    return {
      bounds: framed,
      upAxis: (framed.size.y > framed.size.z * 1.3 ? "y" : "z") as "y" | "z",
    };
  }, [frameKey, parts.length > 0]);

  const { center, radius } = bounds;

  // The stage's height in CSS pixels, tracked so the zoom limit follows a
  // window resize and the docked/expanded switch instead of being frozen at the
  // size the preview happened to mount with.
  const containerRef = useRef<HTMLDivElement>(null);
  const [stageHeight, setStageHeight] = useState(0);
  useEffect(() => {
    const node = containerRef.current;
    if (!node) return;

    setStageHeight(node.clientHeight);
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry) setStageHeight(entry.contentRect.height);
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  // Distance at which the character would shrink to the smallest allowed
  // on-screen height: a perspective camera projects a world height h to
  // h * stageHeight / (2 * d * tan(fov / 2)) pixels, so solving for the target
  // height gives the cap. The world height is the extent on the up axis, after
  // the orientation group has put that axis on world Y.
  const modelHeight = upAxis === "y" ? bounds.size.y : bounds.size.z;
  const framedDistance = radius * Math.hypot(1, 0.12);
  const zoomOutLimit = useMemo(() => {
    if (stageHeight <= 0 || modelHeight <= 0) return radius * 12;
    // Expanded, an absolute floor keeps the character readable; docked, that
    // floor would be most of the stage, so only the share applies and the dolly
    // keeps its travel.
    const smallest =
      stageHeight >= EXPANDED_MIN_STAGE_HEIGHT
        ? Math.max(MIN_ZOOM_MODEL_PX, stageHeight * MIN_ZOOM_STAGE_SHARE)
        : stageHeight * MIN_ZOOM_STAGE_SHARE;
    const distance =
      (modelHeight * stageHeight) /
      (2 * Math.tan(THREE.MathUtils.degToRad(CAMERA_FOV / 2)) * smallest);
    // Never limit inside the distance the preview frames at: a model whose
    // bounding sphere is much larger than its height would otherwise be pushed
    // closer than the camera starts, which would snap on the first update.
    return Math.max(framedDistance, distance);
  }, [framedDistance, modelHeight, radius, stageHeight]);

  // One aim for the whole canvas, rewritten in place each frame, so following
  // the camera costs a quaternion rotation rather than a per-material walk.
  const keyDirection = useMemo(() => KEY_LIGHT.direction.clone(), []);

  // Whatever this build does not point at any more goes back to the GPU driver:
  // a previous mod's atlases, and the variants a toggle switch dropped.
  useEffect(() => {
    const used = new Set<string>();
    for (const part of parts) {
      if (part.texture) used.add(part.texture);
    }
    releaseUnusedTextures(used);
  });

  // ZZZ authors in Unity's left-handed space (+X right, +Y up, +Z forward) while
  // three.js is right-handed: drawing that data as-is mirrors the character,
  // so her left hand lands where her right one belongs. Flipping X on the
  // orientation group is the handedness conversion — three.js flips the winding
  // for a negative-determinant object, so the ink shell and culling stay right.
  // The translation cancels the mirrored centre: `scale` applies to the local
  // point first, then the rotation, so `T = -R·S·center`.
  const orientation =
    upAxis === "y"
      ? {
          rotation: [0, 0, 0] as [number, number, number],
          scale: [-1, 1, 1] as [number, number, number],
          position: [center.x, -center.y, -center.z] as [number, number, number],
        }
      : {
          rotation: [-Math.PI / 2, 0, 0] as [number, number, number],
          scale: [-1, 1, 1] as [number, number, number],
          position: [center.x, -center.z, center.y] as [number, number, number],
        };

  // The ink shell is a *filled* back-face surface, and Wire draws edges only: an
  // ink shell would fill the gaps the wireframe exists to show. Wire never inks.
  const ink = outline && !wireframe;

  return (
    <div
      ref={containerRef}
      className={cn(
        // Studio backdrop: a neutral slate pool behind the character falling
        // away at the edges, light enough that black cloth and dark hair still
        // read as shapes.
        "relative h-[560px] w-full border border-ink-700/90 bg-[radial-gradient(120%_105%_at_34%_24%,#5a6165_0%,#454c50_30%,#2b3135_64%,#14181b_100%)]",
        className,
      )}
    >
      <Canvas
        dpr={[1, 2]}
        // Transparent so the CSS studio gradient behind the canvas shows
        // through: a flat near-black backdrop made dark clothes and hair read
        // as one silhouette.
        gl={{ antialias: true, alpha: true }}
        camera={{
          position: [0, radius * 0.12, radius * 3.0],
          fov: CAMERA_FOV,
          near: Math.max(radius * NEAR_DEPTH_RATIO, 0.001),
          far: Math.max(radius * FAR_DEPTH_RATIO, 10),
        }}
        onCreated={({ gl }) => {
          gl.outputColorSpace = THREE.SRGBColorSpace;
          // No exposure or tone curve: the shader above writes the mod's colour
          // through, so a lit surface shows the texel the mod ships.
        }}
      >
        <CameraRig frameKey={frameKey} radius={radius} />
        <CameraRelativeKey direction={keyDirection} />

        {/* World = T · R · local; the translation moves the rotated centre to
            the origin so orbiting stays centred on the character. */}
        <group
          position={orientation.position}
          rotation={orientation.rotation}
          scale={orientation.scale}
        >
          {parts.map((part, index) => (
            <PartMesh
              key={`${part.name}-${index}`}
              part={part}
              texture={part.texture ? textures[part.texture] ?? null : null}
              visible={!hiddenParts.includes(part.name)}
              wireframe={wireframe}
              ink={ink}
              keyDirection={keyDirection}
            />
          ))}
        </group>

        <OrbitControls
          makeDefault
          enableDamping
          dampingFactor={0.08}
          target={[0, 0, 0]}
          minDistance={radius * MIN_ORBIT_RATIO}
          maxDistance={zoomOutLimit}
        />
      </Canvas>
    </div>
  );
}
