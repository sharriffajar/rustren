---
name: three-3d
description: Hybrid 2.5D/3D video workflow pairing zero-React Three.js (`<three>` + `three-kit/` GSAP director & deterministic blocks) with rustren native compositing and FFmpeg Direct-Overlay Fast-Path. Use for stylized 3D worlds, cel-shaded commercials, 3D product reveals, 2D-cards-in-a-3D-world, and `.glb` showcases.
---

# three-3d — Zero-React `<three>` + `three-kit/` + Rustren Hybrid Architecture

Use this skill whenever a scene needs **true 3D depth, cinematic camera choreography, stylized cel/PBR lighting, cooked `.glb` props, or 2D artwork inside a 3D world**—without React, Vite, or Remotion overhead.

---

## 1. Split-Domain Clean-Plate Rule (Mandatory Architectural Boundary)

Never duplicate what Rust already renders 10× faster:

| Domain | Owner | What Goes Here |
| :--- | :--- | :--- |
| **3D Geometry (Single-Pass)** | **`<three>` (`stage.html`)** | 3D architecture, cooked `.glb` props, `MeshToonMaterial` + ink edges/hulls, `PMREM` 3-point lighting, `Line2` neon paths, stateless `InstancedMesh` particles, static AI billboards (`card_2d_in_3d`). |
| **Typography, 2D FX & Audio** | **`rustren` (`scene.html`)** | All HUD text, titles, word-highlighted `<caption preset>`, `<lottie>`/`<svg>`, film grain, vignette, halftone, color grading, and `<audio>` mixing. |

- **BANNED on CPU SwiftShader**: Multi-pass `pmndrs/postprocessing` (HalfFloat Bloom/SMAA/SSAO slows CPU 5–15× and corrupts VP9 `yuva420p` alpha edges), `MeshReflectorMaterial`, runtime `ContactShadows`, runtime `three-bvh-csg`.
- **AI Images = Static Props Only**: Mount AI-generated raster artwork strictly as **static framed billboards, posters, or screens** (`card_2d_in_3d`). Never force stiff animated humanoid characters when stylized props or 2D cards deliver higher visual cohesion.

---

## 2. Index-First Authoring (`three-kit/index.json`)

**BEFORE writing `stage.html`, read `three-kit/index.json` (~1.2k tokens).** `scripts/render_three.mjs` automatically mounts both `./node_modules/` and `./three-kit/` from the repo root—**zero symlinks or local copies required.**

### Standard Zero-Bundler Importmap
```html
<script type="importmap">
{
  "imports": {
    "three": "./node_modules/three/build/three.module.js",
    "three/addons/": "./node_modules/three/examples/jsm/",
    "gsap": "./node_modules/gsap/index.js",
    "three-kit/": "./three-kit/"
  }
}
</script>
```

