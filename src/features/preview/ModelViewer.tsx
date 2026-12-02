import { useEffect, useMemo, useRef, useState } from "react";
import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { OrbitControls } from "@react-three/drei";
import * as THREE from "three";

import { cn } from "@/lib/cn";
import type { MeshPart } from "@/types/preview";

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
 * A texture the mod ships as a data URL, set up for the way the game samples
 * it: top-left origin (D3D and 3DMigoto agree), wrap addressing (hair, cloth
 * and scales use UVs outside 0..1), and anisotropy for the thin trim seams. The
 * diffuse is sRGB; the baked maps are linear data, not colour.
 */
function textureFromDataUrl(
  url: string,
  maxAnisotropy: number,
  srgb: boolean,
): THREE.Texture {
  const loaded = new THREE.TextureLoader().load(url);
  loaded.colorSpace = srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
  loaded.flipY = false;
  loaded.anisotropy = maxAnisotropy;
  loaded.wrapS = THREE.RepeatWrapping;
  loaded.wrapT = THREE.RepeatWrapping;

  return loaded;
}

/**
 * How the preview should read. `ingame` is the reference-matched shaded look;
 * `diffuse` is the colour-accurate pass - the mod's own texel, unlit, with no
 * tint, ramp or shadow lift; `outline` is that same pass with ink around it;
 * `wire` is the shaded surface with the part topology drawn over it.
 */
export type PreviewMode = "ingame" | "diffuse" | "outline" | "wire";

/**
 * One light rig for the preview, evaluated in the fragment shader instead of
 * three's light loop: the reference's soft-body falloff (a wide brightness
 * gradient with no band edge, highlights kept low-contrast) is not something a
 * PBR light sum with a narrow specular lobe expresses well.
 *
 * The three aim directions are authored in *camera* space — +X right, +Y up,
 * +Z toward the viewer — and rotated into world space by the camera's
 * orientation every frame (`CameraRelativeLights`). The game lights the
 * character relative to the view, so the lit side has to travel with the
 * orbit: pinned to the world, swinging the camera round the model put the
 * visible half in shadow and read as baked studio lights.
 */
const LIGHTING = {
  key: {
    // Viewer's upper left: 35 degrees off the view axis, 30 degrees up, so the
    // left half of the body reads brighter than the right. A light straight
    // down the camera axis lights every visible face equally, which is what
    // reads as "flat".
    direction: new THREE.Vector3(-0.4967, 0.5, 0.7094).normalize(),
    color: new THREE.Color("#f6f1ea"),
    strength: 0.98,
  },
  fill: {
    // Cool, low, from the viewer's right: lifts the shadow side so it keeps its
    // colour instead of going flat, while the ramp still keeps it clearly
    // darker than the lit side.
    direction: new THREE.Vector3(0.6123, -0.1045, 0.7837).normalize(),
    color: new THREE.Color("#93aacd"),
    strength: 0.26,
  },
  shadowLift: {
    // Not a light: how far the crushed bottom of the tone curve is raised for
    // near-black albedo (see the fragment shader). The gamma applied to the
    // mapped colour is 1 - strength * darkness * sky * shape, so this is the
    // most any pixel can be lifted, and a bright pixel is lifted by nothing.
    strength: 0.18,
  },
  rim: {
    // Behind the far side and above the right shoulder: the reference's cool
    // silhouette edge on hair and skin survives every camera angle because the
    // rim is diametrically opposite the view. It multiplies the albedo (see the
    // fragment shader) and is a fraction of the old strength, so it reads as an
    // edge on skin and metal instead of a white outline on everything.
    direction: new THREE.Vector3(0.4414, 0.4695, -0.7647).normalize(),
    color: new THREE.Color("#cfe2ff"),
    strength: 0.18,
  },
} as const;

/**
 * The rig's aim directions in world space for the frame being drawn. The
 * `Vector3`s are shared by every part's material and rewritten in place, so a
 * per-frame update costs three quaternion rotations and no allocation, no
 * material walk and no React render.
 */
interface LightRig {
  key: THREE.Vector3;
  fill: THREE.Vector3;
  rim: THREE.Vector3;
}

/**
 * The two scales a fully shadowed baked texel applies. The ambient terms keep
 * 60% and the ramp's floor 55%; a lit texel keeps all of it. Measured on the
 * shipped atlases: strong enough that under-arm, under-bust and inner-thigh
 * shading reads, weak enough that the same garment keeps one material and the
 * model does not lose its exposure (the mean luminance of the two test mods
 * drops 16% and 11%, against the 29-35% a straight multiply of the same texel
 * gave).
 */
