/**
 * three-kit/blocks/npr_2d_styles.mjs — Reusable 3D-to-2D Non-Photorealistic Rendering (NPR) Style Kit.
 *
 * Turns ANY 3D `.glb` asset or 54-bone rigged `SkinnedMesh` character into authentic 2D animation
 * so cameras can orbit 360°, whip-pan, or dolly freely with ZERO 2D card flattening!
 *
 * Built-in Styles:
 *   - 'anime'  (id 0): Modern Anime / Spider-Verse — 2-step cel + cool-violet Ben-Day halftone shadows
 *                      + crisp Fresnel rim highlight + distance-normalized ink outlines + 12fps on-twos.
 *   - 'vector' (id 1): Flat Editorial / Kurzgesagt — ultra-clean matte 2-plane graphic fill + zero outline
 *                      + recommended telephoto FOV (~21°) & crisp 24fps fluidity.
 *   - 'manga'  (id 2): Manga / Risograph Print — limited 3-ink palette (Sumi black + spot ink + cream paper)
 *                      + 45° screentone + cross-hatch shadows + variable G-pen nib ink + 12fps paper grain.
 *
 * Zero offscreen render targets, 100% pure-sRGB backbuffer FXAA, bit-exact across `--workers N`.
 */
import * as THREE from 'three';

export const NPR_STYLE_IDS = {
  anime: 0,
  vector: 1,
  manga: 2,
};

export const NPR_STYLE_PRESETS = {
  anime: {
    id: 0,
    label: 'Anime / Spider-Verse Cel',
    recommendedFov: 36,
    recommendedPoseFps: 12, // animated "on twos"
    bgTop: '#242952',
    bgBot: '#4d2b69',
    floor: '#282d52',
    floorAccent: '#38bdf8',
    floorSub: '#363c6b',
    rim: '#ffe484',
    outline: '#090b16',
    outlineThickness: 1.05,
    outlineWobble: 0.0,
    paperGrain: 0.0,
    shadowTint: [0.55, 0.48, 0.72], // cool indigo-plum hue shift
  },
  vector: {
    id: 1,
    label: 'Flat Vector (Kurzgesagt)',
    recommendedFov: 21, // compressed telephoto perspective = pure 2D vector feel!
    recommendedPoseFps: 24,
    bgTop: '#f5efe2',
    bgBot: '#e8dec8',
    floor: '#ece4d3',
    floorAccent: '#ff6b57',
    floorSub: '#d8ceba',
    rim: '#ffffff',
    outline: '#25304a',
    outlineThickness: 0.0, // pure flat shape-against-shape separation
    outlineWobble: 0.0,
    paperGrain: 0.0,
    shadowTint: [0.82, 0.79, 0.80],
  },
  manga: {
    id: 2,
    label: 'Manga / Risograph Print',
    recommendedFov: 36,
    recommendedPoseFps: 12,
    bgTop: '#f4ecd8',
    bgBot: '#e5dac0',
    floor: '#ede3cc',
    floorAccent: '#d93829',
    floorSub: '#cfc2a5',
    rim: '#f4ecd8',
    outline: '#14131a',
    outlineThickness: 1.48,
    outlineWobble: 1.0, // organic G-pen nib width modulation
    paperGrain: 0.065,
    shadowTint: [0.65, 0.60, 0.56],
  },
};

