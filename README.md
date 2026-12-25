<p align="center">
  <img src="assets/logo.png" alt="Rustren Logo" width="240" />
</p>

# rustren

[![Security: A — Skills Directory](https://www.skillsdirectory.com/api/skills/sharriffajar-rustren/badge)](https://www.skillsdirectory.com/skills/sharriffajar-rustren)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/rustren/)

Browserless video render engine in Rust — built to be **fast** and **predictable for AI-generated video**.

> **Try Online (Zero Install):**
> - **Web Studio (PWA, Bring-Your-Own-Key (BYOK) AI Director + Browser WebM/PNG + MP4 via API):** https://nvm.web.id/rustren/studio/
> - **Hosted Render API (Experimental, AI-discoverable):** https://nvm.web.id/rustren/api/ ([`llms.txt`](https://nvm.web.id/rustren/llms.txt) · [Request API token](https://nvm.web.id/contact/))
> - **Public Asset Catalog (44 Free Assets: Backdrops, Overlays, Video Loops & CC0 Audio):** https://nvm.web.id/rustren/studio/assets/catalog/catalog.json
> - **Project Homepage:** https://nvm.web.id/rustren/

| Start Here | Best For | Entrypoint |
| :--- | :--- | :--- |
| **Visual Browser Editor** | Interactive editing, BYOK AI Director, Frame Notes, 44 free assets | [Rustren Studio](https://nvm.web.id/rustren/studio/) |
| **CLI (`rustren`)** | Zero-clone prebuilt binary (`.exe`/Linux/macOS/Termux), 150+ fps MP4, `rustren update` self-updater | [Quick Install](#quick-install-prebuilt-binary--no-rust-or-git-clone-required) |
| **AI Agent / MCP** | Claude Code, Cursor, Antigravity (pair with LottieFiles Creator MCP) | `rustren mcp` + [AGENT-QUICKSTART.md](AGENT-QUICKSTART.md) |
| **HTTP Render API** | Serverless / programmatic cloud MP4 & `/snapshot` rendering | `rustren serve` / [`llms.txt`](https://nvm.web.id/rustren/llms.txt) |

> **Pipeline:** `JSON` → **Compiler (IR)** → **Schema Validate** → **Preview (`snapshot` / `layout`)** → **Renderer** → `MP4`

### 30-Second Zero-Clone Start (No Rust / Cargo Required)
```bash
# Linux / macOS / Termux:
curl -fsSL https://raw.githubusercontent.com/sharriffajar/rustren/main/scripts/install.sh | sh
# Windows (PowerShell):
# irm https://raw.githubusercontent.com/sharriffajar/rustren/main/scripts/install.ps1 | iex

rustren doctor                  # verify ffmpeg, runtime, skills & update status
rustren init my-video           # scaffold ready-to-render project (--template 2d)
rustren render my-video/scene.json -o out.mp4
rustren update                  # self-update prebuilt binary + 3D runtime + skills (no Cargo!)
```

`rustren` compiles declarative **JSON** scenes into MP4 videos or PNG snapshots without a headless browser, DOM, or Chromium engine. Pre-encode raster frames are deterministic and inspectable. See [SCHEMA.md](SCHEMA.md) for the scene reference and [AGENT-QUICKSTART.md](AGENT-QUICKSTART.md) for the AI agent playbook.

## Teaser — Rustren Showreel (31.8s, 24fps, 7 Acts — 2D + Jolteon 3D + Clipen 2D)
**100% Rust, no browser, no GPU required. `JSON in → MP4 out.`**

- **Source JSON:** [examples/showreel.json](examples/showreel.json) (`schema v1.2`, `72` root layers, `7` acts combining Pure-Rust 2D compositing, native CPU OpenPBR 3D via `scene3d` / Jolteon, procedural vectors via `vector2d` / Clipen, bundled Allo fonts, and stereo audio)
- **Generator & 3D Sources:** [build_showreel.py](examples/showreel/scripts/build_showreel.py), [gyro.sculta](examples/showreel/scripts/gyro.sculta), [hero_engine.sculta](examples/showreel/scripts/hero_engine.sculta), and [examples/showreel/assets/](examples/showreel/assets)
- **Output MP4:** [assets/showreel.mp4](assets/showreel.mp4) (`1280×720 @ 24fps`, `31.8s` / `764` frames, `3.5 MB`, `H.264` + stereo `AAC` @ `-15.5 LUFS`)
- **Hardware & Provenance:** `8 vCPU` Intel Xeon E5-2630 v4 @ 2.20GHz, `15 GiB` RAM (CPU-only, `libx264` via `ffmpeg`, measured on `rustren v0.8.1`, Dec 2026)

| Command / Metric | Measured on `examples/showreel.json` (`v0.8.1`, CPU-only) |
| :--- | :--- |
| **`rustren validate --strict --check-assets`** | `0.37s` (`0` warnings, both `scene3d` OpenPBR layers `strict=PASS`) |
| **`rustren layout --samples 5 --diagnose`** | `0.08s` (`0` overlap / clipping issues) |
| **`rustren gate`** | `1.76s` (`PASS`: schema + lint + 3 frame probes + layout) |
| **`rustren snapshot` (16-frame 4×4 sheet, incl. 7 CPU 3D frames)** | `6.57s` (`2640×1520` PNG, no FFmpeg) |
| **`rustren render --draft` (`854×480 @ 12fps`, 382 frames)** | `66.46s` (full 2D + CPU OpenPBR 3D + Clipen 2D + AAC audio) |
| **Final MP4 (`1280×720 @ 24fps`, 764 frames)** | `3.5 MB` (`-15.5 LUFS`, `-1.7 dBTP`, `0` black frames) |

<details>
<summary><strong>7-Act Showreel Breakdown (<code>examples/showreel.json</code>)</strong></summary>

| Act | Time | Highlights |
| :--- | :--- | :--- |
| **Act 1 — Hook** | `0.00s – 4.20s` | Hard-cut kinetic typography (`ZERO BROWSER.` → `ONE 26 MB BINARY.`) over animated Clipen orbital rings |
| **Act 2 — Benchmark & Footprint** | `4.20s – 10.60s` | Linear-scale runtime comparison (`1,840 MB` Chromium stack vs `26 MB` single binary) + staggered KPI cards |
| **Act 3 — Jolteon 3D Gyroscope** | `10.60s – 15.20s` | Native CPU OpenPBR `scene3d` (`showreel_gyro.glb`), 360° cyclorama, CSM shadows, AgX tonemapping, 3-axis animated gimbals & pulsing emissive core |
| **Act 4 — 3D Engine + Clipen HUD** | `15.20s – 21.20s` | Single-GLB 4-stroke combustion engine cutaway (`hero_engine.glb`) synced 1:1 with live Clipen cylinder-pressure telemetry across Intake, Compress, Power, and Exhaust |
| **Act 5 — Clipen 2D Procedural** | `21.20s – 24.40s` | Math-driven harmonic waveforms, orbiting radar sweep, and 12-band spectrum driven by `vars.phase` |
| **Act 6 — Zero-Disk Pipeline** | `24.40s – 28.40s` | Staggered 2.5D perspective pipeline cards (`JSON v1.2` → `Jolteon 3D` → `Clipen 2D` → `FFmpeg Pipe`) |
| **Act 7 — Finale** | `28.40s – 31.80s` | Spring-animated logo with unclipped Clipen orbital halos and repository callout |

</details>

https://github.com/user-attachments/assets/b87f7d5c-b97f-4f40-a8fa-d2210433dc68

> Full 31.8s `1280×720 @ 24fps` MP4 (with synchronized stereo audio): [assets/showreel.mp4](assets/showreel.mp4)

## Zero-Encode Preview (`snapshot` & `layout`) — AI One-Shot Loop
Unlike traditional video pipelines that force you to encode a full MP4 just to check alignment, `rustren` lets AI agents and developers inspect any timestamp in seconds:

![Rustren contact sheet preview](assets/showreel_sheet.png)

```bash
# Render 16 keyframes across all 7 acts (including 7 CPU OpenPBR 3D frames) into one 4x4 contact sheet (~6.6s, no FFmpeg)
rustren snapshot examples/showreel.json -t 1.2,3.2,5.1,6.6,8.4,11.2,13.0,14.8,16.0,17.6,18.7,20.4,22.2,23.6,26.4,30.4 --sheet --cols 4 -o assets/showreel_sheet.png

# Or inspect exact computed bounding boxes & overlap diagnostics as JSON (~80ms)
rustren layout examples/showreel.json --samples 5 --diagnose --issues-only

# Watch mode: re-validate and re-render the active frame on every save
rustren watch examples/showreel.json -t 8.4 -o preview.png

# Fast 480p / 12fps motion preview (--draft defaults to crf=28, preset=ultrafast, scene3d spp=1)
rustren render examples/showreel.json -o preview.mp4 --draft

# Visual regression test: compare two scenes at timestamp t and fail if MAE > threshold
rustren diff baseline.json current.json -t 1.5 --threshold 0.01 --out diff.png

# Structural regression: what changed in the scene graph (no render), exit 1 on any diff
rustren diff before.json after.json --structural
```

## Architecture & Why Browserless?
- **Pure-Rust Raster Pipeline**: Combines `tiny-skia` (2D vector/compositing), `cosmic-text` (text shaping & rich spans), `resvg` (SVG rendering), `taffy` (Flexbox layout), and `rayon` (parallel frame rendering), piped directly to `ffmpeg` for H.264 MP4 output.
- **Built-in Render Caches**: Static background prefix snapshotting, thread-local SVG raster/tree caches, and blurred-layer caching avoid re-computing unchanged pixels across frames.
- **Deterministic Raster Frames & Inspectable Layout**: The same scene produces identical pre-encode RGBA frames across runs. *(MP4 byte output depends on the H.264 encoder, preset, and CRF; set `RUSTREN_HW_ENCODER=off` with pinned `--preset` and `--crf` for cross-machine reproducibility.)*

### Alternatives Considered
| Approach | Trade-offs vs `rustren` |
| --- | --- |
| **Headless Chromium / Playwright** | Full web CSS/JS fidelity, but heavy (~300 MB+ browser binary), slow cold starts, high RAM per worker, and harder to sandbox on public VPSs. |
| **Remotion (React + Chromium)** | Mature React ecosystem, but requires Node.js + Chromium runtime and executes arbitrary JS rather than a validated declarative schema. |
| **Raw `ffmpeg` filter_complex** | Zero browser overhead, but fragile for complex Flexbox layouts, rich typography, 2.5D transforms, and AI-authored iterative editing. |

## Input Format (JSON)
`rustren` compiles one strict declarative JSON scene format to its Intermediate Representation (IR):
- **JSON (`.json`)**: Compact declarative scene schema for AI generation and programmatic pipelines.

```bash
# Validate and render from declarative JSON:
rustren validate examples/showreel.json --strict
rustren render examples/showreel.json -o showreel.mp4
```

## Key Features
*(Full field-level reference in [SCHEMA.md](SCHEMA.md) and machine-readable [schema.json](schema.json).)*
- **Capability Registry & Version Gate**: `rustren capabilities` publishes renderer version (`1.2`), schema version (`1.2`), supported features, and HTTP API contracts.
- **Layout, 2.5D & Typography**: Flexbox (`taffy`), 2.5D perspective & `track_matte`, non-uniform `scale_x`/`scale_y` & custom `pivot`, rich text spans & RTL/BiDi, built-in per-char/word `text_animator`, dynamic text (typewriter/counter/timecode), `clip_feather`, `wave_warp` (transverse & longitudinal `stretch_x`/`stretch_y`), gradients, blur, shadow, and blend modes.
- **Composition Profiles & Timelines**: Multi-aspect-ratio `profiles` (`--composition <name>`) and global, local, or `series` timelines with overlap.
- **Anti-OOM Media & A/V Sync**: Windowed LRU `video` decoder for long clips (`playback_rate` including reverse, `loop`, animatable `focal_x`/`focal_y`, `luma_key`, trim/volume) and multi-track `audio` with fades and ducking.
- **Advanced Motion**: Multi-stop `keyframes[]`, precompiled math `expr`, custom `spring` physics, `cubic_bezier` + Penner easings, color interpolation, and SVG path/stroke animation.
- **AI Authoring & Debugging**: Zero-encode `snapshot` & `layout` diagnostics (CLI, MCP, and HTTP API), `validate` linting (`--strict-determinism`, `--fix`, `--error-format json`), a single `gate` command (schema + capabilities + lint + blank-frame probes + optional video QA), `diff --structural` scene-graph comparison, `--profile` timing breakdown, and `SKILL.md` auto-installed to `~/.claude/skills/rustren/SKILL.md` by the 1-liner installers.
- **Native CPU 3D (`scene3d` layer, Jolteon)**: zero-dependency `jolteon-cpu` renderer embedded in rustren with OpenPBR, CSM shadows, TAA/FXAA, AgX tonemapping, glTF TRS animation, transparent RGBA compositing over 2D layers, smart BVH/IBL reuse, and `--strict` oracle telemetry in `rustren validate --strict`.

## Prerequisites & Installation
- **`ffmpeg`** (and `ffprobe` for `video` layers) available in `PATH`
- **Automatic GPU Hardware Encoding**: Probes for a working GPU H.264 encoder (`h264_nvenc`, `h264_amf`, `h264_videotoolbox`, `h264_qsv`; Windows priority NVENC → AMF → QSV) by default and falls back cleanly to `libx264` CPU encoding when unavailable. Override with `RUSTREN_HW_ENCODER=off` (force CPU) or an explicit encoder name (e.g. `h264_amf`).
- **3D rendering**: default build is pure-CPU (`jolteon-cpu`, no Vulkan/Metal/wgpu driver required). Select `--3d-backend auto|cpu|gpu`; building with the optional `--features gpu` flag wires the native `jolteon-gpu` backend (Vulkan ray queries on Linux/Windows, Metal on macOS). `auto` uses the GPU when a compatible adapter is available and falls back to CPU otherwise; explicit `gpu` returns an actionable error when unavailable.
- **Optional web layers**: `web` layers call an external `cef-rs-renderer` sidecar (`RUSTREN_CEF_BIN` or `PATH`); rustren never links `libcef.so` or a `cef` crate. Scenes without `web` layers have zero sidecar overhead/dependency.

### Quick Install (Prebuilt Binary — No Rust or Git Clone Required)
Always installs the latest prebuilt binary (`.exe` / Linux `x86_64` & `aarch64` / macOS Apple Silicon / Android Termux) + companion 3D runtime + the root and genre agent skills registered in [skills/manifest.json](skills/manifest.json). Upgrade anytime with `rustren update` (SHA-256 verified self-update):

**Linux (`x86_64`) / macOS (`Apple Silicon`) / Android Termux (`aarch64`):**
```bash
curl -fsSL https://raw.githubusercontent.com/sharriffajar/rustren/main/scripts/install.sh | sh
```

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/sharriffajar/rustren/main/scripts/install.ps1 | iex
```

### Install via Cargo (`crates.io`)
> **Note:** Starting in `v0.8.x`, `rustren` depends on vendored local path crates (`jolteon-*`, `clipen-*`) without published crates.io versions. For the latest release, use the prebuilt binary installer above or [Build from Source](#build-from-source); `cargo install rustren` may install an older published version until those sub-crates are published.

```bash
cargo install rustren
```

### Install AI Agent Skills (40+ Agents via `skills.sh`)
```bash
npx skills add sharriffajar/rustren
```
Installs the root `rustren` skill plus 1 genre skill registered in [skills/manifest.json](skills/manifest.json) (`lyric-video`).

### Build from Source
```bash
git clone https://github.com/sharriffajar/rustren.git
cd rustren
cargo build --release
# Binary will be at ./target/release/rustren

# Iteration build: no LTO and opt-level 2, so rebuilds are roughly 2x faster
cargo build --profile release-fast
# Binary will be at ./target/release-fast/rustren
```

### Build Natively on Android / Termux (`aarch64-linux-android`)

`cargo check --no-default-features` is the slim, server-less Android/Termux target
(no axum/tokio/desktop-server code); the default build remains pure-CPU and
zero-browser with no Vulkan/Metal/wgpu requirement.

```bash
pkg install rust clang make pkg-config ffmpeg
cargo check --no-default-features
cargo build --release --no-default-features
# Binary: ./target/release/rustren (Termux aarch64)
```

Runtime notes for native Termux:
- System fonts fall back to `/system/fonts` when `FontSystem::new()` finds no
  fontconfig database (Android/Termux detection via target + `TERMUX_VERSION` /
  `PREFIX`).
- Desktop-only `/dev/dri/renderD128` VAAPI probing is guarded by path existence
  and safely skips on Android; use `RUSTREN_HW_ENCODER=off` or `libx264` if no
  hardware H.264 encoder is available.
- Optional `web` layers require an external `cef-rs-renderer` sidecar; it is
  never linked into the Termux binary.

## Quick Start
Save a minimal scene as `hello.json`:
```json
{
  "schema_version": "1.1",
  "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0, "background": "#0F172A" },
  "layers": [
    {
      "type": "rect",
      "x": 640,
      "y": 360,
      "width": 520,
      "height": 180,
      "radius": 24,
      "color": "#2D4AF2",
      "anchor": "center",
      "skew_x": -12,
      "animations": [
        { "property": "scale", "from": 0.8, "to": 1.0, "start_sec": 0.0, "end_sec": 0.6, "easing": "spring" }
      ]
    },
    {
      "type": "text",
      "x": 640,
      "y": 360,
      "font_size": 64,
      "font_weight": "bold",
      "color": "#FFFFFF",
      "anchor": "center",
      "dynamic": { "mode": "typewriter", "text": "rustren", "start_sec": 0.1, "end_sec": 0.9 }
    }
  ]
}
```

Validate, preview a frame, and render to MP4:
```bash
rustren validate hello.json
rustren snapshot hello.json -t 1.0 -o preview.png
rustren render hello.json -o hello.mp4
```

## CLI Commands
```bash
# Inspect renderer capabilities (JSON)
rustren capabilities

# Validate, auto-repair, and lint a scene before rendering
rustren validate scene.json --strict-determinism --error-format json
rustren validate scene.json --fix --in-place

# One-command gate: schema + capabilities + lint + frame probes, plus optional MP4 audit
rustren gate scene.json
rustren gate scene.json --video out.mp4 --allow-warnings

# Build a multi-segment composition from a manifest (content-addressed segment cache)
rustren build manifest.json -o final.mp4
rustren build manifest.json -o preview.mp4 --draft --no-cache

# Structural diff: path-level scene-graph comparison with no render (exit 1 on any diff)
rustren diff before.json after.json --structural

# Render a single frame or contact sheet to PNG (no FFmpeg encode)
rustren snapshot scene.json -t 1.5,5.6,14.5 --sheet -o sheet.png

# Inspect computed layer bounding boxes & layout diagnostics
rustren layout scene.json -t 5.0

# Fast 480p / <=12fps motion preview (defaults to crf=28, preset=ultrafast; explicit --crf/--preset override)
rustren render scene.json -o preview.mp4 --draft

# Render scene to MP4 (supports --composition <profile>, --draft, --crf, --preset, --profile)
rustren render scene.json -o output.mp4 --composition portrait --crf 20 --preset fast --profile

# Explore bundled examples, detect audio beats, watch/diff, or launch local Studio/Preview
rustren examples
rustren beats track.mp3
rustren studio scene.json
rustren preview scene.json

# Start the HTTP render API server or MCP stdio server
rustren serve --port 8080
rustren mcp scene.json
```

### Optional Web Layer Sidecar (`web` layer)

Rustren stays browserless: adding a `"type": "web"` layer (alias `"cef"`) never
links `libcef.so` or a `cef` crate. The layer invokes an external
`cef-rs-renderer` executable discovered from `RUSTREN_CEF_BIN` or `PATH` and
composites its PNG frame into the timeline:

```json
{ "type": "web", "x": 0, "y": 0, "width": 640, "height": 360, "src": "card.html" }
```

Sidecar contract (per rustren frame; URL is a `file://` URL and the HTML
directory is passed via `--allow-file-root`):
```text
cef-rs-renderer render-frame --url <file-url> --frame <n> --width <w> --height <h> --fps <fps> \
  --output <frame.png> --allow-file-root <dir> [--cef-dir <cef-dir>] --overwrite --json
```
`--cef-dir` is forwarded when `RUSTREN_CEF_DIR` or `CEF_PATH` is set. If the
sidecar binary is missing, rendering returns an actionable installation hint.
`cef-rs-renderer` requires even dimensions for `yuv420p`; odd `web` dimensions
emit a `WEB_ODD_DIMENSIONS` validation warning and rustren safely rounds up to
the nearest even size before requesting the frame, then crops back to the
logical layer size during compositing. Scenes without `web` layers spawn no
sidecar and have zero extra dependency/overhead.

## MCP Server for AI Agents (`rustren mcp`)
`rustren mcp scene.json` speaks JSON-RPC 2.0 over stdio, so an agent can close the
author → measure → repair loop without shelling out. Available in every build
(no `pro` feature gate).

| Tool | Purpose |
|---|---|
| `get_scene_summary`, `get_layer_details` | Inspect canvas & full per-layer JSON without mutating disk |
| `add_layer`, `remove_layer`, `update_layer`, `add_animation`, `update_animation`, `reorder_layers`, `update_canvas`, `patch_scene` | Transactional scene editing (including RFC 6902 JSON Patch); fully validated before atomic write — original scene stays untouched on any error |
| `validate_scene` | Unified validation pipeline (unknown fields, capabilities, lint, assets optional determinism) |
| `snapshot_scene` | Render `t`/`times` to PNG (or contact `sheet`) and return inline MCP `image/png` content directly for vision inspection |
| `inspect_layout` | Computed boxes + measured text, optional `diagnose` (instant `<10ms` fast path on static layers) |
| `diff_scenes` | Visual regression against another scene at `t` |
| `render_preview` | Fast draft preview MP4 (default 480p / 12fps / crf 28 / ultrafast) for cheap motion checks |
| `render_video` | Full-resolution MP4 render (`crf`, `preset`, `composition`) |
| `detect_beats`, `qa_video`, `check_update` | Audio beat timestamps, post-render black/freeze/loudness QA, and read-only update check for AI agents |

## HTTP Render API (`rustren serve`)
Single-node, in-memory async job queue server (no external DB/persistence; horizontal scaling requires an external queue). Authenticate protected endpoints via `Authorization: Bearer <API_KEY>` or `x-api-key: <API_KEY>` when `RUSTREN_API_KEY` is set:
```bash
RUSTREN_API_KEY=your-secret rustren serve --host 0.0.0.0 --port 8080 --workers 2
```

| Method | Path | Auth | Description |
| --- | --- | --- | --- |
| `GET` | `/` or `/llms.txt` | Public | AI-readable Markdown API discovery guide |
| `GET` | `/health` | Public | Health check, worker count, active jobs |
| `GET` | `/capabilities` | Public | Renderer capability registry & HTTP API contracts |
| `GET` | `/schema` | Public | JSON Schema (`schema.json`) |
| `GET` | `/guide` | Public | Scene authoring guide (`SCHEMA.md`) |
| `POST` | `/validate` | API Key | Validate & lint a scene JSON payload |
| `POST` | `/layout` | API Key | Computed bounding boxes & overlap/clip diagnostics (`{"scene", "time"?}`) |
| `POST` | `/snapshot` | API Key | Zero-encode PNG frame or contact sheet (`{"scene", "times"?, "sheet"?, "cols"?}`) |
| `POST` | `/jobs` | API Key | Submit an async MP4 render job (`202 Accepted`) |
| `GET` | `/jobs/:id` | API Key | Poll job status (`queued`, `processing`, `completed`, `failed`) |
| `GET` | `/jobs/:id/video` | API Key | Download rendered `video/mp4` |

### Security & Resource Limits (`rustren serve`)
- **SSRF Protection** ([src/security.rs](src/security.rs)): Remote `http://`/`https://` URLs are DNS-resolved and validated before fetching, blocking non-public IP ranges including loopback (`127.0.0.0/8`, `::1`), private (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7`), CGNAT (`100.64.0.0/10`), link-local/metadata (`169.254.0.0/16`, `fe80::/10`), multicast, broadcast, and unspecified addresses. Local filesystem `src` paths are **disabled by default** in `serve` mode (opt-in via `--allow-local-paths`).
- **LLM Proxy Auth Gate**: `POST /llm-proxy` is disabled (`403 Forbidden`) unless `RUSTREN_API_KEY` is configured on the server, preventing unauthenticated open-relay abuse.
- **Job & Server Limits**: Enforceable via CLI flags on `rustren serve`: `--max-duration-secs` (default `60.0`), `--max-width` (`1920`), `--max-height` (`1920`), `--max-pixels` (`1080*1920`), `--max-fps` (`60`), `--rate-limit` (`30` req/min/IP), and `--ttl-secs` (`3600`).

## SDK Types
Type definitions matching `schema.json` are included for AI pipelines:
- **TypeScript:** [sdk/typescript/rustren.d.ts](sdk/typescript/rustren.d.ts)
- **Python:** [sdk/python/rustren_types.py](sdk/python/rustren_types.py)

Both files are generated from the schema. After editing `schema.json` run:

```bash
python3 scripts/gen_sdk.py          # rewrite both SDK files
python3 scripts/gen_sdk.py --check  # exit 1 when they are stale
```

`cargo test` enforces the same parity (`tests/sdk_parity.rs`), so a stale SDK fails the build
even without Python.

## Examples
Browse [examples/](examples) for full scenes you can validate or render directly, including:
- [examples/showreel.json](examples/showreel.json) — 31.8-second, 7-act schema `v1.2` flagship showreel combining Pure-Rust 2D compositing, native CPU OpenPBR 3D (`scene3d` / Jolteon gyroscope & 4-stroke engine), live math-driven procedural vectors (`vector2d` / Clipen), bundled Allo fonts, and stereo audio — reproducible via [examples/showreel/scripts/build_showreel.py](examples/showreel/scripts/build_showreel.py) and `.sculta` sources.

## Documentation & Testing
- Full schema reference: [SCHEMA.md](SCHEMA.md) & [schema.json](schema.json)
- AI agent quickstart: [AGENT-QUICKSTART.md](AGENT-QUICKSTART.md) & [REFERENCE.md](REFERENCE.md)
- Run unit & conformance tests:
```bash
cargo test --release
```

## License
`rustren` is **dual-licensed**:

- **Open Source — [GNU Affero General Public License v3.0 (`AGPL-3.0-only`)](LICENSE)**: Free to use, modify, and self-host for personal projects, research, and AGPL-compatible open-source software. If you run a modified or integrated version of `rustren` as a network service / SaaS, you must make the corresponding source code available under AGPL-3.0.
- **Commercial License (Whitelist)**: For companies, agencies, or SaaS products that want to embed or operate `rustren` in proprietary / closed-source commercial workflows without AGPL-3.0 obligations, see [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md).

*(Note: Previous releases `v0.1.0`–`v0.3.1` remain under their original Apache-2.0 license.)*

## Changelog
See [CHANGELOG.md](CHANGELOG.md) for the full release history.