const AMBIENT_FLOOR = 0.60;
const RAMP_FLOOR = 0.55;

/**
 * Soft wrap ramp. One wide, gentle falloff across a 1.24-wide window on
 * normal·light, instead of a crisp terminator with a thin edge: the in-game
 * reference shades skin and cloth as a brightness gradient, with no band edge
 * and no outline of a shadow boundary to read as "hard". The range (0.54 shadow
 * to 1.02 lit) is 1.89:1: enough shaping for skin to read round — the floor is
 * down from 0.58 for exactly that — while the wide window keeps the shadow side
 * a gradient rather than a step. The fill keeps the shadow side coloured instead
 * of flat, and black cloth's remaining form comes from the shadow lift below.
 *
 * It is written inline in the fragment shader because the baked map scales the
 * floor of the same ramp per texel (`ramp` there), and a function would have to
 * take and return that scale for no gain.
 */
const TOON_RAMP = { floor: 0.54, span: 0.48, window: 0.62 } as const;

const TOON_VERTEX_SHADER = /* glsl */ `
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

const TOON_FRAGMENT_SHADER = /* glsl */ `
  uniform sampler2D map;
  uniform float useMap;
  uniform float alphaTest;
  uniform vec3 baseColor;
  uniform vec3 keyDirection;
  uniform vec3 keyColor;
  uniform float keyStrength;
  uniform vec3 fillDirection;
  uniform vec3 fillColor;
  uniform float fillStrength;
  uniform vec3 rimDirection;
  uniform vec3 rimColor;
  uniform float rimStrength;
  uniform float shadowLiftStrength;
  uniform float specular;
  uniform sampler2D lightMap;
  uniform float useLightMap;
  uniform sampler2D materialMap;
  uniform float useMaterialMap;

  varying vec2 vUv;
  varying vec3 vWorldNormal;
  varying vec3 vViewOffset;

  // The exposure and the neutral curve are applied in this pass, not in the
  // resolve: the render target is an 8-bit sRGB buffer, so the scene pass has
  // to write display values (see PreviewRenderer). Three only injects this
  // chunk when the material is tone mapped *and* the frame is drawn straight to
  // the canvas, which is exactly the case this shader no longer wants - the
  // material turns tone mapping off and the curve is called explicitly below.
  #include <tonemapping_pars_fragment>

  void main() {
    vec4 texel = useMap > 0.5 ? texture2D(map, vUv) : vec4(baseColor, 1.0);
    // Masks on hair, lace and leaves are binary in the game's shader; a cutout
    // test reproduces them without sorting transparent cards.
    if (useMap > 0.5 && texel.a < alphaTest) discard;

    vec3 albedo = texel.rgb;
    // ZZZ meshes are rendered double sided and are not consistently wound;
    // flipping the normal on back faces keeps the lit side lit.
    vec3 normal = normalize(vWorldNormal);
    if (!gl_FrontFacing) normal = -normal;
    vec3 viewDir = normalize(vViewOffset);

    // The mods ship the game's own baked maps, and the preview samples the
    // channels the game's shader uses. Which channel carries what was measured
    // on shipped atlases, not assumed (docs/preview-fidelity/baked-shadow):
    //   LightMap   A is constant 1.0 everywhere; R is constant on one atlas and
    //              a dim wash on the other; B is a near-binary mask. G is the
    //              only channel with a continuous value over the whole body.
    //   MaterialMap A is constant 1.0; G is high on trim (buckles, spikes, gold
    //              tips) and near zero on cloth and skin, and it is the channel
    //              that separates metal from cloth by a wide margin.
    // With no map the sample is 1.0 and both scales below are exactly 1.0, so a
    // part without baked maps keeps the previous shading bit for bit.
    float baked = useLightMap > 0.5 ? clamp(texture2D(lightMap, vUv).g, 0.0, 1.0) : 1.0;
    // What the bake says about a texel: a dark texel is in shadow. Two gentle
    // scales carry it -- the ambient/fill terms lose more than the ramp's floor,
    // and the floor loses more than the lit top -- so a shadowed region reads
    // darker and rounder without the garment changing material or the model
    // losing its exposure. The floors keep cloth that the atlas paints black
    // from collapsing (dark leather keeps the form the shadow-lift gives it).
    float ambientScale = mix(${AMBIENT_FLOOR}, 1.0, baked);
    float floorScale = mix(${RAMP_FLOOR}, 1.0, baked);
    // Cloth and skin stop sharing the trim's highlight: the mask leaves a
    // tenth of it where the material is matte (0.10) and 2.3x the old single
    // strength on metal trim. The highlight is still a multiplier on the
    // albedo, so it cannot add light of its own, and the measured peak stays
    // under the ceiling (see docs/preview-fidelity/baked-shadow). With no map
    // the mask is exactly 1.0 and the highlight keeps its old strength.
    float materialMask =
      useMaterialMap > 0.5 ? 0.10 + 2.20 * texture2D(materialMap, vUv).g : 1.0;

    float ndlKey = dot(normal, keyDirection);
    // The ramp's floor is its ambient side. Scaling it per texel is what makes
    // a crease read as shadow rather than as a dimmer material: the lit top of
    // the ramp keeps its exposure while the shadow side drops.
    float litSide = smoothstep(${-TOON_RAMP.window}, ${TOON_RAMP.window}, ndlKey);
    float ramp = ${TOON_RAMP.floor} * floorScale + ${TOON_RAMP.span} * litSide;
    float key = ramp * keyStrength;

    // Fill and rim are deliberately un-stepped: a second hard terminator is
    // what makes naive toon shaders look plastic.
    float fill = smoothstep(-0.25, 0.55, dot(normal, fillDirection)) * fillStrength;
    float fresnel = 1.0 - clamp(dot(normal, viewDir), 0.0, 1.0);
    float rimFacing = smoothstep(-0.1, 0.6, dot(normal, rimDirection));
    float rim = pow(fresnel, 2.0) * mix(0.25, 1.0, rimFacing) * rimStrength;

    // One restrained highlight so metal trim catches the key without turning
    // cloth or skin glossy.
    vec3 halfway = normalize(keyDirection + viewDir);
    float spec = pow(clamp(dot(normal, halfway), 0.0, 1.0), 48.0) * specular
      * materialMask * ambientScale * smoothstep(0.0, 0.35, ndlKey);

    // Rim and highlight *modulate* the albedo instead of being added to it: an
    // added term ignores what the surface is, so every silhouette -- black
    // cloth, hair, metal trim -- was driven towards white at the grazing angles
    // where the fresnel term peaks. Modulated, the same rig keeps a cool edge
    // on skin and catches on metal while dark cloth stays dark, and the sum
    // over the whole rig stays under the tonemapper's white.
    // The key's occlusion is already in the ramp above; the ambient terms are
    // multiplied here, so a crease loses its fill and its rim before its key.
    vec3 color = albedo
      * (keyColor * key
        + fillColor * fill * ambientScale
        + rimColor * rim * mix(1.0, ambientScale, 0.5)
        + keyColor * spec);

    // Black leather and stockings have almost no albedo for the key to catch, so
    // once the rim stopped adding its view-dependent lift their folds, seams
    // and silhouette collapsed into one flat hole. The replacement cannot be
    // additive light: the neutral tone map subtracts the darkest channel, which
    // (measured) cancels a small fill on saturated near-black material -- +0.022
    // of linear ambient moved a stocking pixel by 1/255. So the lift is applied
    // after the curve, as a gamma that raises the crushed floor and leaves 1.0
    // where it is (it cannot clip anything). Three factors gate it, none of them
    // view-dependent, so the grazing-angle halo cannot come back through it:
    //   darkness  how far the albedo is from white -> a bright pixel does not
    //             move at all;
    //   sky       the world-space normal, top-facing more than down-facing;
    //   shape     the same key ramp as everything else, so lit leather lifts
    //             more than shadowed leather and the shaping survives the lift.
    // The gamma is clamped below 1 by construction, so this can only lift. It
    // is deliberately NOT gated by the baked occlusion: the point of the lift is
    // that near-black leather keeps its folds, and multiplying it away left the
    // shadow side of a black outfit flat.
    float albedoLuma = dot(albedo, vec3(0.2126, 0.7152, 0.0722));
    float darkWeight = pow(clamp(1.0 - albedoLuma, 0.0, 1.0), 2.0);
    float sky = 0.60 + 0.40 * smoothstep(-0.25, 0.85, normal.y);
    float shape = 0.55 + 0.45 * smoothstep(0.55, 1.0, ramp);
    float shadowLift = 1.0 - shadowLiftStrength * (darkWeight * sky * shape);

    gl_FragColor = vec4(color, 1.0);
    // The display transform: the exposure and the neutral curve, then the shadow
    // lift - the order the shipped direct render used, and the order the lift's
    // own note above assumes ("applied after the curve", as a gamma that raises
    // the crushed floor of the *display* image). Running it here instead of in
    // the resolve is what keeps the target and the canvas paths identical: the
    // shipped build ran the lift before the curve when a target was in play, so
    // the same scene could read two different ways depending on the window size.
    // The output encode is left to the colorspace chunk, which the renderer
    // compiles as the sRGB transfer for the canvas and as the identity for the
    // target - whose sRGB format encodes on the write, exactly as the canvas does.
    gl_FragColor.rgb = NeutralToneMapping(gl_FragColor.rgb);
    gl_FragColor.rgb = pow(gl_FragColor.rgb, vec3(shadowLift));
    #include <colorspace_fragment>
  }