export const HUMANOID_NPR_PALETTES = {
  anime: {
    male: {
      body: ['#f7c6a3', '#b8727c'], hair: ['#1d2138', '#0c0e1c'], hairSecondary: ['#29304d', '#121629'],
      shirt: ['#ef4444', '#7f1d45'], pants: ['#24304c', '#11162a'],
      shoes: ['#f8fafc', '#8b95b5'], shoesSecondary: ['#ef4444', '#7f1d45'],
      eyes: ['#0b0d17', '#0b0d17'], eyebrows: ['#14182b', '#14182b'],
    },
    female: {
      body: ['#fad0b0', '#bf7a82'], hair: ['#382230', '#180d18'], hairSecondary: ['#f59e0b', '#9a4326'],
      shirt: ['#14d4ba', '#0e6678'], pants: ['#262d47', '#121529'],
      shoes: ['#f8fafc', '#8b95b5'], shoesSecondary: ['#f59e0b', '#9a4326'],
      eyes: ['#0b0d17', '#0b0d17'], eyebrows: ['#21151d', '#21151d'],
    },
  },
  vector: {
    male: {
      body: ['#f6c39e', '#dea27e'], hair: ['#26324d', '#1a2338'], hairSecondary: ['#354466', '#232e47'],
      shirt: ['#ff595e', '#d63a49'], pants: ['#2b3a55', '#1d283d'],
      shoes: ['#fffcf7', '#d8d0c5'], shoesSecondary: ['#ffca3a', '#d99e1e'],
      eyes: ['#1c2436', '#1c2436'], eyebrows: ['#1f293d', '#1f293d'],
    },
    female: {
      body: ['#f8ccb0', '#dfa98a'], hair: ['#4a2e2b', '#331d1b'], hairSecondary: ['#ffca3a', '#d99e1e'],
      shirt: ['#00bfa6', '#009688'], pants: ['#2b3a55', '#1d283d'],
      shoes: ['#fffcf7', '#d8d0c5'], shoesSecondary: ['#ff595e', '#d63a49'],
      eyes: ['#1c2436', '#1c2436'], eyebrows: ['#36201d', '#36201d'],
    },
  },
  manga: {
    male: {
      body: ['#f4ecd8', '#d9cbb0'], hair: ['#181720', '#0c0b10'], hairSecondary: ['#292736', '#111017'],
      shirt: ['#d93829', '#8c1f1a'], pants: ['#1f2230', '#10121a'],
      shoes: ['#f4ecd8', '#bfb49b'], shoesSecondary: ['#d93829', '#8c1f1a'],
      eyes: ['#111016', '#111016'], eyebrows: ['#111016', '#111016'],
    },
    female: {
      body: ['#f4ecd8', '#d9cbb0'], hair: ['#1b1a24', '#0d0c12'], hairSecondary: ['#d93829', '#8c1f1a'],
      shirt: ['#1f5796', '#12335c'], pants: ['#1f2230', '#10121a'],
      shoes: ['#f4ecd8', '#bfb49b'], shoesSecondary: ['#1f5796', '#12335c'],
      eyes: ['#111016', '#111016'], eyebrows: ['#111016', '#111016'],
    },
  },
};

export function resolveStyleName(style) {
  if (typeof style === 'number') {
    return style === 1 ? 'vector' : style === 2 ? 'manga' : 'anime';
  }
  const s = String(style || 'anime').toLowerCase();
  if (s === 'vector' || s === 'flat' || s === 'kurzgesagt') return 'vector';
  if (s === 'manga' || s === 'riso' || s === 'risograph' || s === 'comic') return 'manga';
  return 'anime';
}

/**
 * Quantize timestamp `t` to stepped animation cadence (e.g. `12` fps = "animated on twos").
 * Keep camera at full 24fps while stepping character pose time for Spider-Verse / hand-drawn feel!
 */
export function steppedTime(t, fps = 12) {
  return fps > 0 ? Math.floor(t * fps) / fps : t;
}

const DEFAULT_LIGHT_DIR = new THREE.Vector3(0.58, 0.72, 0.45).normalize();

const NPR_SURFACE_VERT = /* glsl */ `
  #include <common>
  #include <skinning_pars_vertex>
  varying vec3 vNormalWorld;
  varying vec3 vViewPos;
  void main() {
    #include <beginnormal_vertex>
    #include <skinbase_vertex>
    #include <skinnormal_vertex>
    #include <begin_vertex>
    #include <skinning_vertex>
    vec4 wp = modelMatrix * vec4(transformed, 1.0);
    vNormalWorld = normalize(mat3(modelMatrix) * objectNormal);
    vec4 mv = viewMatrix * wp;
    vViewPos = -mv.xyz;
    gl_Position = projectionMatrix * mv;
  }
`;

