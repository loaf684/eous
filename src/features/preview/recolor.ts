import * as THREE from "three";

import type { RecolorSpec } from "@/types/preview";

/**
 * Modding Studio's recolour, transcribed from the mod's own
 * `StudioSliders/recolor.hlsl`.
 *
 * A mod that runs one ships a colour map meant to be transformed before it is
 * drawn (a "Black Dress" whose atlas is red). The preview applies the same
 * transform so the part shows the colour the mod means it to, and it is
 * injected into three's standard material rather than replacing it: the model
 * keeps the shading, the tone mapping and the cutout the rest of the app
 * expects.
 */
const RECOLOR_GLSL = /* glsl */ `
  uniform float previewUseRecolor;
  // A = mode, hue, saturation, lightness
  // B = strength, contrast, shadow R, shadow G
  // C = shadow B, highlight R, highlight G, highlight B
  uniform vec4 previewRecolorA;
  uniform vec4 previewRecolorB;
  uniform vec4 previewRecolorC;

  vec3 previewWheel(float h) {
    return clamp(abs(fract(h + vec3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
  }

  vec3 previewRemap(vec3 v, float a) {
    return a < 0.0 ? v * (1.0 + a) : mix(v, vec3(1.0), a);
  }

  vec3 previewRecolored(vec3 source) {
    vec3 rgb = clamp(source, 0.0, 1.0);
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

    return clamp(mix(rgb, result, previewRecolorB.x), 0.0, 1.0);
  }
`;

/** Add the recolour uniforms to a standard material and apply them to its map. */
export function applyRecolor(
  material: THREE.MeshStandardMaterial,
  spec: RecolorSpec | null,
): void {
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

    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>\n${RECOLOR_GLSL}`)
      .replace(
        "#include <map_fragment>",
        `#include <map_fragment>\n  if (previewUseRecolor > 0.5) diffuseColor.rgb = previewRecolored(diffuseColor.rgb);`,
      );
  };

  // The injected source is identical for every part, so three can share one
  // compiled program; only the uniforms differ per material.
  material.customProgramCacheKey = () => "preview-recolor";
}