### Minimal 35-Line `stage.html` Blueprint
```html
<script type="module">
import * as THREE from 'three';
import { createDirector } from 'three-kit/director.mjs';
import { createPmremStudio } from 'three-kit/blocks/pmrem_studio.mjs';
import { createCelPalette } from 'three-kit/blocks/cel_toon_ink.mjs';
import { createNeonLine2 } from 'three-kit/blocks/neon_line2.mjs';
import { createStatelessParticles } from 'three-kit/blocks/stateless_particles.mjs';
import { createTurntableShadowCatcher } from 'three-kit/blocks/turntable_shadow_catcher.mjs';

const W = window.innerWidth, H = window.innerHeight;
const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: false, preserveDrawingBuffer: true });
renderer.setSize(W, H, false);
document.body.appendChild(renderer.domElement);

const scene = new THREE.Scene();
scene.background = new THREE.Color('#0B1021');
const camera = new THREE.PerspectiveCamera(48, W / H, 0.1, 200);
createPmremStudio(renderer, scene, { rimColor: 0x22d3ee, usePmrem: true });

const cel = createCelPalette({ inkColor: 0x090d1f });
const tt = createTurntableShadowCatcher({ radius: 2.2, spinSpeed: 0.8, hopAmp: 0.25 });
tt.mount.add(cel.box(1.6, 1.6, 1.6, 0x24d3f4, { outline: 'edges' }));
scene.add(tt.object);

const ribbon = createNeonLine2({ points: [[-4,0.5,-1],[0,2.6,0],[4,1.0,-1]], color: 0xf43f9e, linewidth: 5, drawStart: 0.2, drawEnd: 2.2 });
const sparks = createStatelessParticles({ preset: 'sparks', count: 70, seed: 1986 });
scene.add(ribbon.object, sparks.object);

const dir = createDirector(camera, {
  beats: [
    { start: 0.0, end: 2.5, preset: 'low_reveal', target: [0, 1.0, 0], tiltUp: 0.6, distance: 7.5 },
    { start: 2.5, end: 5.0, preset: 'hero_orbit', target: [0, 1.2, 0], radius: 7.2, fromAngle: -0.4, toAngle: 0.7 },
  ],
}).register(tt).register(ribbon).register(sparks);

window.renderFrame = (t) => { dir.seek(t); renderer.render(scene, camera); };
window.renderFrame(0);
window.__SCENE_READY__ = true;
</script>
```

### Built-In 3D Mascot Rigs (`three-kit/blocks/mascot_*.mjs`)
- **`mascot_agy.mjs` (`createAgyMascot`)**: Official 3D Antigravity mascot ("AGY") with pearl-white pod head, curved `512×256` OLED visor (`idle` | `coding` + holographic mini-keyboard | `thinking` 4-dot | `boost ^ ^` | `celebrate` stars | `cta_happy`), bundled real PNG chest logo (`three-kit/assets/agy_logo.png`), repulsor thruster glow, detached floating hands, and Google 4-color orbital rings. `await createAgyMascot(...)` before `window.__SCENE_READY__ = true`, then drive via `agy.setState(t, { mood, speaking, visible })` or `dir.register(agy)`.
- **`mascot_claude.mjs` (`createClaudeMascot`)**: Low-poly Claude / Cube-Bot blocky mascot (`palette: 'vermilion' | 'terracotta'`), 4 slender block legs grounded at `y = 0`, compact arm nubs, expressive charcoal eyes (`deadpan | |`, `smug \ /`, `happy`, `shocked`, `thinking`), and baked radial contact shadow. Drive via `claude.setState(t, { expr, speaking })` or `dir.register(claude)`.

### Built-In Camera Grammar (`three-kit/director.mjs`)
- `hero_orbit` — elevated spline arc around `target` (`radius`, `fromAngle`, `toAngle`, `height`, `heightDelta`)
- `whip_pan` — crisp `expo.inOut` swing between two subjects with mid-pan `rollPeak` kick
- `rack_dolly` — smooth dolly push/pull with optional `fromFov` → `toFov` rack zoom
- `low_reveal` — low-angle hero pedestal rise tilting upward (`baseY`, `topY`, `tiltUp`, `distance`)
- `top_slide` — overhead/isometric lateral glide across cards, maps, or dioramas
- `punch_in` — beat-synced kinetic zoom-in with `expo.out` settle
- `custom_spline` — arbitrary `points: [[x,y,z], ...]` + `targets: [[x,y,z], ...]` `CatmullRomCurve3` rails

---

## 3. Multi-Worker Determinism Laws (Zero Chunk-Seam Pops)

`rustren` splits `<three workers="4">` across **4 independent headless Chromium workers** that cold-jump directly to `t = startF / fps` (e.g. `0s`, `3.5s`, `7.0s`, `10.5s`) with zero warm-up.