const NPR_SURFACE_FRAG = /* glsl */ `
  uniform int uStyle;
  uniform vec3 uColor;
  uniform vec3 uShadowColor;
  uniform vec3 uRimColor;
  uniform vec3 uLightDir;
  uniform float uIsSkin;
  uniform float uIsFlatDark;
  varying vec3 vNormalWorld;
  varying vec3 vViewPos;

  float halftone(vec2 px, float cell, float radius) {
    float c = 0.70710678;
    vec2 rot = vec2(px.x * c - px.y * c, px.x * c + px.y * c);
    vec2 g = fract(rot / cell) - 0.5;
    return 1.0 - smoothstep(radius - 0.06, radius + 0.06, length(g));
  }

  float hatch(vec2 px, float period, float thickness) {
    float p = fract((px.x + px.y) / period);
    return 1.0 - smoothstep(thickness - 0.05, thickness + 0.05, abs(p - 0.5) * 2.0);
  }

  void main() {
    if (uIsFlatDark > 0.5) {
      vec3 c = (uStyle == 2) ? vec3(0.08, 0.075, 0.10) : uColor;
      gl_FragColor = vec4(c, 1.0);
      return;
    }

    vec3 N = normalize(vNormalWorld);
    vec3 V = normalize(vViewPos);
    vec3 L = normalize(uLightDir);
    float ndl = dot(N, L);
    float ndlClean = mix(ndl, ndl * 0.55 + 0.32, uIsSkin);
    float fresnel = pow(clamp(1.0 - abs(dot(N, V)), 0.0, 1.0), 3.2);

    vec3 outCol = uColor;

    if (uStyle == 0) {
      // Modern Anime / Spider-Verse
      float lit = smoothstep(0.04, 0.09, ndlClean);
      float deepShad = smoothstep(-0.42, -0.35, ndlClean);
      float dots = halftone(gl_FragCoord.xy, 6.2, 0.36);
      vec3 halftoneTint = mix(uShadowColor * 0.72, uShadowColor * 1.14, 1.0 - dots * 0.62);
      outCol = mix(halftoneTint, uColor, lit);
      outCol = mix(outCol * 0.82, outCol, deepShad);
      float rimMask = smoothstep(0.58, 0.66, fresnel) * smoothstep(-0.35, 0.25, ndl + 0.35);
      outCol = mix(outCol, uRimColor, rimMask * 0.56);
      vec3 H = normalize(L + V);
      float spec = smoothstep(0.93, 0.95, max(dot(N, H), 0.0)) * (1.0 - uIsSkin) * lit;
      outCol += vec3(0.32, 0.34, 0.42) * spec;
    } else if (uStyle == 1) {
      // Flat Editorial / Kurzgesagt Vector-3D
      float lit = smoothstep(-0.10, 0.14, ndlClean);
      outCol = mix(uShadowColor, uColor, lit);
      float topFill = smoothstep(-0.2, 0.85, N.y) * 0.08;
      outCol += vec3(topFill * 0.95, topFill * 0.92, topFill * 0.82);
    } else {
      // Manga / Risograph Print (3-ink on warm cream paper)
      vec3 paper = vec3(0.955, 0.925, 0.855);
      vec3 sumi  = vec3(0.095, 0.090, 0.115);
      float lit = smoothstep(0.10, 0.16, ndlClean);
      float core = smoothstep(-0.36, -0.30, ndlClean);
      float toneDot = halftone(gl_FragCoord.xy, 5.2, 0.40);
      float penHatch = hatch(gl_FragCoord.xy, 5.5, 0.30);
      vec3 hiCol = mix(uColor, paper, uIsSkin * 0.84 + (1.0 - uIsSkin) * 0.10);
      vec3 midCol = mix(uShadowColor, sumi, toneDot * 0.50);
      vec3 darkCol = mix(sumi * 1.32, sumi, max(penHatch, 0.45));
      outCol = mix(midCol, hiCol, lit);
      outCol = mix(darkCol, outCol, core);
      float mangaRim = smoothstep(0.74, 0.82, fresnel) * (1.0 - lit);
      outCol = mix(outCol, paper, mangaRim * 0.45);
    }

    gl_FragColor = vec4(outCol, 1.0);
  }
`;

