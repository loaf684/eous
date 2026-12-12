import { useEffect, useMemo } from "react";
import { useThree } from "@react-three/fiber";
import * as THREE from "three";

/** The game's ink: a black hairline, lifted off the surface by the depth bias. */
const COLOR = "#000000";
const OPACITY = 0.85;
/** CSS pixels. */
const THICKNESS = 1.6;
/** The mask threshold the surface itself uses for cutout parts. */
const ALPHA_TEST = 0.5;
/**
 * Depth bias, as a fraction of the clip-space depth range.
 *
 * Pushing the shell sideways keeps each vertex behind its own surface on a
 * convex form, but where the surface folds - a crease under a hip, the inside of
 * a knee - the offset shell of one side crosses in front of the other and draws
 * a one-pixel line straight across the body. Biassing the shell away from the
 * camera makes its own surface win any near tie, while the rim that stands clear
 * of the silhouette keeps the backdrop's depth and still draws.
 */
const DEPTH_BIAS = 1e-4;

const VERTEX = /* glsl */ `
  uniform float thickness;
  uniform vec2 resolution;
  varying vec2 vUv;

  void main() {
    vUv = uv;

    vec4 clip = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
    vec4 clipNormal = projectionMatrix * modelViewMatrix * vec4(normal, 0.0);
    vec2 direction = clipNormal.xy;

    // A normal pointing straight at the camera projects to no length; such a
    // face is already covered by the surface it backs, so leaving it in place is
    // free and normalising it would poison the triangle with NaN.
    if (dot(direction, direction) > 1e-8) {
      clip.xy += normalize(direction) * thickness / resolution * clip.w * 2.0;
    }
    clip.z += ${DEPTH_BIAS} * clip.w;

    gl_Position = clip;
  }
`;

const FRAGMENT = /* glsl */ `
  uniform vec3 color;
  uniform float opacity;
  uniform sampler2D map;
  uniform float hasMap;
  varying vec2 vUv;

  void main() {
    // Cutout parts drop the shell over transparent texels too, so the outline
    // traces the hair rather than every card's quad.
    if (hasMap > 0.5 && texture2D(map, vUv).a < ${ALPHA_TEST}) discard;

    gl_FragColor = vec4(color, ${OPACITY});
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

/** The outline: the same mesh, back faces only, pushed out from the silhouette. */
export function Ink({ geometry, visible, map, cutout }: InkProps) {
  const size = useThree((state) => state.size);
  const invalidate = useThree((state) => state.invalidate);

  const material = useMemo(
    () =>
      new THREE.ShaderMaterial({
        side: THREE.BackSide,
        transparent: true,
        depthFunc: THREE.LessDepth,
        depthWrite: false,
        uniforms: {
          color: { value: new THREE.Color(COLOR) },
          opacity: { value: OPACITY },
          thickness: { value: THICKNESS },
          resolution: { value: new THREE.Vector2(1, 1) },
          map: { value: null },
          hasMap: { value: 0 },
        },
        vertexShader: VERTEX,
        fragmentShader: FRAGMENT,
      }),
    [],
  );

  useEffect(() => () => material.dispose(), [material]);

  useEffect(() => {
    const uniforms = material.uniforms;
    (uniforms.resolution.value as THREE.Vector2).set(size.width, size.height);
    uniforms.map.value = cutout ? map : null;
    uniforms.hasMap.value = cutout && map ? 1 : 0;
    invalidate();
  }, [material, size.width, size.height, map, cutout, invalidate]);

  return (
    <mesh
      geometry={geometry}
      material={material}
      visible={visible}
      onBeforeRender={(renderer) => {
        // R3F's resize handler renders synchronously before React commits the new `size`,
        // so read the live renderer size here to avoid drawing an expanded view with the
        // collapsed panel's resolution.
        renderer.getSize(material.uniforms.resolution.value as THREE.Vector2);
      }}
    />
  );
}