`;

/** Vertical field of view of the preview camera, in degrees. */
const CAMERA_FOV = 38;
/**
 * A stage at least this tall is the expanded preview. The docked stage is the
 * panel's fixed 16:10 box, a few hundred pixels tall, while the expanded stage
 * fills a window whose minimum height is 700, so this separates them with room
 * to spare without the viewer having to be told which one it is in.
 */
const EXPANDED_MIN_STAGE_HEIGHT = 600;
/**
 * The most pixels the supersampled target may hold, colour only. The target is
 * an 8-bit sRGB buffer, so three allocates a four-byte resolve texture, a
 * four-byte-per-sample colour renderbuffer for the two samples, and a 24-bit
 * depth renderbuffer (four bytes per pixel, two samples on this path) - twenty
 * bytes per target pixel, against thirty-two for the RGBA16F it replaces. At
 * nine and a half megapixels that is a 190 MB ceiling, or 152 MB by the release
 * notes' convention, which counts the depth buffer once; the old half-float
 * 6 Mpx budget cost 168 MB the same way.
 *
 * The raise from 6 Mpx is what lets the owner's window - 2234x1161 CSS at 125%
 * display scaling, so a 2792x1451 = 4.05 Mpx drawing buffer - take 1.5x:
 * 4.05 * 2.25 = 9.11 Mpx of target, inside the budget, where the old budget
 * skipped straight to a direct 1x render. 2x there would be 16.2 Mpx.
 */
const TARGET_PIXEL_BUDGET = 9_500_000;
/** Supersample steps, in order; 1 renders straight to the canvas instead. */
const SUPERSAMPLE_STEPS = [2, 1.5, 1] as const;
/**
 * The smallest the character may get on screen in the expanded preview. Below
 * this the model's own features are sub-pixel - at ~200 px tall the ink hairline
 * and the hair strands are one to two pixels wide and no sampler resolves them -
 * which is the noise the owner reported when zooming out. The limit is whichever
 * is larger: an absolute height, or a share of the stage, so a tall window still
 * frames a character large enough to read.
 *
 * Docked, only the share applies. That stage is a few hundred pixels tall, so an
 * absolute 320 px floor would be 80% of it and leave a couple of percent of
 * dolly travel; the docked preview keeps a usable range and carries the noise
 * that comes with it (measured in docs/preview-fidelity/baked-shadow).
 */
const MIN_ZOOM_MODEL_PX = 320;
const MIN_ZOOM_STAGE_SHARE = 0.4;
const OUTLINE_COLOR = "#151a21";
/** CSS pixels. The reference ink is a hairline: ~1.2 px at a 1080-wide stage. */
const OUTLINE_THICKNESS = 1.25;
/** Masked parts (hair, lace) drop the shell over transparent texels too. */
const OUTLINE_ALPHA_TEST = 0.5;
/** A part with no colour map is drawn in a neutral clay, as before. */
const UNTEXTURED_COLOR = "#9aa3ad";
/** Restrained: cloth and skin stay matte, only metal catches a highlight. */
const SPECULAR_STRENGTH = 0.09;
/** The wire overlay: the shipped light line, drawn on top of the surface. */
const WIRE_COLOR = "#c8d2dc";
const WIRE_OPACITY = 0.85;
/** Kept dark enough that a black outfit still separates from the backdrop. */
const BACKDROP =
  "relative h-[560px] w-full border border-ink-700/90 bg-[radial-gradient(120%_105%_at_34%_24%,#5a6165_0%,#454c50_30%,#2b3135_64%,#14181b_100%)]";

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

  // Same reason as the toon shader: the ink is drawn into the 8-bit sRGB
  // target as well, so it has to carry its own display transform.
  #include <tonemapping_pars_fragment>

  void main() {
    // Cutout parts must drop the shell's transparent texels too, otherwise the
    // outline would trace every hair card's quad instead of the hair.
    if (hasMap > 0.5 && texture2D(map, vUv).a < alphaTest) discard;

    gl_FragColor = vec4(color, 1.0);
    // The ink is a flat colour with no shadow lift, so only the curve runs here.
    // Same order as the surface: the ink cannot be lifted, and the lift could
    // only be reached after the curve anyway.
    gl_FragColor.rgb = NeutralToneMapping(gl_FragColor.rgb);
    #include <colorspace_fragment>
  }
`;