const INK_OUTLINE_VERT = /* glsl */ `
  #include <common>
  #include <skinning_pars_vertex>
  uniform float uThickness;
  uniform float uWobble;
  void main() {
    #include <beginnormal_vertex>
    #include <skinbase_vertex>
    #include <skinnormal_vertex>
    #include <begin_vertex>
    #include <skinning_vertex>
    vec4 wp = modelMatrix * vec4(transformed, 1.0);
    vec3 wNorm = normalize(mat3(modelMatrix) * objectNormal);
    float dist = length(cameraPosition - wp.xyz);
    float nib = 1.0 + uWobble * 0.32 * sin(wp.y * 22.0 + wp.x * 16.0 + wp.z * 14.0);
    wp.xyz += wNorm * (uThickness * dist * 0.0024 * nib);
    gl_Position = projectionMatrix * viewMatrix * wp;
  }
`;

const INK_OUTLINE_FRAG = /* glsl */ `
  uniform vec3 uOutlineColor;
  void main() {
    gl_FragColor = vec4(uOutlineColor, 1.0);
  }
`;

function deriveShadowColor(baseColor, styleName) {
  const tint = NPR_STYLE_PRESETS[styleName].shadowTint;
  const c = new THREE.Color(baseColor);
  return new THREE.Color(c.r * tint[0], c.g * tint[1], c.b * tint[2]);
}

/**
 * Create a single NPR 2D ShaderMaterial compatible with BOTH SkinnedMesh and static Mesh.
 */
export function createNprSurfaceMaterial({
  style = 'anime',
  color = '#ef4444',
  shadowColor = null,
  rimColor = null,
  lightDir = DEFAULT_LIGHT_DIR,
  isSkin = false,
  isFlatDark = false,
} = {}) {
  const sn = resolveStyleName(style);
  const preset = NPR_STYLE_PRESETS[sn];
  const baseCol = new THREE.Color(color);
  const shadCol = shadowColor ? new THREE.Color(shadowColor) : deriveShadowColor(baseCol, sn);

  return new THREE.ShaderMaterial({
    vertexShader: NPR_SURFACE_VERT,
    fragmentShader: NPR_SURFACE_FRAG,
    uniforms: {
      uStyle: { value: preset.id },
      uColor: { value: baseCol },
      uShadowColor: { value: shadCol },
      uRimColor: { value: new THREE.Color(rimColor || preset.rim) },
      uLightDir: { value: lightDir.clone().normalize() },
      uIsSkin: { value: isSkin ? 1.0 : 0.0 },
      uIsFlatDark: { value: isFlatDark ? 1.0 : 0.0 },
    },
    side: THREE.FrontSide,
  });
}

/**
 * Attach a distance-normalized inverted-hull ink outline to ANY Mesh or SkinnedMesh.
 */
export function attachInkOutline(mesh, {
  style = 'anime',
  color = null,
  thickness = null,
  wobble = null,
} = {}) {
  const sn = resolveStyleName(style);
  const preset = NPR_STYLE_PRESETS[sn];
  const thick = thickness !== null ? thickness : preset.outlineThickness;
  const wob = wobble !== null ? wobble : preset.outlineWobble;
  const outMat = new THREE.ShaderMaterial({
    vertexShader: INK_OUTLINE_VERT,
    fragmentShader: INK_OUTLINE_FRAG,
    uniforms: {
      uThickness: { value: thick },
      uWobble: { value: wob },
      uOutlineColor: { value: new THREE.Color(color || preset.outline) },
    },
    side: THREE.BackSide,
    depthWrite: true,
  });

  let hull;
  if (mesh.isSkinnedMesh) {
    hull = new THREE.SkinnedMesh(mesh.geometry, outMat);
    hull.bind(mesh.skeleton, mesh.bindMatrix);
    hull.frustumCulled = false;
    mesh.parent.add(hull);
  } else {
    hull = new THREE.Mesh(mesh.geometry, outMat);
    mesh.add(hull);
  }
  hull.renderOrder = -1;
  hull.visible = thick > 0.01;
  hull.userData.__isNprOutline = true;
  return { hull, material: outMat };
}

