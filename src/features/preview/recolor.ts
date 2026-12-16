import * as THREE from "three";

import type { RecolorSpec, ShadingMode } from "@/types/preview";

/**
 * Unified preview shader extension for `MeshStandardMaterial`:
 *
 * 1. **Modding Studio recolour (`StudioSliders/recolor.hlsl`)** applied in
 *    **sRGB space** (matching the game's D3D11 UAV pass, instead of linear space
 *    where contrast midpoints and ramps washed out pale colours).
 * 2. **Instant shading mode switch** (`studio` / `anime` / `flat`) driven by a
 *    single uniform (`previewShadingMode`), so switching styles or wireframe
 *    requires zero shader recompilation and preserves recolouring identically.
 *    - `0` (`studio`): physically-based 3-point softbox lighting + subtle rim
 *      separation so dark fabrics never disappear into the backdrop.
 *    - `1` (`anime`): stylized HoYoverse/WuWa-inspired smooth cel wrap with a
 *      warm-tinted shadow shift (keeping skin lively rather than muddy grey)
 *      and crisp Fresnel silhouette rim light.
 *    - `2` (`flat`): pure unlit diffuse + recolour inspection.
 */
const PREVIEW_SHADER_COMMON = /* glsl */ `
  uniform float previewUseRecolor;
  // A = mode, hue, saturation, lightness
  // B = strength, contrast, shadow R, shadow G
  // C = shadow B, highlight R, highlight G, highlight B
  uniform vec4 previewRecolorA;
  uniform vec4 previewRecolorB;
  uniform vec4 previewRecolorC;
  // 0 = studio PBR, 1 = anime cel, 2 = flat unlit
  uniform float previewShadingMode;
  // 1 when a GPU-compressed normal map lacks a blue channel (BC5 / flat-B BC7)
  // and tangent-space Z must be reconstructed from X and Y on the GPU.
  uniform float previewRebuildNormalZ;
  // 1 when a GPU-compressed diffuse map carries alpha cutouts / alpha-0 UV
  // gutters and needs shader-side border halo bleed (equivalent to CPU harden_alpha).
  uniform float previewCompressedAlpha;
  uniform vec2 previewTexelSize;

  vec3 previewLinearToSrgb(vec3 c) {
    vec3 clamped = max(c, vec3(0.0));
    vec3 lo = clamped * 12.92;
    vec3 hi = 1.055 * pow(clamped, vec3(1.0 / 2.4)) - 0.055;
    return mix(lo, hi, step(vec3(0.0031308), clamped));
  }

  vec3 previewSrgbToLinear(vec3 c) {
    vec3 clamped = clamp(c, 0.0, 1.0);
    vec3 lo = clamped / 12.92;
    vec3 hi = pow((clamped + 0.055) / 1.055, vec3(2.4));
    return mix(lo, hi, step(vec3(0.04045), clamped));
  }

  vec3 previewWheel(float h) {
    return clamp(abs(fract(h + vec3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
  }

  vec3 previewRemap(vec3 v, float a) {
    return a < 0.0 ? v * (1.0 + a) : mix(v, vec3(1.0), a);
  }

  vec3 previewRecoloredLinear(vec3 linearSource) {
    vec3 rgb = clamp(previewLinearToSrgb(linearSource), 0.0, 1.0);
    vec3 offset = previewRecolorA.yzw * 2.0 - 1.0;
    float contrast = exp2((previewRecolorB.y - 0.5) * 4.0);
    vec3 result;

    if (previewRecolorA.x < 0.5) {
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
        (light + (previewWheel(hue) - 0.5) * (1.0 - abs(2.0 * light - 1.0)) * saturation - 0.5)
          * contrast + 0.5,
        0.0,
        1.0
      );
    } else {
      float luminance = clamp((dot(rgb, vec3(0.2126, 0.7152, 0.0722)) - 0.5) * contrast + 0.5, 0.0, 1.0);
      vec3 tint = mix(vec3(1.0), previewWheel(previewRecolorA.y), previewRecolorA.z);
      result = previewRecolorA.x < 1.5
        ? luminance * tint
        : (luminance <= 0.5
          ? mix(vec3(previewRecolorB.z, previewRecolorB.w, previewRecolorC.x), tint, luminance * 2.0)
          : mix(tint, previewRecolorC.yzw, luminance * 2.0 - 1.0));
      result = previewRemap(result, offset.z);
    }

    vec3 blendedSrgb = clamp(mix(rgb, result, previewRecolorB.x), 0.0, 1.0);
    return previewSrgbToLinear(blendedSrgb);
  }
`;

