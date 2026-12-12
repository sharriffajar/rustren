# Hybrid Architecture: Rustren + Zero-Framework Headless Chromium (Three.js)

## Core Positioning

`rustren` is not just a replacement for Chromium—it is a **high-speed native Rust compositor and render accelerator** that removes browser/framework overhead while letting you keep full browser-grade visual quality (Three.js, WebGL, PBR lighting, `.glb` models, custom shaders) whenever a scene actually needs it.

### Why Traditional Browser Video Engines Are Slow

Browser-based video tools (e.g., Remotion) are not slow solely because of Chromium. They are slow because of the **overhead stacked on top of Chromium**:
- React virtual DOM reconciliation & re-renders on every frame.
- CSS layout reflows and bundler overhead (Webpack/Vite).
- Forcing 100% of 2D typography, flat shapes, transitions, and audio through a full browser pipeline.

### The Hybrid Split

| Workload | Engine | Why |
|---|---|---|
| 2D kinetic typography, layouts, charts, transitions, audio, final MP4 compositing | **`rustren` (Native Rust)** | Deterministic, zero browser overhead, renders in seconds. |
| 3D WebGL, PBR materials, dynamic shadows, `.glb`/`.gltf` models, shaders | **Zero-framework 1-canvas Headless Chromium (`Three.js` ESM)** | Full 3D quality with zero React/DOM overhead. |

## How the Deterministic Bridge Works

1. Write a standalone HTML file with a single `<canvas>` running `Three.js` ESM directly (no React, no bundler).
2. Expose a deterministic `window.renderFrame(t)` function driven by elapsed seconds `t` (zero `requestAnimationFrame` jitter or dropped frames, even on CPU-only VPS via SwiftShader).
3. Drive frames from Node (`puppeteer-core` / Playwright) and pipe PNG frames straight into `ffmpeg` (`image2pipe` → H.264 MP4 or WebM) under `out/<project>/assets/`.
4. Composite the rendered 3D clip inside `rustren` via `<video src="assets/clip.mp4" />` alongside crisp `rustren` typography, badges, transitions, and audio.

## Verified Benchmarks (CPU-only 8 vCPU VPS)

- **`Mochi Bot` 3D Short (720×1280 @ 30fps, 4.0s / 120 frames):**
  - Three.js 1-canvas Chromium (SwiftShader) → H.264 MP4: `26.91s`
  - `rustren` compositing (badge, word-by-word kinetic title, caption): `6.96s`
- **Long-Form Hybrid Story (1080×1920 @ 30fps, 67.16s / 2,015 frames + audio):**
  - `rustren` FFmpeg Direct-Overlay Fast-Path (packed-strip overlay + zero libav C linkage): **`60.50s` wall** (`855.9 ms` total Rust overlay render time, `714 MB` peak RAM — matching pure `ffmpeg` x264 ceiling, **5.29× faster** than unoptimized decode/re-encode pipeline).
  - Full 2D native `rustren` equivalent (71 SVGs + audio, 2,015 frames): **`30.19s` wall** (`678 MB` peak RAM).

## Roadmap for First-Class Support

1. **Reusable CLI helper (`scripts/render_three.mjs`)** accepting `--html`, `--out`, `--width`, `--height`, `--fps`, `--duration`.
2. **Alpha video decoding (`yuva420p` / VP9 WebM)** in `rustren`'s `<video>` layer so 3D renders can float transparently over any `rustren` background.
3. **Dedicated skill (`skills/three-3d/SKILL.md`)** documenting the `window.renderFrame(t)` contract and `out/<project>/assets/` handoff.