/**
 * Upgrade a `loadModularHumanoid()` instance to live-switchable 2D NPR styles ('anime' | 'vector' | 'manga').
 */
export function applyNprToHumanoid(humanoid, {
  style = 'anime',
  role = 'male',
  palettes = HUMANOID_NPR_PALETTES,
  lightDir = DEFAULT_LIGHT_DIR,
} = {}) {
  const surfaceEntries = [];
  const outlineEntries = [];

  for (const [partKey, meshList] of Object.entries(humanoid.parts)) {
    const isSkin = partKey === 'body';
    const isFlatDark = partKey === 'eyes' || partKey === 'eyebrows';
    for (const mesh of meshList) {
      const mat = createNprSurfaceMaterial({ style, isSkin, isFlatDark, lightDir });
      mesh.material = mat;
      surfaceEntries.push({ partKey, mat });
      if (mesh.isSkinnedMesh && !isFlatDark) {
        outlineEntries.push(attachInkOutline(mesh, { style }));
      }
    }
  }

  function setStyle(nextStyle, customRolePalette = null) {
    const sn = resolveStyleName(nextStyle);
    const preset = NPR_STYLE_PRESETS[sn];
    const whoPal = customRolePalette || palettes[sn]?.[role] || HUMANOID_NPR_PALETTES[sn].male;
    for (const { partKey, mat } of surfaceEntries) {
      const pair = whoPal[partKey] || ['#cccccc', '#888888'];
      mat.uniforms.uStyle.value = preset.id;
      mat.uniforms.uColor.value.set(pair[0]);
      mat.uniforms.uShadowColor.value.set(pair[1]);
      mat.uniforms.uRimColor.value.set(preset.rim);
    }
    const show = preset.outlineThickness > 0.01;
    for (const { hull, material } of outlineEntries) {
      hull.visible = show;
      material.uniforms.uThickness.value = preset.outlineThickness;
      material.uniforms.uWobble.value = preset.outlineWobble;
      material.uniforms.uOutlineColor.value.set(preset.outline);
    }
  }

  setStyle(style);
  return { setStyle, materials: surfaceEntries, outlines: outlineEntries };
}

/**
 * Convert ANY generic cooked `.glb` prop/vehicle/building hierarchy to 2D NPR shading + ink outlines!
 */
export function applyNprToObject(rootObj, {
  style = 'anime',
  outline = true,
  edges = false,
  edgeAngle = 24,
  lightDir = DEFAULT_LIGHT_DIR,
} = {}) {
  const sn = resolveStyleName(style);
  const preset = NPR_STYLE_PRESETS[sn];
  const entries = [];
  const outlines = [];
  const edgeLines = [];
  const meshes = [];

  rootObj.traverse((o) => {
    if (o.isMesh && !o.userData.__isNprOutline) meshes.push(o);
  });

  for (const mesh of meshes) {
    const origMat = Array.isArray(mesh.material) ? mesh.material[0] : mesh.material;
    const baseHex = origMat?.color ? origMat.color.clone() : new THREE.Color('#cbd5e1');
    const mat = createNprSurfaceMaterial({ style: sn, color: baseHex, lightDir });
    mesh.material = mat;
    entries.push({ mesh, mat, baseColor: baseHex });
    if (outline) outlines.push(attachInkOutline(mesh, { style: sn }));
    if (edges && !mesh.isSkinnedMesh) {
      const lineMat = new THREE.LineBasicMaterial({ color: preset.outline });
      const segs = new THREE.LineSegments(new THREE.EdgesGeometry(mesh.geometry, edgeAngle), lineMat);
      segs.visible = preset.outlineThickness > 0.01;
      mesh.add(segs);
      edgeLines.push({ segs, lineMat });
    }
  }

  function setStyle(nextStyle) {
    const nextName = resolveStyleName(nextStyle);
    const p = NPR_STYLE_PRESETS[nextName];
    for (const { mat, baseColor } of entries) {
      mat.uniforms.uStyle.value = p.id;
      mat.uniforms.uColor.value.copy(baseColor);
      mat.uniforms.uShadowColor.value.copy(deriveShadowColor(baseColor, nextName));
      mat.uniforms.uRimColor.value.set(p.rim);
    }
    const show = p.outlineThickness > 0.01;
    for (const { hull, material } of outlines) {
      hull.visible = show;
      material.uniforms.uThickness.value = p.outlineThickness;
      material.uniforms.uWobble.value = p.outlineWobble;
      material.uniforms.uOutlineColor.value.set(p.outline);
    }
    for (const { segs, lineMat } of edgeLines) {
      segs.visible = show;
      lineMat.color.set(p.outline);
    }
  }

  return { setStyle, entries, outlines, edgeLines };
}