const MAP_FRAGMENT_EXT = /* glsl */ `
  #include <map_fragment>
  #ifdef USE_MAP
    if (previewCompressedAlpha > 0.5 && diffuseColor.a < 0.95) {
      // GPU-side border hardening + 1.5-texel island colour bleed for native
      // compressed DDS cutouts, eliminating dotted UV seams and dark fringes
      // without decompressing 4K/8K BC7 atlases on the CPU.
      vec2 stepUv = clamp(max(previewTexelSize, fwidth(vMapUv) * 0.75), previewTexelSize, previewTexelSize * 8.0);
      vec3 sumRgb = vec3(0.0);
      float hits = 0.0;
      vec4 s;
      s = texture2D(map, vMapUv + vec2( stepUv.x, 0.0)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      s = texture2D(map, vMapUv + vec2(-stepUv.x, 0.0)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      s = texture2D(map, vMapUv + vec2(0.0,  stepUv.y)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      s = texture2D(map, vMapUv + vec2(0.0, -stepUv.y)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      vec2 diag = stepUv * 1.45;
      s = texture2D(map, vMapUv + vec2( diag.x,  diag.y)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      s = texture2D(map, vMapUv + vec2(-diag.x,  diag.y)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      s = texture2D(map, vMapUv + vec2( diag.x, -diag.y)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      s = texture2D(map, vMapUv + vec2(-diag.x, -diag.y)); if (s.a >= 0.5) { sumRgb += s.rgb; hits += 1.0; }
      if (hits > 0.0) {
        vec3 bleed = sumRgb / hits;
        if (diffuseColor.a < 0.5) {
          diffuseColor.rgb = bleed;
        } else {
          diffuseColor.rgb = mix(bleed, diffuseColor.rgb, smoothstep(0.5, 0.95, diffuseColor.a));
        }
        diffuseColor.a = 1.0;
      } else {
        diffuseColor.a = diffuseColor.a >= 0.5 ? 1.0 : 0.0;
      }
    }
  #endif
  if (previewUseRecolor > 0.5) diffuseColor.rgb = previewRecoloredLinear(diffuseColor.rgb);
`;

const NORMAL_MAP_FRAGMENT = /* glsl */ `
  #ifdef USE_NORMALMAP_OBJECTSPACE
    normal = texture2D( normalMap, vNormalMapUv ).xyz * 2.0 - 1.0;
    #ifdef FLIP_SIDED
      normal = - normal;
    #endif
    #ifdef DOUBLE_SIDED
      normal = normal * faceDirection;
    #endif
    normal = normalize( normalMatrix * normal );
  #elif defined( USE_NORMALMAP_TANGENTSPACE )
    vec3 mapN = texture2D( normalMap, vNormalMapUv ).xyz * 2.0 - 1.0;
    if (previewRebuildNormalZ > 0.5) {
      mapN.z = sqrt(max(0.0, 1.0 - dot(mapN.xy, mapN.xy)));
    }
    mapN.xy *= normalScale;
    normal = normalize( tbn * mapN );
  #elif defined( USE_BUMPMAP )
    normal = perturbNormalArb( - vViewPosition, normal, dHdxy_fwd(), faceDirection );
  #endif
`;

const SHADING_POST_FRAGMENT = /* glsl */ `
  #include <opaque_fragment>
  {
    vec3 viewDir = normalize(vViewPosition);
    vec3 nrm = normalize(normal);
    float ndv = clamp(dot(nrm, viewDir), 0.0, 1.0);

    if (previewShadingMode > 1.5) {
      // Flat / unlit inspection: show pure albedo (with recolour applied).
      gl_FragColor = vec4(diffuseColor.rgb, diffuseColor.a);
    } else if (previewShadingMode > 0.5) {
      // Anime / cel shading: smooth 2-band terminator from a fixed camera-upper-left
      // key direction, warm shadow bounce (avoids grey muddy skin), and crisp rim.
      vec3 keyDir = normalize(vec3(-0.42, 0.58, 0.70));
      float ndl = dot(nrm, keyDir);
      float band = smoothstep(-0.14, 0.22, ndl);
      // Warm-shifted shadow tone so anime skin and cloth keep rich saturation.
      vec3 shadowColor = diffuseColor.rgb * vec3(0.66, 0.58, 0.62);
      vec3 litColor = diffuseColor.rgb * 1.06;
      vec3 cel = mix(shadowColor, litColor, band);
      // Soft half-Lambert highlight lift on facing curves + crisp silhouette rim.
      float rim = smoothstep(0.56, 0.90, 1.0 - ndv) * smoothstep(-0.25, 0.45, ndl + 0.35);
      vec3 rimGlow = mix(diffuseColor.rgb, vec3(0.94, 0.97, 1.0), 0.55) * rim * 0.28;
      // Blend 18% of PBR specular/IBL so metallic trim & normal detail still read.
      vec3 pbrSpec = max(reflectedLight.directSpecular + reflectedLight.indirectSpecular, vec3(0.0));
      gl_FragColor = vec4(cel + rimGlow + pbrSpec * 0.55, diffuseColor.a);
    } else {
      // Studio PBR: subtle cool grazing rim so dark leather/stockings separate
      // cleanly from dark backdrops without bleaching pale surfaces.
      float fresnel = pow(1.0 - ndv, 3.2);
      vec3 rimLift = mix(diffuseColor.rgb, vec3(0.75, 0.84, 0.96), 0.45) * fresnel * 0.14;
      gl_FragColor.rgb += rimLift;
    }
  }
`;