interface PartOutlineProps {
  geometry: THREE.BufferGeometry;
  visible: boolean;
  /** The part's diffuse, so cutout cards keep their mask. */
  map: THREE.Texture | null;
  hasMap: boolean;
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
        // The ink carries its own exposure and curve (see the shader), so the
        // renderer must not add a second one on the canvas path - the same
        // shader source then serves the target and the canvas, and differs only
        // in the output encode the renderer compiles in.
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
 * Keeps the camera-space rig aimed at the viewer: once per frame the three
 * directions are rotated by the camera's orientation, in place, so every
 * material's uniforms already hold the world-space aim for this frame.
 */
function CameraRelativeLights({ rig }: { rig: LightRig }) {
  const camera = useThree((state) => state.camera);

  useFrame(() => {
    // The camera orbits the character at the origin, so its orientation alone
    // gives the view axis: rotating the camera-space rig by the camera's
    // quaternion puts its +Z lobe on the viewer's side and its -Z lobe on the
    // far side at any azimuth, elevation or zoom.
    rig.key.copy(LIGHTING.key.direction).applyQuaternion(camera.quaternion);
    rig.fill.copy(LIGHTING.fill.direction).applyQuaternion(camera.quaternion);
    rig.rim.copy(LIGHTING.rim.direction).applyQuaternion(camera.quaternion);
  });

  return null;
}

interface PartMeshProps {
  part: MeshPart;
  visible: boolean;
  mode: PreviewMode;
  /** Inked silhouette, already decided by the mode and the panel switch. */
  ink: boolean;
  /** Shared, rewritten every frame by `CameraRelativeLights`. */
  rig: LightRig;
}

function PartMesh({ part, visible, mode, ink, rig }: PartMeshProps) {
  // Rust leaves `uvs` empty when no texcoord buffer matched the mesh; mapping
  // the texture anyway would paint the whole part with a single texel.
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

  const texture = useMemo(
    () =>
      part.texture ? textureFromDataUrl(part.texture, maxAnisotropy, true) : null,
    [part.texture, maxAnisotropy],
  );
  // The baked maps, when the mod ships them beside the diffuse. Linear, and
  // sampled with the same UVs: they are authored in the diffuse's UV space.
  const lightTexture = useMemo(
    () =>
      part.lightMap ? textureFromDataUrl(part.lightMap, maxAnisotropy, false) : null,
    [part.lightMap, maxAnisotropy],
  );
  const materialTexture = useMemo(
    () =>
      part.materialMap
        ? textureFromDataUrl(part.materialMap, maxAnisotropy, false)
        : null,
    [part.materialMap, maxAnisotropy],
  );

  useEffect(
    () => () => {
      texture?.dispose();
      lightTexture?.dispose();
      materialTexture?.dispose();
    },
    [texture, lightTexture, materialTexture],
  );

  const usesMap = hasUvs && texture !== null;
  const usesLightMap = hasUvs && lightTexture !== null;
  const usesMaterialMap = hasUvs && materialTexture !== null;
  // A cutout mod drops transparent texels with one threshold everywhere: the
  // surface and the ink shell that shares its mask.
  const alphaTest = part.hasAlpha && usesMap ? OUTLINE_ALPHA_TEST : 0;

  // The surface. In-Game and Wire both shade the albedo; Diffuse and Outline
  // are the unlit pass that hands the authored texel through untouched.
  const material = useMemo(() => {
    if (mode === "diffuse" || mode === "outline") {
      // Unlit: the raw albedo, no ramp or rim, for checking what the mod ships.
      return new THREE.MeshBasicMaterial({
        map: usesMap ? texture ?? undefined : undefined,
        color: usesMap ? "#ffffff" : UNTEXTURED_COLOR,
        alphaTest,
        side: THREE.DoubleSide,
        // Display the texture as authored instead of re-exposing it.
        toneMapped: false,
      });
    }

    return new THREE.ShaderMaterial({
      side: THREE.DoubleSide,
      // See the fragment shader: the exposure and the curve are applied there,
      // so the renderer must not add a second pass of them on the canvas path -
      // which also stops three from injecting the tone mapping chunk twice.
      toneMapped: false,
      uniforms: {
        map: { value: usesMap ? texture : null },
        useMap: { value: usesMap ? 1 : 0 },
        alphaTest: { value: alphaTest },
        baseColor: { value: new THREE.Color(UNTEXTURED_COLOR) },
        // Shared world-space aims, rotated into this frame's camera basis by
        // `CameraRelativeLights`.
        keyDirection: { value: rig.key },
        keyColor: { value: LIGHTING.key.color },
        keyStrength: { value: LIGHTING.key.strength },
        fillDirection: { value: rig.fill },
        fillColor: { value: LIGHTING.fill.color },
        fillStrength: { value: LIGHTING.fill.strength },
        rimDirection: { value: rig.rim },
        rimColor: { value: LIGHTING.rim.color },
        rimStrength: { value: LIGHTING.rim.strength },
        // No direction and no per-frame update: a floor only dark albedo can
        // use, applied after the tone curve.
        shadowLiftStrength: { value: LIGHTING.shadowLift.strength },
        // Baked occlusion and material response, straight from the mod.
        lightMap: { value: usesLightMap ? lightTexture : null },
        useLightMap: { value: usesLightMap ? 1 : 0 },
        materialMap: { value: usesMaterialMap ? materialTexture : null },
        useMaterialMap: { value: usesMaterialMap ? 1 : 0 },
        // Restrained: cloth and skin stay matte, only metal catches a
        // low-contrast highlight that rides on the albedo.
        specular: { value: SPECULAR_STRENGTH },
      },
      vertexShader: TOON_VERTEX_SHADER,
      fragmentShader: TOON_FRAGMENT_SHADER,
    });
  }, [mode, texture, usesMap, alphaTest, rig, lightTexture, usesLightMap, materialTexture, usesMaterialMap]);

  useEffect(() => () => material.dispose(), [material]);

  // Wire only: a light overlay of raw triangle edges onto the shaded surface
  // above, so the texture's colour stays visible between and under the lines.
  // A wireframe cannot sample the albedo itself, which is why it rides on the
  // shaded pass instead of replacing it. Transparent, no depth write, so the
  // lines blend with the surface and the far side stays hidden behind it - and
  // the ink shell is skipped in this mode, since it would cover the surface the
  // colour is meant to show through. Nothing is allocated unless Wire is on.
  const wireMaterial = useMemo(
    () =>
      mode === "wire"
        ? new THREE.MeshBasicMaterial({
            color: WIRE_COLOR,
            wireframe: true,
            transparent: true,
            opacity: WIRE_OPACITY,
            side: THREE.DoubleSide,
            toneMapped: false,
            depthWrite: false,
          })
        : null,
    [mode],
  );

  useEffect(() => () => wireMaterial?.dispose(), [wireMaterial]);

  return (
    <mesh geometry={geometry} material={material} visible={visible}>
      {wireMaterial ? (
        <mesh geometry={geometry} material={wireMaterial} />
      ) : null}
      {ink ? (
        <PartOutline
          geometry={geometry}
          visible={visible}
          map={usesMap ? texture : null}
          hasMap={usesMap}
          alphaTest={OUTLINE_ALPHA_TEST}
        />
      ) : null}
    </mesh>
  );
}

const SUPERSAMPLE_VERTEX_SHADER = /* glsl */ `
  varying vec2 vUv;

  void main() {
    vUv = uv;
    // A full-screen triangle pair: position is already clip space.
    gl_Position = vec4(position.xy, 0.0, 1.0);
  }
`;

const SUPERSAMPLE_FRAGMENT_SHADER = /* glsl */ `
  uniform sampler2D source;
  varying vec2 vUv;

  void main() {
    // One bilinear tap at the output pixel's centre. With the source exactly
    // twice the size, that centre lands on the corner shared by four source
    // texels, so bilinear returns their mean: the box filter, for one fetch.
    // At 1.5x it is a slightly wider tent, which only softens a little more.
    // The source is an sRGB texture, so the hardware has already decoded it:
    // the average happens in linear light, which is where a box filter belongs.
    gl_FragColor = texture2D(source, vUv);
    // The scene pass applied the exposure and the curve before writing into the
    // target, so only the output encode is left, and the renderer compiles that
    // in for the canvas.
    #include <colorspace_fragment>
  }
`;

/**
 * The supersample factor whose target stays inside `TARGET_PIXEL_BUDGET`, or 1
 * when even 1.5x would not fit - in which case the preview draws straight to
 * the canvas as it always did and allocates nothing extra.
 */
function supersampleFactor(bufferPixels: number): number {
  for (const factor of SUPERSAMPLE_STEPS) {
    if (bufferPixels * factor * factor <= TARGET_PIXEL_BUDGET) return factor;
  }
  return 1;
}

/**
 * Draws the frame. In the expanded preview the scene goes into a target at
 * `factor` times the drawing buffer and a single bilinear tap resolves it (see
 * the resolve shader); when the factor is 1, or docked, the scene is drawn
 * straight to the canvas and nothing extra is allocated. R3F stops its own
 * render loop as soon as a frame callback has a priority above zero, so this is
 * the only place a frame is drawn.
 *
 * The target is an 8-bit sRGB buffer, not the half-float it used to be: an
 * sRGB8_ALPHA8 texture is four bytes per pixel rather than eight, and the
 * hardware performs the same encode on the write that the canvas gets from
 * `colorspace_fragment`, so the target holds display-referred bytes without a
 * shader-side transfer. The scene pass therefore applies the exposure and the
 * tone curve itself; the resolve is then a pure bilinear tap that samples the
 * decoded (linear) value and re-encodes for the canvas - which is also what
 * makes the target path bit-comparable with the direct one, including for the
 * unlit modes, whose materials deliberately do not tone map.
 */
function PreviewRenderer({ stageHeight }: { stageHeight: number }) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const camera = useThree((state) => state.camera);

