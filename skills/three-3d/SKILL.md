---
name: three-3d
description: Hybrid 2.5D/3D video workflow pairing zero-framework 1-canvas Three.js (headless Chromium via puppeteer-core) with rustren native compositing. Use for 3D characters, 2D ink-outlined cards inside a 3D gliding-camera world, 3D product showcases, and 3D data/globes.
---

# three-3d — Hybrid 2.5D/3D Stage + Rustren Compositor

Use this skill when a scene needs **true 3D depth, gliding camera fly-throughs, PBR studio lighting, or 2D-cards-in-a-3D-world**—without the React/Remotion overhead.

## 1. The Hybrid Contract
1. **3D Stage (`out/<project>/stage.html`)**: Single `<canvas>` Three.js ESM page (zero React, zero bundler). Must expose:
   - `window.renderFrame(t)` — deterministic render for elapsed seconds `t` (never rely on `requestAnimationFrame`).
   - `window.__SCENE_READY__ = true` once textures/models are loaded.
2. **Pre-render to MP4**:
   ```bash
   node scripts/render_three.mjs \
     --html out/<project>/stage.html \
     --out out/<project>/assets/stage.mp4 \
     --width 720 --height 1280 --fps 30 --duration 6.0
   ```
3. **Composite in `rustren` (`out/<project>/scene.html`)**: Place `<video src="assets/stage.mp4" />` as the base layer, then overlay crisp `rustren` kinetic typography, badges, captions, and audio.

## 2. Style Bible (Anti-PPT 2.5D/3D Rules)

### A. 2D Characters / Cards Inside a 3D World
- Draw crisp **2D ink-outlined characters, speech cards, or UI panels** onto an offscreen `<canvas>` (`CanvasTexture` with `SRGBColorSpace` + `anisotropy = 8`), then mount them on 3D `PlaneGeometry` / `RoundedBox` meshes at staggered `z` depths (`z = 0`, `-1.5`, `-3.2`).
- This gives you **sharp 2D editorial illustration + real 3D parallax, shadows, and camera fly-through** at minimal polygon cost.

### B. 3-Point Studio Lighting (Mandatory)
- **HemisphereLight** (warm sky `#FFF5EB`, cool ground `#93C5FD`, intensity `1.0–1.2`) so shadows never turn muddy black.
- **Key DirectionalLight** (`#FFF1E6`, intensity `2.0–2.4`, `castShadow = true`) from front-top-right.
- **Rim DirectionalLight** (`#60A5FA` or accent hue, intensity `1.2–1.6`) from back-left to separate silhouettes.
- Always enable `ACESFilmicToneMapping` (`toneMappingExposure = 1.1`).

### C. Gliding Camera & Anti-Static Motion
- Never park the camera dead-still. Use continuous **dolly push-in**, **gentle orbital arc**, or **fly-through cuts** between 3D depth planes.
- Give hero props/characters **squash-and-stretch**, **secondary motion** (antennas, floating dust/stars, blinking eyes), and a dynamic **ground shadow disc** that shrinks/fades as the subject hops.

### D. VPS CPU (SwiftShader) Performance Budget
- Target `720×1280` (9:16) or `1280×720` (16:9) @ `30fps` for fast renders (~2–4 fps on CPU SwiftShader → 10s clip in ~60–90s).
- Keep geometry clean (<50k triangles) and avoid heavy multi-pass SSAO/DoF shaders unless needed.