export interface PreviewShaderUniforms {
  previewShadingMode: { value: number };
  previewRebuildNormalZ: { value: number };
}

export function shadingModeIndex(mode: ShadingMode): number {
  switch (mode) {
    case "anime":
      return 1;
    case "flat":
      return 2;
    default:
      return 0;
  }
}

export interface PreviewShaderOptions {
  rebuildNormalZ?: boolean;
  compressedAlpha?: boolean;
  texelSize?: [number, number];
}

/** Attach the unified preview shader (recolour + GPU normal-Z + compressed alpha halo + studio/anime/flat shading) to a material. */
export function applyPreviewShader(
  material: THREE.MeshStandardMaterial,
  spec: RecolorSpec | null,
  shadingMode: ShadingMode,
  options: PreviewShaderOptions = {},
): void {
  const modeUniform = { value: shadingModeIndex(shadingMode) };
  const rebuildZUniform = { value: options.rebuildNormalZ ? 1 : 0 };
  const compressedAlphaUniform = { value: options.compressedAlpha ? 1 : 0 };
  const texelSizeUniform = {
    value: new THREE.Vector2(
      options.texelSize?.[0] ?? 1 / 2048,
      options.texelSize?.[1] ?? 1 / 2048,
    ),
  };
  material.userData.previewUniforms = {
    previewShadingMode: modeUniform,
    previewRebuildNormalZ: rebuildZUniform,
  } satisfies PreviewShaderUniforms;

  material.onBeforeCompile = (shader) => {
    shader.uniforms.previewUseRecolor = { value: spec ? 1 : 0 };
    shader.uniforms.previewRecolorA = {
      value: new THREE.Vector4(
        spec?.mode ?? 0,
        spec?.hue ?? 0.5,
        spec?.saturation ?? 0.5,
        spec?.lightness ?? 0.5,
      ),
    };
    shader.uniforms.previewRecolorB = {
      value: new THREE.Vector4(
        spec?.strength ?? 1,
        spec?.contrast ?? 0.5,
        spec?.shadow[0] ?? 0,
        spec?.shadow[1] ?? 0,
      ),
    };
    shader.uniforms.previewRecolorC = {
      value: new THREE.Vector4(
        spec?.shadow[2] ?? 0,
        spec?.highlight[0] ?? 1,
        spec?.highlight[1] ?? 1,
        spec?.highlight[2] ?? 1,
      ),
    };
    shader.uniforms.previewShadingMode = modeUniform;
    shader.uniforms.previewRebuildNormalZ = rebuildZUniform;
    shader.uniforms.previewCompressedAlpha = compressedAlphaUniform;
    shader.uniforms.previewTexelSize = texelSizeUniform;

    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>\n${PREVIEW_SHADER_COMMON}`)
      .replace("#include <map_fragment>", MAP_FRAGMENT_EXT)
      .replace("#include <normal_fragment_maps>", NORMAL_MAP_FRAGMENT)
      .replace("#include <opaque_fragment>", SHADING_POST_FRAGMENT);
  };

  // One shared compiled program across all parts and shading modes.
  material.customProgramCacheKey = () => "preview-material-v4";
}

/** Update the shading mode uniform in place without recompiling or rebuilding materials. */
export function updateMaterialShadingMode(
  material: THREE.MeshStandardMaterial,
  mode: ShadingMode,
): void {
  const uniforms = material.userData.previewUniforms as PreviewShaderUniforms | undefined;
  if (uniforms) {
    uniforms.previewShadingMode.value = shadingModeIndex(mode);
  }
}

/** Backward-compatible alias for callers expecting `applyRecolor`. */
export function applyRecolor(
  material: THREE.MeshStandardMaterial,
  spec: RecolorSpec | null,
): void {
  applyPreviewShader(material, spec, "studio");
}