  const { target, quadScene, quadCamera, quadMaterial } = useMemo(() => {
    const target = new THREE.WebGLRenderTarget(1, 1, {
      // The 8-bit sRGB format: three picks SRGB8_ALPHA8 from this and the
      // hardware encodes on the write and decodes on the resolve's sample.
      colorSpace: THREE.SRGBColorSpace,
      depthBuffer: true,
      stencilBuffer: false,
      // Multisampling is free on this path: three resolves the samples when the
      // target is unbound, so geometry edges get MSAA coverage on top of the
      // supersampled resolve.
      samples: 2,
    });
    // Bilinear is the whole resolve: at exactly 2x the output pixel centre
    // lands on the corner shared by four source texels and returns their mean.
    target.texture.minFilter = THREE.LinearFilter;
    target.texture.magFilter = THREE.LinearFilter;
    target.texture.generateMipmaps = false;

    const quadMaterial = new THREE.ShaderMaterial({
      uniforms: { source: { value: target.texture } },
      vertexShader: SUPERSAMPLE_VERTEX_SHADER,
      fragmentShader: SUPERSAMPLE_FRAGMENT_SHADER,
      // The target already holds tone-mapped display values, so the resolve is
      // only the filter plus the encode the renderer compiles in for the canvas.
      toneMapped: false,
      depthTest: false,
      depthWrite: false,
    });

    const quadScene = new THREE.Scene();
    quadScene.add(new THREE.Mesh(new THREE.PlaneGeometry(2, 2), quadMaterial));
    const quadCamera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);

    return { target, quadScene, quadCamera, quadMaterial };
  }, []);

  useEffect(
    () => () => {
      target.dispose();
      quadMaterial.dispose();
      quadScene.traverse((object) => {
        if (object instanceof THREE.Mesh) object.geometry.dispose();
      });
    },
    [target, quadMaterial, quadScene],
  );

  const expanded = stageHeight >= EXPANDED_MIN_STAGE_HEIGHT;

  useFrame(() => {
    const bufferWidth = gl.domElement.width;
    const bufferHeight = gl.domElement.height;
    const factor = expanded ? supersampleFactor(bufferWidth * bufferHeight) : 1;

    if (factor <= 1) {
      // Drop the target's storage rather than holding a large allocation for a
      // path this frame does not take.
      if (target.width !== 1 || target.height !== 1) target.setSize(1, 1);
      gl.setRenderTarget(null);
      gl.render(scene, camera);
      return;
    }

    const width = Math.max(1, Math.round(bufferWidth * factor));
    const height = Math.max(1, Math.round(bufferHeight * factor));
    if (target.width !== width || target.height !== height) target.setSize(width, height);

    gl.setRenderTarget(target);
    gl.render(scene, camera);
    gl.setRenderTarget(null);
    gl.render(quadScene, quadCamera);
  }, 1);

  return null;
}