1. **Pure O(1) seek only**: `window.renderFrame(t)` must depend **solely** on timestamp `t`, never on accumulated `dt`, `requestAnimationFrame`, `Date.now()`, or unseeded `Math.random()`.
2. **GSAP discipline**: Use `createDirector` (`tl.totalTime(t, true)`) and `director.fromTo(target, from, to, start)`. **Never** use relative `.to()` on shared properties across cuts, stateful `onStart`/`onComplete` callbacks, or `Physics2D`.
3. **Particles & Animations**: Use `createStatelessParticles` (`pos(seed, t)`) and `director.bindMixer(mixer)` (`mixer.setTime(t)`). If overriding a rigged bone procedurally (e.g., head-turn after `mixer.setTime`), snapshot immutable base quaternions once at init and `.copy(baseQuat)` every frame before rotating so `premultiply` never accumulates across frames. **Never** use stateful `update(dt)` particle engines (`three.quarks`), `dt` dampers (`camera-controls`, `maath/damp`), or Verlet `SpringBones` with `workers > 1`.
4. **Offline-only assets**: Chromium launches with loopback-only host isolation by default (`--host-resolver-rules`). Never import CDN URLs (`esm.sh`, `unpkg`, Google Fonts) inside `stage.html`.

---

## 4. Offline `.glb` Asset Forge (`scripts/cook_glb.mjs`)

Before dropping any CC0 `.glb` (Kenney, Quaternius, Poly Pizza, Poly Haven) into a scene, cook it offline so SwiftShader stays fast and placement coordinates are exact:

```bash
node scripts/cook_glb.mjs \
  --in raw_download.glb \
  --out out/<project>/assets/hero.glb \
  --target-size 2.0 --max-tris 35000 --max-tex 1024
```

- Outputs `hero.glb` (normalized to `2.0` units max extent, X/Z centered at `0`, feet grounded at `y = 0`, simplified `<= 35k` tris, textures `<= 1024px`) **plus** `hero.meta.json` (exact `bounds`, `triangles`, `animations`).
- Load with `three-kit/blocks/glb_prop.mjs`:
  ```js
  const prop = await loadGlbProp('./assets/hero.glb', { scale: 1.0, clip: 0 });
  scene.add(prop.object);
  dir.register(prop);
  ```

---

## 5. Scene Composition, Caching & Layered Cache Split

```html
<scene width="720" height="1280" fps="30" duration="10.0" background="#060918">
  <!-- Opaque base layer: auto-cached in .rustren_cache/ + FFmpeg Direct-Overlay Fast-Path -->
  <three src="stage.html" x="0" y="0" width="720" height="1280" workers="2" />
  <!-- Rust native typography/captions re-render in <1s on <three> cache HIT -->
  <text x="360" y="180" anchor="center" font-size="64" font-weight="bold" color="#FDE047">TITLE</text>
  <audio src="assets/bgm.wav" volume="0.95" />
</scene>
```