/**
 * Create a matching 2D graphic sky dome that swaps seamlessly between 'anime', 'vector', and 'manga'.
 */
export function createNprSkyDome(style = 'anime', radius = 42) {
  const sn = resolveStyleName(style);
  const p = NPR_STYLE_PRESETS[sn];
  const mat = new THREE.ShaderMaterial({
    side: THREE.BackSide,
    depthWrite: false,
    uniforms: {
      uTop: { value: new THREE.Color(p.bgTop) },
      uBot: { value: new THREE.Color(p.bgBot) },
      uStyle: { value: p.id },
    },
    vertexShader: `
      varying vec3 vDir;
      void main() { vDir = normalize(position); gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }
    `,
    fragmentShader: `
      uniform vec3 uTop;
      uniform vec3 uBot;
      uniform int uStyle;
      varying vec3 vDir;
      void main() {
        float h = clamp(vDir.y * 1.4 + 0.25, 0.0, 1.0);
        vec3 col = mix(uBot, uTop, smoothstep(0.0, 1.0, h));
        if (uStyle == 0) {
          float band = smoothstep(0.08, 0.09, abs(vDir.y - 0.18));
          col = mix(col * 1.18, col, band);
        } else if (uStyle == 2) {
          float c = 0.7071;
          vec2 rot = vec2(gl_FragCoord.x * c - gl_FragCoord.y * c, gl_FragCoord.x * c + gl_FragCoord.y * c);
          float d = length(fract(rot / 7.5) - 0.5);
          float bgDot = (1.0 - smoothstep(0.14, 0.20, d)) * smoothstep(0.15, 0.85, h);
          col = mix(col, vec3(0.76, 0.70, 0.58), bgDot * 0.25);
        }
        gl_FragColor = vec4(col, 1.0);
      }
    `,
  });
  const geo = new THREE.SphereGeometry(radius, 24, 16);
  const mesh = new THREE.Mesh(geo, mat);
  function setStyle(nextStyle) {
    const np = NPR_STYLE_PRESETS[resolveStyleName(nextStyle)];
    mat.uniforms.uTop.value.set(np.bgTop);
    mat.uniforms.uBot.value.set(np.bgBot);
    mat.uniforms.uStyle.value = np.id;
  }
  function dispose() {
    if (mesh.parent) mesh.parent.remove(mesh);
    geo.dispose();
    mat.dispose();
  }
  return { object: mesh, mesh, material: mat, setStyle, dispose };
}

/**
 * Single-pass Backbuffer-Copy pure-sRGB FXAA 3.11 + optional 12fps Manga paper grain finalizer.
 * Zero offscreen WebGLRenderTarget overhead; bit-exact across `--workers N`.
 */