interface ModelViewerProps {
  parts: MeshPart[];
  hiddenParts: string[];
  /** Legacy switches, kept for callers that predate the view-mode picker. */
  wireframe: boolean;
  outline: boolean;
  /**
   * The render mode. Omitted means the legacy `wireframe`/`outline` switches
   * still decide the pass; the panel can pass a mode once its picker exists.
   */
  mode?: PreviewMode;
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
    camera.near = Math.max(radius / 1000, 0.001);
    camera.far = Math.max(radius * 60, 10);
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
  hiddenParts,
  wireframe,
  outline,
  mode,
  frameKey,
  className,
}: ModelViewerProps) {
  // Frame the camera and pick the up axis from the parts that carry the model,
  // so a stray prop (an untextured cloak, a bone-parented accessory authored in
  // another orientation) cannot shrink the character or tip it over.
  //
  // Keyed on the mod, not on `parts`: switching a toggle re-builds the preview,
  // and re-framing then would recentre the character and throw away the user's
  // orbit. The `parts.length > 0` term only lets the first non-empty build
  // frame a mod whose preview arrived after an empty one.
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

  // One rig for the whole canvas. The three world-space aims are shared by
  // every part's material and rewritten in place each frame, so following the
  // camera costs three quaternion rotations rather than a per-material walk.
  const rig = useMemo<LightRig>(
    () => ({
      key: LIGHTING.key.direction.clone(),
      fill: LIGHTING.fill.direction.clone(),
      rim: LIGHTING.rim.direction.clone(),
    }),
    [],
  );

  const orientation =
    upAxis === "y"
      ? { rotation: [0, 0, 0] as [number, number, number], position: [-center.x, -center.y, -center.z] as [number, number, number] }
      : { rotation: [-Math.PI / 2, 0, 0] as [number, number, number], position: [-center.x, -center.z, center.y] as [number, number, number] };

  const activeMode: PreviewMode =
    mode ?? (wireframe ? "wire" : "ingame");

  // The ink shell is a *filled* back-face surface. In wire mode it would cover
  // the shaded surface the wires are meant to show, so Wire never inks it.
  //
  // The panel's Outline switch still gates ink in the reference-matched mode;
  // the explicit `outline` mode always inks.
  const ink =
    activeMode === "outline" ||
    (activeMode === "ingame" && outline);

  return (
    <div
      ref={containerRef}
      className={cn(
        // Studio backdrop, matched to the reference renders: neutral slate
        // pool behind the character, falling to near-black with a soft vignette.
        // Neutral enough not to tint the textures, light enough that black hair
        // and dark cloth still read as shapes.
        BACKDROP,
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
          near: Math.max(radius / 1000, 0.001),
          far: Math.max(radius * 60, 10),
        }}
        onCreated={({ gl }) => {
          gl.outputColorSpace = THREE.SRGBColorSpace;
          // No renderer tone curve is set: every material turns tone mapping off
          // and the shaded shaders apply `NeutralToneMapping` themselves, so the
          // renderer's curve would be read by nothing (saturated cloth keeps its
          // colour instead of bleaching out the way ACES would, and the key ramp
          // already sets the contrast). The exposure is still the renderer's -
          // three hands `toneMappingExposure` to those shaders.
          // 0.85 keeps lit cloth near the reference's highlight level instead
          // of clipping: with the whole rig's sum under 1.33 for a white
          // albedo, the tone mapper's shoulder tops out around 245, so no
          // surface reaches white (measured peak 228-232 on the test mods).
          gl.toneMappingExposure = 0.85;
        }}
      >
        <CameraRig frameKey={frameKey} radius={radius} />
        <CameraRelativeLights rig={rig} />

        {/* World = T · R · local; the translation moves the rotated centre to
            the origin so orbiting stays centred on the character. */}
        <group position={orientation.position} rotation={orientation.rotation}>
          {parts.map((part, index) => (
            <PartMesh
              key={`${part.name}-${index}`}
              part={part}
              visible={!hiddenParts.includes(part.name)}
              mode={activeMode}
              ink={ink}
              rig={rig}
            />
          ))}
        </group>

        <PreviewRenderer stageHeight={stageHeight} />

        <OrbitControls
          makeDefault
          enableDamping
          dampingFactor={0.08}
          target={[0, 0, 0]}
          minDistance={radius * 0.35}
          maxDistance={zoomOutLimit}
        />
      </Canvas>
    </div>
  );
}