- **Composite QA Gate**: After adding any 2D overlay (text, caption, rect pill, badge) on top of a `<three>` layer, run **one** `snapshot_scene` check of the composite at a representative `t` before the final render to catch 2D-overlay vs 3D-subject collisions (e.g. hero face behind a pill), not just layer-box diagnostics.
- **Smart Content-Addressed Cache**: `rustren` hashes `stage.html`, `scripts/render_three.mjs`, `three-kit/` (when imported), and all local sidecars (`.glb`, `.png`, `.json`, `.mjs`, `.wasm`, shaders) while ignoring sibling `scene.html` edits—so text, caption, timing, and audio revisions re-render in **~1–3 seconds**.
- **Layered `<three>` Cache Split (Pro Pattern)**: For complex scenes, separate a heavy static environment (`<three src="env.html" alpha="false" workers="4" />`) from a transparent hero pass (`<three src="hero.html" alpha="true" workers="2" />`). Re-choreographing the hero hits **0ms cache** on the heavy environment!
- **Draft & Env Overrides**: `rustren render scene.html --draft` automatically downscales `<three>` to draft resolution & `<=12fps` without double-shrinking. Optional env overrides: `RUSTREN_THREE_BACKEND=auto|gpu|llvmpipe|swiftshader` (`auto` prefers GPU EGL → Mesa `llvmpipe` AVX2 → SwiftShader), `RUSTREN_THREE_TIMEOUT_MS=90000`, `RUSTREN_THREE_CRF=18`, `RUSTREN_THREE_PNG=1`.
- **Conformal 2D Facial Expressions & Auto WAV Lip-Sync (`face_2d.mjs`)**: Call `attachFace2D(hero, { style, role })` to automatically raycast-conform a skin-tight 512×512 2D vector CanvasTexture face onto the `Head` bone (`+3mm` offset, keeping the real 3D nose clean!). Pair with `loadWavEnvelope('./vo.wav', fps)` and `face.setState(t, { expr, audioAmp: env.sampleAt(t), lookX, blush, sweat })` after `hero.setClipPose(..., { blink: false })` for expressive anime/vector/manga acting & bit-exact lip-sync across `--workers N`.
- **3D-to-2D NPR Animation Styles (`npr_2d_styles.mjs`)**: Turn any 3D `.glb` or rigged `SkinnedMesh` humanoid into genuine 2D animation with free 360° camera rotation (zero 2D card flattening) and faster-than-PBR CPU rendering. Supports 3 built-in styles via `applyNprToHumanoid()` / `applyNprToObject()` + `createNprPostPass()`: `'anime'` (2-step cel + Spider-Verse Ben-Day halftone shadow + crisp rim + ink outline + `steppedTime(t, 12)` on-twos), `'vector'` (Kurzgesagt flat matte 2-plane graphic + telephoto `FOV 21°` + zero outline), and `'manga'` (3-ink Risograph/Sumi + 45° screentone + G-pen variable ink + 12fps paper grain). Set `renderer.toneMapping = THREE.NoToneMapping` for pure graphic 2D colors.
- **Offline `.glb` / Mixamo `.fbx` & CC0 Quaternius Humanoid Retargeting (`modular_humanoid.mjs`)**: For 54-bone Mixamo-rigged `.glb` characters (including Sketchfab/Blender exports with flattened rest bones or A-pose bind poses), use `loadModularHumanoid` + `loadClips('/starter-mocap/quaternius_ual_basic_cc0.glb')` (12 bundled CC0 1.0 basic clips out-of-the-box: `Idle_Loop`, `Idle_Talking_Loop`, `Walk_Loop`, `Jog_Fwd_Loop`, `Sprint_Loop`, `Jump_*`, `Sitting_*`, `Dance_Loop`, `Interact`) OR `loadClip('/mocap/Run.fbx', { mode: 'hybrid', inPlace: 'auto', autoFloor: true })` + `setClipPose()` / `blendClips()`. Uses pure-roll rest-aligned hybrid conjugacy (`O_roll`), automatic root-velocity extraction (`clip.rootVelocity.z`), per-clip sole floor calibration, and bit-exact `--workers N` determinism. Never commit raw Adobe Mixamo `.fbx` files to public repos (see `assets/starter-mocap/README.md`).
- **CPU VPS Budget & Zero-Loss 2.3× Speedup (`fxaa_renderer.mjs`)**: Target `720×1280` (9:16) or `1280×720` (16:9) @ `24–30fps`, `<35k` triangles per scene, single-pass materials. **Always** set `WebGLRenderer({ antialias: false })` on CPU `llvmpipe` and wrap rendering with `createFastFxaaRenderer` (`three-kit/blocks/fxaa_renderer.mjs`): software 4× MSAA (`antialias: true`) costs **+500–920 ms/frame**, whereas Backbuffer-Copy pure-sRGB FXAA costs **~19 ms/frame** with **9.9/10 visual parity** (verified: cuts a 32s 768-frame Cinemascope forest film from `353.7s` to **`151.0s`**, a **2.34× end-to-end speedup**, with zero offscreen linear-alpha milky-glass/steam shift). Freeze `matrixAutoUpdate = false` on large static prop groups and keep `workers` evenly dividing `cpus` (e.g. `workers="4"` on 8 vCPU so `LP_NUM_THREADS = floor(8/4) = 2` saturates all cores without extra Chromium boot overhead).