export function createNprPostPass(renderer, { width, height, style = 'anime' } = {}) {
  const size = new THREE.Vector2();
  renderer.getDrawingBufferSize(size);
  const w = Math.max(1, Math.round(width || size.x || 1280));
  const h = Math.max(1, Math.round(height || size.y || 720));

  const fbTex = new THREE.FramebufferTexture(w, h);
  fbTex.minFilter = THREE.LinearFilter;
  fbTex.magFilter = THREE.LinearFilter;
  fbTex.generateMipmaps = false;

  const postScene = new THREE.Scene();
  const postCam = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);
  const preset = NPR_STYLE_PRESETS[resolveStyleName(style)];

  const postMat = new THREE.ShaderMaterial({
    toneMapped: false,
    uniforms: {
      tDiffuse: { value: fbTex },
      uInvRes: { value: new THREE.Vector2(1 / w, 1 / h) },
      uGrain: { value: preset.paperGrain },
      uTime: { value: 0.0 },
    },
    vertexShader: `
      varying vec2 vUv;
      void main() { vUv = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }
    `,
    fragmentShader: `
      uniform sampler2D tDiffuse;
      uniform vec2 uInvRes;
      uniform float uGrain;
      uniform float uTime;
      varying vec2 vUv;

      float luma(vec3 c) { return dot(c, vec3(0.299, 0.587, 0.114)); }
      float hash12(vec2 p) {
        vec3 p3 = fract(vec3(p.xyx) * 0.1031);
        p3 += dot(p3, p3.yzx + 33.33);
        return fract((p3.x + p3.y) * p3.z);
      }

      vec3 fxaa(vec2 uv) {
        vec3 cM  = texture2D(tDiffuse, uv).rgb;
        vec3 cNW = texture2D(tDiffuse, uv + vec2(-1.0, -1.0) * uInvRes).rgb;
        vec3 cNE = texture2D(tDiffuse, uv + vec2( 1.0, -1.0) * uInvRes).rgb;
        vec3 cSW = texture2D(tDiffuse, uv + vec2(-1.0,  1.0) * uInvRes).rgb;
        vec3 cSE = texture2D(tDiffuse, uv + vec2( 1.0,  1.0) * uInvRes).rgb;
        float lM = luma(cM), lNW = luma(cNW), lNE = luma(cNE), lSW = luma(cSW), lSE = luma(cSE);
        float lMin = min(lM, min(min(lNW, lNE), min(lSW, lSE)));
        float lMax = max(lM, max(max(lNW, lNE), max(lSW, lSE)));
        if (lMax - lMin < max(0.0312, lMax * 0.125)) return cM;
        vec2 dir = vec2(-((lNW + lNE) - (lSW + lSE)), ((lNW + lSW) - (lNE + lSE)));
        float dirReduce = max((lNW + lNE + lSW + lSE) * 0.03125, 1.0 / 128.0);
        float rcpDirMin = 1.0 / (min(abs(dir.x), abs(dir.y)) + dirReduce);
        dir = clamp(dir * rcpDirMin, vec2(-8.0), vec2(8.0)) * uInvRes;
        vec3 rgbA = 0.5 * (texture2D(tDiffuse, uv + dir * (1.0/3.0 - 0.5)).rgb + texture2D(tDiffuse, uv + dir * (2.0/3.0 - 0.5)).rgb);
        vec3 rgbB = rgbA * 0.5 + 0.25 * (texture2D(tDiffuse, uv + dir * -0.5).rgb + texture2D(tDiffuse, uv + dir * 0.5).rgb);
        float lB = luma(rgbB);
        return (lB < lMin || lB > lMax) ? rgbA : rgbB;
      }

      void main() {
        vec3 col = fxaa(vUv);
        if (uGrain > 0.001) {
          float tStep = floor(uTime * 12.0);
          float g = (hash12(floor(gl_FragCoord.xy * 0.85) + tStep * 7.3) - 0.5) * uGrain;
          col += vec3(g, g * 0.95, g * 0.82);
        }
        gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
      }
    `,
  });
  const postGeo = new THREE.PlaneGeometry(2, 2);
  postScene.add(new THREE.Mesh(postGeo, postMat));

  function setStyle(nextStyle) {
    postMat.uniforms.uGrain.value = NPR_STYLE_PRESETS[resolveStyleName(nextStyle)].paperGrain;
  }

  function render(scene, camera, t = 0) {
    const prevAutoClear = renderer.autoClear;
    renderer.autoClear = true;
    renderer.render(scene, camera);
    postMat.uniforms.uTime.value = t;
    renderer.copyFramebufferToTexture(fbTex);
    renderer.autoClear = false;
    renderer.clear(false, true, false);
    renderer.render(postScene, postCam);
    renderer.autoClear = prevAutoClear;
  }

  function dispose() {
    fbTex.dispose();
    postMat.dispose();
    postGeo.dispose();
  }

  return { render, setStyle, material: postMat, dispose };
}
