import { useEffect, useMemo } from "react";
import { useThree } from "@react-three/fiber";
import * as THREE from "three";

/** Base ink colour when no diffuse is present, and tint floor when diffuse is present. */
const COLOR = "#101218";
/** CSS pixels at close/medium distance, tapered gently at distance. */
const THICKNESS = 1.45;
const ALPHA_TEST = 0.5;
const DEPTH_BIAS = 1.2e-4;

const VERTEX = /* glsl */ `
  uniform float thickness;
  uniform vec2 resolution;
  varying vec2 vUv;

  void main() {
    vUv = uv;

    vec4 mvPos = modelViewMatrix * vec4(position, 1.0);
    vec4 clip = projectionMatrix * mvPos;

    // Extrude in isotropic pixel space using normalMatrix so non-square viewports
    // (16:10, ultrawide) and negative-determinant mirrored groups keep uniform
    // outline thickness in every direction.
    vec3 viewNormal = normalize(normalMatrix * normal);
    vec2 projNormal = (projectionMatrix * vec4(viewNormal, 0.0)).xy;
    vec2 pixelDir = projNormal * resolution;

    // Gently taper outline width when zoomed far out so faces and hands never
    // clump into solid black.
    float dist = max(-mvPos.z, 0.25);
    float scaledThickness = thickness * clamp(2.8 / dist, 0.65, 1.15);

    if (dot(pixelDir, pixelDir) > 1e-8) {
      vec2 offsetPx = normalize(pixelDir) * scaledThickness;
      clip.xy += (offsetPx / resolution) * clip.w * 2.0;
    }
    clip.z += ${DEPTH_BIAS} * clip.w;

    gl_Position = clip;
  }
`;

const FRAGMENT = /* glsl */ `
  uniform vec3 color;
  uniform sampler2D map;
  uniform float hasMap;
  uniform float cutout;
  varying vec2 vUv;

  void main() {
    vec3 inkColor = color;
    if (hasMap > 0.5) {
      vec4 tex = texture2D(map, vUv);
      if (cutout > 0.5 && tex.a < ${ALPHA_TEST}) discard;
      // Anime-style albedo-tinted outline: rich dark version of the surface hue
      // instead of harsh flat black, matching ZZZ/Genshin/HSR/WuWa ink shaders.
      inkColor = mix(tex.rgb * 0.20, color, 0.38);
    }

    gl_FragColor = vec4(inkColor, 1.0);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

interface InkProps {
  geometry: THREE.BufferGeometry;
  visible: boolean;
  map: THREE.Texture | null;
  cutout: boolean;
}

/** Inverted-hull anime silhouette outline, albedo-tinted and resolution-synced. */
export function Ink({ geometry, visible, map, cutout }: InkProps) {
  const size = useThree((state) => state.size);
  const invalidate = useThree((state) => state.invalidate);

  const material = useMemo(
    () =>
      new THREE.ShaderMaterial({
        side: THREE.BackSide,
        transparent: false,
        depthFunc: THREE.LessDepth,
        depthWrite: false,
        uniforms: {
          color: { value: new THREE.Color(COLOR) },
          thickness: { value: THICKNESS },
          resolution: { value: new THREE.Vector2(1, 1) },
          map: { value: null },
          hasMap: { value: 0 },
          cutout: { value: 0 },
        },
        vertexShader: VERTEX,
        fragmentShader: FRAGMENT,
      }),
    [],
  );

  useEffect(() => () => material.dispose(), [material]);

  useEffect(() => {
    const uniforms = material.uniforms;
    (uniforms.resolution.value as THREE.Vector2).set(
      Math.max(size.width, 1),
      Math.max(size.height, 1),
    );
    uniforms.map.value = map;
    uniforms.hasMap.value = map ? 1 : 0;
    uniforms.cutout.value = cutout && map ? 1 : 0;
    invalidate();
  }, [material, size.width, size.height, map, cutout, invalidate]);

  return (
    <mesh
      geometry={geometry}
      material={material}
      visible={visible}
      onBeforeRender={(renderer) => {
        renderer.getSize(material.uniforms.resolution.value as THREE.Vector2);
      }}
    />
  );
}
