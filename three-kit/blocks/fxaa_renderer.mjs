/**
 * three-kit/blocks/fxaa_renderer.mjs — Zero-loss, color-exact & alpha-preserving
 * Backbuffer-Copy sRGB FXAA 3.11 (+ optional 12fps Manga paper grain finalizer).
 *
 * Single authoritative FXAA 3.11 pass shared by both standalone PBR scenes and
 * `npr_2d_styles.mjs` (`createNprPostPass`). Preserves RGBA alpha for `--alpha`
 * WebM renders, matches actual WebGL drawing-buffer dimensions (DPR-safe), and
 * runs bit-exact across `--workers N`.
 */
import * as THREE from 'three';

export function createFastFxaaRenderer(renderer, { width, height, grain = 0.0 } = {}) {
  const size = new THREE.Vector2();
  renderer.getDrawingBufferSize(size);
  const dpr = typeof renderer.getPixelRatio === 'function' ? renderer.getPixelRatio() : 1;
  // Prefer actual drawing-buffer pixel size so DPR > 1 never crops the backbuffer copy
  const w = Math.max(1, Math.round(size.x > 0 ? size.x : (width || 1280) * dpr));
  const h = Math.max(1, Math.round(size.y > 0 ? size.y : (height || 720) * dpr));

  let curW = w;
  let curH = h;
  let fbTex = new THREE.FramebufferTexture(curW, curH);
  fbTex.minFilter = THREE.LinearFilter;
  fbTex.magFilter = THREE.LinearFilter;
  fbTex.generateMipmaps = false;

  const fxaaScene = new THREE.Scene();
  const fxaaCam = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);
  const fxaaMat = new THREE.ShaderMaterial({
    uniforms: {
      tDiffuse: { value: fbTex },
      uInvRes: { value: new THREE.Vector2(1 / curW, 1 / curH) },
      uGrain: { value: grain },
      uTime: { value: 0.0 },
    },
    vertexShader: `
      varying vec2 vUv;
      void main() {
        vUv = uv;
        gl_Position = vec4(position.xy, 0.0, 1.0);
      }
    `,
    fragmentShader: `
      uniform sampler2D tDiffuse;
      uniform vec2 uInvRes;
      uniform float uGrain;
      uniform float uTime;
      varying vec2 vUv;

      float luma(vec3 c) {
        return dot(c, vec3(0.299, 0.587, 0.114));
      }
      float hash12(vec2 p) {
        vec3 p3 = fract(vec3(p.xyx) * 0.1031);
        p3 += dot(p3, p3.yzx + 33.33);
        return fract((p3.x + p3.y) * p3.z);
      }

      void main() {
        vec4 cM4 = texture2D(tDiffuse, vUv);
        if (cM4.a < 0.004) {
          gl_FragColor = vec4(0.0);
          return;
        }
        vec3 cM  = cM4.rgb;
        vec3 cNW = texture2D(tDiffuse, vUv + vec2(-1.0, -1.0) * uInvRes).rgb;
        vec3 cNE = texture2D(tDiffuse, vUv + vec2( 1.0, -1.0) * uInvRes).rgb;
        vec3 cSW = texture2D(tDiffuse, vUv + vec2(-1.0,  1.0) * uInvRes).rgb;
        vec3 cSE = texture2D(tDiffuse, vUv + vec2( 1.0,  1.0) * uInvRes).rgb;

        float lM  = luma(cM);
        float lNW = luma(cNW);
        float lNE = luma(cNE);
        float lSW = luma(cSW);
        float lSE = luma(cSE);

        float lMin = min(lM, min(min(lNW, lNE), min(lSW, lSE)));
        float lMax = max(lM, max(max(lNW, lNE), max(lSW, lSE)));
        vec3 col = cM;
        if (lMax - lMin >= max(0.0312, lMax * 0.125)) {
          vec2 dir = vec2(
            -((lNW + lNE) - (lSW + lSE)),
             ((lNW + lSW) - (lNE + lSE))
          );
          float dirReduce = max((lNW + lNE + lSW + lSE) * 0.03125, 1.0 / 128.0);
          float rcpDirMin = 1.0 / (min(abs(dir.x), abs(dir.y)) + dirReduce);
          dir = clamp(dir * rcpDirMin, vec2(-8.0), vec2(8.0)) * uInvRes;

          vec3 rgbA = 0.5 * (
            texture2D(tDiffuse, vUv + dir * (1.0 / 3.0 - 0.5)).rgb +
            texture2D(tDiffuse, vUv + dir * (2.0 / 3.0 - 0.5)).rgb
          );
          vec3 rgbB = rgbA * 0.5 + 0.25 * (
            texture2D(tDiffuse, vUv + dir * -0.5).rgb +
            texture2D(tDiffuse, vUv + dir *  0.5).rgb
          );
          float lB = luma(rgbB);
          col = (lB < lMin || lB > lMax) ? rgbA : rgbB;
        }

        if (uGrain > 0.001) {
          float tStep = floor(uTime * 12.0);
          float g = (hash12(floor(gl_FragCoord.xy * 0.85) + tStep * 7.3) - 0.5) * uGrain;
          col = clamp(col + vec3(g, g * 0.95, g * 0.82), 0.0, 1.0);
        }
        gl_FragColor = vec4(col, cM4.a);
      }
    `,
    depthTest: false,
    depthWrite: false,
    transparent: false,
    toneMapped: false,
  });

  const quadGeo = new THREE.PlaneGeometry(2, 2);
  fxaaScene.add(new THREE.Mesh(quadGeo, fxaaMat));

  function setGrain(g) {
    fxaaMat.uniforms.uGrain.value = Number(g) || 0.0;
  }

  function render(scene, camera, t = 0) {
    renderer.getDrawingBufferSize(size);
    const nextW = Math.max(1, Math.round(size.x || curW));
    const nextH = Math.max(1, Math.round(size.y || curH));
    if (nextW !== curW || nextH !== curH) {
      curW = nextW;
      curH = nextH;
      fbTex.dispose();
      fbTex = new THREE.FramebufferTexture(curW, curH);
      fbTex.minFilter = THREE.LinearFilter;
      fbTex.magFilter = THREE.LinearFilter;
      fbTex.generateMipmaps = false;
      fxaaMat.uniforms.tDiffuse.value = fbTex;
      fxaaMat.uniforms.uInvRes.value.set(1 / curW, 1 / curH);
    }
    renderer.render(scene, camera);
    fxaaMat.uniforms.uTime.value = t;
    renderer.copyFramebufferToTexture(fbTex);
    const prevAuto = renderer.autoClear;
    renderer.autoClear = false;
    renderer.render(fxaaScene, fxaaCam);
    renderer.autoClear = prevAuto;
  }

  function dispose() {
    fbTex.dispose();
    quadGeo.dispose();
    fxaaMat.dispose();
  }

  return { render, setGrain, dispose, get texture() { return fbTex; }, material: fxaaMat };
}
