# Changelog

All notable changes to `rustren` are documented in this file.
This project adheres to [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.8.5-rc.3] - 2026-12-26

### Added
- **Content-Addressed `web` Clip Cache (`cef-rs render --transparent`)**: `AssetStore::prepare_web_clips` pre-renders static-viewport `web` layers once via `cef-rs-renderer render --transparent --alpha-codec ffv1 --alpha-mode straight` into `<cache_dir>/web/<sha256>.mkv` (hashing render params + HTML + companion web assets while ignoring `scene.json`/`preview/`), cutting `--draft` render time from `5.89s` to `2.57s` cold / `0.84s` warm (`7.0x`) and `720p24` to `2.14s` cold / `1.15s` warm with `cef-rs v0.3.1`.
- **Optional `ENABLE_CEFRS` Setup in Colab Worker Notebook**: added `ENABLE_CEFRS` / `CEFRS_VERSION` parameters to `colab/rustren_gpu_worker.ipynb` to install CEF Linux libs, SHA-256 verified `cef-rs-linux-x86_64.tar.gz`, and CEF runtime, forwarding `RUSTREN_CEF_BIN` and `RUSTREN_CEF_DIR` to `rustren serve`.

### Fixed
- **`web` Layer Viewport Cropping in `--draft`**: preserved the authored CSS viewport via `#[serde(skip)] draft_viewport` during `apply_draft_preview` so fixed-pixel HTML/CSS pages render uncropped and downscale bilinearly at composite time.
- **Studio, SDK & Starter Parity**: fixed `Shift+drag` rotation always sending `drot: 0` (and updated drag-drop overlay text) in `src/studio.html`; updated `scripts/gen_sdk.py` and regenerated `sdk/typescript/rustren.d.ts` & `sdk/python/rustren_types.py` with `Node*Spec`/`Node*Keyframe` 3D types and numeric `Vector2dLayer.vars`; changed `templates/agent-starter/generate_scene.py` `"font_weight": "regular"` to `"normal"`; updated `schema.json` `schema_version` description to `1.0 - 1.2`.

## [0.8.5-rc.2] - 2026-12-25

### Added
- **Unknown-Field `did you mean` Hints (`src/lint/unknown_fields.rs`)**: strict JSON validation now suggests common aliases (`align` → `text_align`, `width` on `text` → `max_width`, `id` → `name`, `text` → `content`, `duration` → `duration_secs`, `border_radius` → `radius`) and close typos (edit distance ≤ 2) so AI agents fix schema mistakes instead of deleting fields.
- **Hardened Parallel CI (`.github/workflows/ci.yml`)**: split Linux CI into parallel jobs (`scripts-and-sdk`, `linux-clippy-and-tests`, `linux-slim`, `linux-release-fast`, `windows-check`), enforced `cargo clippy --all-targets -- -D warnings` (default & `gpu`), added vendored Jolteon/Clipen crate tests (incl. `jolteon-gpu`), JS/Python/SDK parity checks, and `showreel.json` validation.

### Fixed
- **`gate --draft` False-Positive `font_size` Warnings**: `rustren gate --draft` now runs `lint::collect_scene_warnings` on the authored full-resolution scene before `apply_draft_preview(480, 12)` downscales font sizes.
- **Showreel Gyro Strict Oracle & Dead Leftovers**: tuned `examples/showreel/scripts/build_showreel.py` (`showreel_gyro.glb` framing & exposure -> `strict=PASS`, `0` warnings), removed stale `three-kit` `package.json`/`package-lock.json` and `HTML.md` copy entry in `src/update.rs`, fixed `clipen-dsl` clippy lint, and fixed `jolteon-gpu` unit tests (`sw_bvh.slang` hash & optional `veined_ceramic.surface` fixture).

## [0.8.5-rc.1] - 2026-12-24

### Added
- **`--draft` for `rustren snapshot` & `rustren gate`**: reuses `Scene::apply_draft_preview(480, 12)` (`spp=1, taa_frames=1, csm=1, rt_render_scale=0.5`) locally and forwards `draft` on `--remote` snapshot bundles for fast CPU/remote visual iteration.
- **`scene3d_subject_overlap` Diagnostic**: `layout --diagnose` and `gate` now detect when a `scene3d` layer's `subject_screen_bbox` overlaps foreground `text` or non-backdrop `container` cards before taking snapshots.
- **Optional Kaggle Keep-Alive Cell**: added an optional Cell 2 keep-alive monitor in `colab/rustren_gpu_worker.ipynb` for long Kaggle GPU sessions.

### Changed
- **Compact CLI JSON & Trimmed AI Docs**: compacted `validate --strict --error-format json` (-58%), `gate --error-format json` (-53%), and `inspect-glb --json` (-45%) output, raised `MAX_ANIMATIONS_PER_LAYER` from 64 to 256 (plus merged `examples/showreel.json` HUD keyframes), and deduplicated `AGENT-QUICKSTART.md`, `SKILL.md`, `AGENTS.md`, `SCHEMA.md`, and `REFERENCE.md` (-35% to -50% tokens).

## [0.8.4] - 2026-12-23

### Added
- **Remote GPU Offload & Colab/Kaggle Worker (`--remote`, `/jobs/bundle`, `/snapshot/bundle`)**: added zero-dependency scene+asset ZIP bundling (`src/remote.rs`, compiles cleanly on `--no-default-features` slim/Android builds) with automatic transient transport/502-504 retries, sandboxed server bundle endpoints (strict `RUSTREN_API_KEY` enforcement, traversal/symlink/zip-bomb guards, 100 MiB bundle cap), `--remote` / `--remote-key` flags on `render`, `snapshot`, and `gate`, `GET /health` GPU/encoder/limits reporting, `rustren doctor --json` remote worker probe, `--max-duration-secs 0` unlimited duration mode for private API-keyed workers, 1-click [`colab/rustren_gpu_worker.ipynb`](colab/rustren_gpu_worker.ipynb) (dynamic free port, 4K default, auto-fallback HTTPS tunnels with Pinggy 60m PTY drainer; verified live on Google Colab Tesla T4 & Kaggle GPU T4 x2), and an agent-first offload playbook in `SKILL.md` / `AGENT-QUICKSTART.md`.
- **Universal Spatial BBox Telemetry (`subject_screen_bbox` & `ink_bbox`)**: `layout`, `gate`, and `validate --strict` now report exact projected 2D canvas pixel bounds for `scene3d` subjects (`subject_screen_bbox`) and rendered non-transparent ink bounds for `vector2d` Clipen layers (`ink_bbox`) so agents verify framing and clearances mathematically on pass 1.
- **Zero-Config Headless Linux NVIDIA Vulkan ICD Auto-Discovery (`jolteon-gpu`)**: automatically discovers `libEGL_nvidia.so.0` and synthesizes an ephemeral ICD manifest with RAII cleanup when `/etc/vulkan/icd.d` is empty, enabling instant Tier 1 RT + `h264_nvenc` on stock Google Colab & Kaggle GPU containers with zero manual setup.
- **`rustren inspect-glb <glb> [--json]`**: fast GLB/glTF node, material, triangle-count, and bounding-box inspector so agents author `scene3d` animations without guessing node names.
- **Typed `DynamicTextSpec` in `schema.json` & SDKs**: formalized `counter` / `timecode` / `frame` / `date` schemas across `schema.json`, `sdk/python/rustren_sdk.py`, and `sdk/typescript/rustren_sdk.ts`.

### Fixed
- **9:16 Portrait `studio_cyclorama` Black Void**: raised cyclorama cove wall height, scaled area light geometry to match scene extent, and added overhead cyclorama fill so tall vertical/portrait cameras render smooth studio gradients with 0% black-void occlusion.
- **Cut-Dip QA & 9:16 Safe-Zone Lint**: tightened `rustren qa` single-frame `blackdetect`, added `BEAT_CUT_BLACK_DIP` and 9:16 hero-graphic HUD safe-zone lint rules, surfaced issue codes in `qa` output, and upgraded `templates/agent-starter/generate_scene.py` to clean stale snapshots.
- **Release CI Reliability**: decoupled `aarch64-apple-darwin` into an async `.github/workflows/release-macos.yml` workflow so macOS runner queue delays never block Linux/Windows/Android release publication.

## [0.8.3] - 2026-12-23

### Added
- **Tier 2 Vulkan 1.1+ Compute Software-BVH (`jolteon-gpu`)**: added a 2-level SAH software-BVH with in-place TLAS refit and zero-extension `SPIR-V 1.3` (`OpCapability Shader`-only) compute kernels (`kernel_realtime_swbvh.spv`, `kernel_pathtrace_swbvh.spv`). Desktop GPU builds now auto-probe **Tier 1 HW Ray Tracing → Tier 2 Vulkan Compute SW-BVH → Tier 3 Pure CPU**, unlocking GPU 3D acceleration on integrated and pre-RTX GPUs (Intel UHD/Iris, AMD Vega, NVIDIA GTX 10xx/16xx, Kaggle P100) without sacrificing CPU-only portability. Set `JOLTEON_VULKAN_FORCE_TIER2=1` to force Tier 2 diagnostics.
- **GPU & HW Encoder Diagnostics in `rustren doctor`**: `rustren doctor --json` now reports structured `gpu_3d` (detected tier, adapter name, Vulkan/Metal availability) and `video_encoder` (active hardware encoder vs `libx264` fallback) checks.

### Performance
- **Persistent Resident GPU 3D Scene & Scratch Cache**: `jolteon-gpu` and `Scene3dBridge` now keep uploaded meshes, materials, IBL environment maps, BLAS/TLAS buffers, and `GpuFastScratch` resident across animated video frames (`gpu_sync=hit` on camera-only moves, `gpu_sync=tlas` fast refit on node animation), eliminating per-frame CPU→GPU re-upload overhead.
- **Native `tiny-skia` SIMD `vector2d` Rasterizer**: replaced the `clipen-render` scanline loop with a `tiny-skia` SIMD rasterizer and zero-copy `Pixmap` cache, keeping full parity across blend modes, clip masks, freeform gradients, and strokes.
- **2.5D FX CPU Hot-Loop Optimizations**: optimized `fx/warp` (row-hoisted affine + SWAR bilinear), `fx/surface` (hoisted vignette/grain inner loop), and `living_raster` relighting/sampling while preserving >52–119 dB PSNR parity.
- **Smaller Binary & Leaner Dependency Graph**: trimmed unused `image` codecs (`rav1e`/`exr`/`tiff`/`qoi`) and `tokio` features, deduplicated `resvg` font/shaping stack (`default-features = false, features = ["raster-images"]`), and gated standalone `clipen-export` exporters behind an optional feature—cutting the default CPU release ELF by **-21.5%** (`27.93 MB → 21.92 MB`, `-73` crates in the dependency tree).

### Fixed
- **Hardware Video Encoder Reliability (`src/encoder.rs`)**: active `h264_nvenc`/`h264_amf`/`h264_qsv`/`h264_vaapi` probes now validate the exact production codec flags; `resolve_video_encoder_for_stream` safely falls back to `libx264` on odd or `<64px` dimensions; `h264_vaapi` folds `format=nv12,hwupload` cleanly into `-filter_complex` when audio filters are active.
- **CI Host-Font Safety**: stacked `outlined_text_respects_layer_opacity` test rows vertically so wide host fallback fonts on CI runners cannot overlap horizontally.

## [0.8.2] - 2026-12-21

### Added
- **Native GPU 3D backend (`--features gpu`)**: the optional `jolteon-gpu` backend (Vulkan ray queries on Linux/Windows, Metal on macOS) is enabled in desktop release builds for Linux x86_64, Linux ARM64, Windows x86_64, and macOS ARM64; `--3d-backend auto` auto-detects a compatible GPU and falls back seamlessly to pure-CPU, while explicit `gpu` returns an actionable error when unavailable. Android ARM64 release builds remain slim CPU-only (`--no-default-features`, GPU feature off). Desktop release workflows now build/test with `--features gpu`; runtime libraries are loaded dynamically (no static Vulkan linkage on Linux/Windows).
- **Fast GPU video frame path**: scene3d rendering uses a lightweight GPU RGBA8 path (hardware ray tracing + shadow denoise + GPU AgX tonemap + 8-bit readback), avoiding full 64 B/pixel AOV readback, CPU unpack/audit, and CPU post-processing on the per-frame render hot path.

### Verified
- **Hardware verification**: NVIDIA Tesla T4 (Colab) rendered the 1080p 60-frame benchmark in ~6.8–8.2 s with GPU vs ~139 s on CPU; Windows 11 AMD Radeon(TM) Graphics 610M warm runs completed in 0.39–0.65 s with GPU vs 0.79–1.10 s on CPU at 720p, with cleaner visual output on GPU and clean `exit 0` CPU fallback when the Vulkan ICD is removed.

### Notes
- **First-run shader cache**: on a new GPU/driver installation, the first GPU render may spend ~10–20 s compiling the driver shader cache on some Vulkan drivers; subsequent runs start immediately and stay fast. This warm-up cost is expected and does not affect the timed steady-state numbers above.

### Fixed
- **CPU/GPU shading parity**: rebuilt the embedded Vulkan SPIR-V kernels from the current shared shader source (fingerprint synchronized), fixed fast-mode CPU tangent basis and winding-independent shading-normal orientation, aligned GPU normal-view clamping with the CPU path, and honored `taa_frames` instead of forcing four TAA subframes in GPU Fast mode. Colab Tesla T4 benchmark parity improved from 20.1 dB / 0.968 SSIM (frame 30) to 40.6 dB / 0.992 SSIM, with green tint eliminated and GPU max channel matching CPU.
- **GPU frame-time bottleneck**: removed the dominant CPU optical glare/resolve/AOV-readback overhead from the GPU video hot path and parallelized CPU optical glare passes; Colab Tesla T4 1080p 60-frame benchmark wall time dropped from 90.5 s to 8.2 s (auto 6.8 s) with peak RSS reduced from 561 MiB to 421 MiB.

## [0.8.1] - 2026-12-20

### Fixed
- **Android/Termux self-update path resolution**: `rustren update` now detects `/apex/.../linker64` or `/system/bin/linker*` returned by `current_exe()` and falls back to resolving `argv[0]` (PATH lookup/canonicalization); a target install-path writability pre-check runs before downloading and returns an actionable error including the resolved target path.
- **`scene3d` `studio_cyclorama: true` black frame**: the cyclorama is now scaled to enclose the computed camera distance and height for portrait aspects and narrow FOVs (e.g. `camera_fov: 42`) with `rotate_y` orbits, preventing the inward-facing wall from occluding the subject.
- **Cyclorama/transparent lint**: added `CYCLORAMA_TRANSPARENT_CONFLICT` warning when `studio_cyclorama: true` is combined with `transparent: true`.

## [0.8.0] - 2026-12-19

### Added
- **AMD AMF hardware encoding + 256x256 HW probes**: added `h264_amf` detection/override (`RUSTREN_HW_ENCODER=h264_amf`), Windows priority `h264_nvenc -> h264_amf -> h264_qsv -> libx264`, AMF CQP/quality arguments, and 256x256 active probe frames so NVENC minimum-dimension limits no longer cause false fallback to `libx264`.
- **3D backend abstraction**: added `--3d-backend auto|cpu|gpu` global CLI selection, clean `Scene3dBackend` abstraction with default `auto -> pure-CPU jolteon-cpu`, and optional default-OFF Cargo feature `gpu` stub; default release binary remains pure-CPU with no Vulkan/Metal/wgpu driver requirement.
- **Optional `cef-rs-renderer` web sidecar layer**: added `web` (alias `cef`) layers that invoke an external `cef-rs-renderer render-frame` subprocess via `RUSTREN_CEF_BIN`/`PATH` (optional `RUSTREN_CEF_DIR`/`CEF_PATH` -> `--cef-dir`), with zero `libcef` linkage and zero overhead for scenes without web layers. Odd web dimensions emit a `WEB_ODD_DIMENSIONS` validation warning; rendering safely rounds up to even dimensions for yuv420p and crops back to the logical layer size during compositing.
- **Android/Termux font fallback**: `/system/fonts` scanning fallback for Android/Termux plus documented native `aarch64-linux-android` build steps in `README.md`.

### Removed
- **Headless Chromium / Three.js integration**: removed the `<three>` layer kind, MCP `snapshot_three` tool, `scripts/render_three.mjs` / `preview_three.mjs` runtime, `three-kit/`, `starter-mocap` assets, `three-3d` skill, `init --template three`, and Node/Chromium doctor checks. `scene3d` (Jolteon CPU) is now the sole 3D path.
- **HTML scene format / dual DSL**: removed the HTML compiler, `HTML.md`, HTML source linter/fixer paths, `init --template html` and HTML examples; `.json` is now the single strict declarative scene format.
- **Legacy 2D primitives**: removed `circle`, `waveform`, `particles`, and `path` layers (and their `circle`/`path` schema/SDK/capability entries, waveform audio-envelope loader, and particle security limit). Core 2D layers are now `rect`, `text`, `image`, `video`, `svg`, `lottie`, `caption`, `container`, plus `scene3d`.
- **Legacy `mesh3d` / `exp-3d` CPU rasterizer**: removed the duplicate `mesh3d` layer, the `exp-3d` feature, and `glam`/`gltf` dependencies; `.glb` rendering is handled by `scene3d` through Jolteon.

### Added (Jolteon 3D)
- **Per-node GLB animation (`scene3d`)**: `node_transforms` animates individual GLB nodes/components with translation/rotation/scale deltas and keyframes; `node_visible`/`visible` and `node_emissive`/`emissive` animate visibility and emission color/luminance per node. BVH topology is built once and refit for moving/visible toggles (`bvh_rebuilds` stays 1), so one Sculta `.glb` drives crankshaft, pistons, valves, gravity slams, and spark plugs with zero GLB re-export.
- **Dynamic animatable `scene3d` camera**: new static/animated `camera_dist`, `camera_target`, `camera_fov`, plus `camera_az`/`camera_el` animation properties (`camera_target_x/y/z`) for whip-orbit, push-in, target moves, and recoil shake without BVH/IBL rebuild.
- **Exposed studio & lighting JSON**: `studio_preset` (`dark_studio`, `clean_white`), `cyclorama_color`, `cyclorama_roughness`, `cyclorama_metallic`, `key_intensity`/`rim_intensity`, and `key_color`/`rim_color` overrides.
- **`scene3d` camera orbit & studio stage**: layer `rotate_x`/`rotate_y` animations now drive camera elevation/azimuth orbit; optional `studio_cyclorama: true` adds a matte 360° seamless circular cove/bowl that fills the background from any orbit angle; `camera_fov` controls lens framing; default studio lights are a warm 5200K key from above-front and a soft cool 8200K rim.
- **`scene3d` profiling**: `RUSTREN_SCENE3D_PROFILE=1` prints per-frame `bvh_or_load`, `ibl_setup`, `render_pixels` timings plus snapshot `alpha_composite`/`encode`, available parallelism, and whether the binary is a release build.
- **Native Jolteon CPU 3D (`scene3d` layer)**: vendored zero-dependency `jolteon-ir`, `jolteon-bvh`, and `jolteon-cpu` crates (MIT, see `THIRD_PARTY_LICENSES.md`) as core rustren dependencies; new `scene3d` layer renders `.glb` with OpenPBR, CSM shadows, TAA/FXAA, AgX tonemapping, transparent RGBA compositing, per-timestamp glTF TRS animation (STEP/LINEAR/CUBICSPLINE + node hierarchy), and smart BVH/IBL reuse when only the camera moves.
- **Strict 3D oracle telemetry in validation**: `rustren validate --strict` (alias for `--strict-determinism`) runs Jolteon's `--strict` oracle over every `scene3d` layer and reports clip/visibility/exposure/NaN telemetry in text and JSON output (`scene3d` field).
- **Scene3d schema & SDK**: added `Scene3dLayer` to `schema.json`, TypeScript/Python SDK types, `rustren capabilities` (`"scene3d": true`), HTML `<scene3d>` parsing, asset resolution, and lint/determinism checks.


## [0.7.2] - 2026-12-16

### Added
- **DNS-Rebinding SSRF Defense**: connect-time DNS resolution filtering in the HTTP client validates every resolved IP against private/loopback/reserved ranges, closing rebinding TOCTOU and redirect gaps.
- **Concurrent Render Cache Sessions & `h264_vaapi`**: `RenderCacheGuard` supports concurrent sessions safely, and `h264_vaapi` hardware encoding is detected and wired through the FFmpeg pipeline.

### Changed
- **FX/Renderer Hot-Loop Performance**: optimized blur/shadow, surface, warp, living-raster, temporal, text raster, and encoder hot loops.
- **Hardened Three-Kit & Python Skills**: tightened three-kit blocks, preview/render scripts, composition/cook/mocap tools, and caption-clips, lyric-video, and reanimate Python utilities.

### Fixed
- **3D/MCP/Inspect Blindspots**: resolved ancestor scripts, added symlink guards, fixed single-mesh humanoid rendering, and removed overlay layout noise.
- **QA Loudness & Freeze Parsing**: fixed `ebur128` summary parsing with FFmpeg log prefixes and closed EOF freeze segments using video duration.

## [0.7.1] - 2026-12-14

### Added
- **Zero-Clone Prebuilt Install & SHA-256 Self-Updater (`rustren update`, `doctor`, `init`)**:
  - `rustren update` downloads prebuilt platform binaries (`linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `windows-x86_64`, `android-aarch64`) + companion `rustren-runtime.tar.gz`, verifies `SHA256SUMS.txt` strictly before touching disk, atomically swaps the running binary, and refreshes companion runtime + installed agent skills.
  - `rustren doctor [--json]` diagnoses binary, `ffmpeg`/`ffprobe`, companion 3D runtime, Node.js, Chromium, installed skills, and update status in one shot.
  - `rustren init [dir] --template 2d|html|three` scaffolds ready-to-render projects without cloning the repository.
  - AI-aware non-blocking update detection across MCP (`initialize.instructions`, `serverInfo.update_available`, `get_scene_summary`, `validate_scene`, `check_update` tool), `rustren capabilities`, and interactive CLI.
- **Rustren AI Interface v1 (20 MCP Tools)**:
  - Inline base64 PNG image responses on `snapshot_scene` and fast-path 3D `snapshot_three` (backed by warm persistent daemon `scripts/preview_three.mjs`, `9.3×` faster WebGL previews).
  - Draft `render_preview` tool and 6 structured transactional editing tools (`get_layer_details`, `update_layer`, `update_animation`, `reorder_layers`, `update_canvas`, RFC 6902 `patch_scene`) with pre-commit full validation and atomic rollback guarantee.
  - Unified `validate` / `gate` / MCP / HTTP `/validate` validation pipeline and single-source `skills/manifest.json` synced across installers and docs.
- **Three-Kit 3D Character, Face & NPR Toolkit**:
  - Backbuffer-copy sRGB FXAA renderer (`2.2×` CPU speedup), `canvas.toBlob` capture fast-path (`2.31×` faster WebGL frame capture), `--capture-fps` for stepped 12fps NPR scenes, CC0 starter characters + 12-clip starter mocap pack, procedural 2D facial expression + WAV lip-sync (`8/16/24/32-bit`), and NPR anime/manga/storybook shaders.

### Fixed
- Eliminated Rayon work-stealing `RefCell already borrowed` panic in `with_thread_font_system` (`src/renderer/cache.rs`).
- Added `--enable-unsafe-swiftshader` for Chromium 137+ CPU fallback, 24/32-bit WAV parsing in `face_2d.mjs`, `TEXT_ALIGN_NEEDS_MAX_WIDTH` lint rule, visor canvas caching in `mascot_agy.mjs`, and `dispose()` cleanup across Three-kit blocks.

## [0.7.0] - 2026-12-12

### Added
- **FFmpeg Direct-Overlay Fast-Path & SIMD 2D Pipeline**: untransformed opaque full-screen base `<video>` scenes bypass full-frame video decoding/piping in Rust by decomposing active 2D overlays into disjoint packed strips (`overlay=eval=init:format=yuv420`) with temporal signature caching (`67s` 1080×1920 @ 30fps hybrid render dropped from `320s` / `153s` to **`60.5s`** wall with `<1s` total Rust overlay overhead and `5.5×` lower peak RAM, while preserving external CLI `ffmpeg` with zero libav C linkage). Added AVX2 `rgba_to_yuv420p`, global trimmed SVG raster caching, and cross-batch frame dedup (`2.1×` faster 2D SVG scenes).
- **Hybrid 2.5D/3D Three.js Workflow**: added reusable deterministic renderer `scripts/render_three.mjs` (`--workers N` parallel headless Chromium, JPEG/MJPEG piping, automatic `/dev/dri` hardware GPU EGL detection with SwiftShader fallback), `skills/three-3d/SKILL.md` Style Bible, and `docs/HYBRID_3D_ARCHITECTURE.md`.
- **HTML Authoring & Gate Diagnostics**: added inline CSS `style="..."` fallback parser with automatic `px` unit stripping, integrated automated `diagnose_layout_at_time` overlap/clipping checks directly into `rustren gate`, and added `examples/spring_bar_chart.html`.
- **Deterministic Property-Based Test Suite**: added `src/property_tests.rs` (29 seeded `SplitMix64` property tests covering 100+ historical bug fixes and security invariants).

### Changed
- **Codebase Simplification (-3,646 LOC, 0 Warnings)**: pruned dead code, duplicate helpers, and boilerplate across 26 non-render modules (`compilers/html`, `lint`, `fix`, `source_map`, `server`, `studio`, `schema`, `mcp`, `cli`) with 100% byte-identical output parity across 58 test scenes and zero compiler warnings.
- **Tuned QA & Lint Thresholds**: tightened `rustren qa` `blackdetect` (`pix_th=0.03`), relaxed `static_monolithic_svg` (`> 8192` bytes or `>= 40` shapes), and standardized self-contained `out/<project>/` workflow in `SKILL.md`.

### Fixed
- **SSRF & Service-Mode Security Hardening**: fixed WHATWG authority parser differential (`\`, `?`, `#`) and IPv6 IPv4-embedded bypasses (`::127.0.0.1`, NAT64 `64:ff9b::/96`, 6to4 `2002::/16`, Teredo) in `validate_remote_url` and `POST /llm-proxy`; disabled arbitrary local filesystem `<image href>` reads in `usvg::Options`; enforced relative containment on HTML `<include>`; rejected non-finite `duration_secs` (`NaN`/`Inf`), unbounded `Text.outline.width` (`> 64px`), and excessive `Counter.decimals` (`> 12`) in `validate_scene_for_service`.
- **Lottie Stability & Cache Safety**: fixed UTF-8 char-boundary slicing panics on non-ASCII hex strings (`#€`, `#€€`) in `parse_override_hex`/`parse_hex_rgb`, and invalidated thread-local Lottie property caches on `AssetStore::drop` to eliminate raw-pointer ABA corruption across consecutive renders.
- **Text, Draft, Captions, Video & Animation Correctness**: fixed CSS multiplier vs absolute-pixel `line_height` resolution (`<= 5.0` multiplier, `> 5.0` px) and scaled pixel `line_height` in `apply_draft_preview`; prevented `fix_json_value` from converting `"infpx"`/`"NaN"` into JSON `null`; rejected negative/non-finite timestamps in `parse_srt`; eliminated `u32` cycle saturation in infinite repeat animations; fixed `VideoAsset` concurrent decode thundering-herd, LRU recency, VFR EOF clamping, and `avg_frame_rate` fallback.

## [0.6.1] - 2026-12-02

### Added
- **Multi-segment `rustren build` manifest compiler**: content-addressed SHA-256 segment caching (with streaming asset hashing), automatic stream-copy `concat` for uniform segments, allowlisted `xfade`/`acrossfade` transitions, and global audio mixing + `audio_mastering`.
- **Native audio mastering & real audio-reactive waveform**: `scene.audio_mastering` (`loudnorm_lufs`, `true_peak_db`, `lra`), `audio[].duck_by` sidechain ducking (`sidechaincompress` with `aformat` normalization), and `Waveform.audio_src` / `audio_offset_sec` / `sensitivity` reading bounded mono PCM envelopes via FFmpeg.
- **Native `Caption` & dynamic `Path` layers + cross-layer `parent`**: `.srt`/`.vtt`/word-JSON `Caption` layer (`pill`/`karaoke`/`clean` presets, `SAFE_ZONE_9_16` lint), `Path` layer with `morph_keyframes` + `smooth` quadratic curves, and `Layer.parent` transform inheritance.
- **Official Authoring SDKs**: zero-dependency `sdk/python/rustren_sdk.py` and `sdk/typescript/rustren_sdk.ts` (`SceneBuilder`, `ManifestBuilder`, `ResponsiveLayout`, `lower_third`, `RustrenCLI`).
- **Pit-of-success defaults & lint**: `grain_mode` now defaults to `"film"` (5–10× smaller MP4), `render`/`build` default to `CRF 22`, `preset=fast`, and `-movflags +faststart`, added `--final` (`--master`) for `CRF 18 / medium`, added `FINE_GRAIN_HIGH_BITRATE` lint, and added Mandatory Iteration Gate to `SKILL.md`.
- **`lyric-video` skill**: `lrc_import.py` (plain/enhanced LRC, multi-stamp, `[offset:]`, refuses to fake word timing without `--spread`), `envelope.py` (stdlib `wave` -> normalized RMS keyframes, replacing the procedural `waveform` illusion), `tap_lrc.py` (TTY tapping with undo/nudge/interpolation, `--manual` and `--times` modes), `tests/test_toolkit.py`, and a "one card per lyric line, 1-2 centred rows (3 only as fallback)" `--style lyric` preset in `caption-clips/build.py` plus `--bg-gradient`, `--pulse` and `--credit`.
- **`caption-clips` skill**: `ingest.py` (YouTube URL or local media -> `source.wav`, `source_720p.mp4`, per-word `words.json` from `json3`/VTT/SRT, rolling-caption dedupe, overlap clamping, QA flags) and `build.py` (measured-font 1-3 word word-pop cards, `pad`/`fill` layouts, `--loudnorm` −14 LUFS, snapshot QA) plus `tests/test_toolkit.py` and an Inter Black caption font.

### Fixed
- **`lyric-video` timing**: repeated `[stamp][stamp]` lines rebase their `<word>` tags; missing and partial tags interpolate strictly monotonically; a negative `[offset:]` no longer collapses every word to `0.0`; `tap_lrc` rejects non-increasing `--times`, never starts a line before the previous line's words, and stops the player on Ctrl+C. `envelope.py` accepts an empty WAV and rejects `--fps 0`.
- **`caption-clips` scene**: `--style lyric` no longer merges separate lyric lines, card durations stay positive, `--bg-gradient` requires exactly two stops, `--credit` sits below the caption band, `--pulse` rejects keyframe arrays/non-numeric frames instead of crashing, and the scene keeps a 1 s tail.

## [0.6.0] - 2026-11-27

### Added
- **Schema `1.2` — 2.5D Living Diorama Pipeline**: `scene.world` camera (`x`, `y`, `z`, `roll`, `focus_z`, `dof_strength`, `preset`, `animations`) with presets `push_in`, `pull_out`, `truck_left`, `truck_right`, `rack_focus`, `punch_cut`, `whip_left`, `whip_right`; per-layer `space` (`screen` / `world`), `depth_slot` and `depth_z`; O(1) dual-blur rack focus. Schema `1.0` and `1.1` scenes still load unchanged.
- **Velocity-Driven 1D `motion_blur`**: `motion_blur` on any layer (animated `x` / `y`) and on `scene.world` (camera pan) applies a directional box blur proportional to per-frame velocity and collapses to zero at rest. HTML: `motion-blur`.
- **Living raster (`uv_warp` + `relight`)**: rigidity-masked procedural UV warp and half-res 2D normal / emission relighting with flickering lights.
- **Chromatic `echo` tint (`tint_colors`) and `grain_mode`**: `echo.tint_colors` (HTML `echo-colors`) and `grain_mode: "fine" | "film"` (HTML `grain-mode`).
- **Lottie upgrades**: gradient fills / strokes (`gf` / `gs`), track mattes (`tt` 1..4), blend modes, Gaussian blur, image and precomp layers with parent chains, bezier path morphing, typed keyframe cache with O(log N) lookup.
- **Pre-flight lints**: `EDGE_REVEAL`, `PACING_STAGNATION` and `SAFE_ZONE_9_16`.
- **Examples and skills**: `examples/kinetic_flat_promo_9x16.json`, self-contained `examples/simple_motion_promo_27s/`, and the standalone `skills/simple-motion/SKILL.md` quality floor (routed from the root `SKILL.md`).
- **Typed SDKs regenerated** from `schema.json` (TypeScript and Python) with the new fields.

### Changed
- **Performance**: vCPU partitioning between `rayon` and `ffmpeg`, shot-windowed image eviction, integer fast-path for `vignette` + `grain`, scratch pool and dirty-rect optimisations for Lottie and world layers.
- **Build profile**: added `[profile.release-fast]` (no LTO, 16 codegen units, incremental) for quick deploy builds. Official release artifacts still use `--release`.
- **Code health**: `cargo fmt` applied repo-wide and clippy cleaned for the supported toolchain.

### Fixed
- **`SAFE_ZONE_9_16` hint and docs**: the lint hint and `SKILL.md` now state the band the lint actually enforces (15%\u201378% vertical, avoiding the top 15% and bottom 22% HUD zones) instead of 25%\u201370%.

### Migration
- Scenes using any 0.6.0 feature must declare `"schema_version": "1.2"`. 0.5.x binaries reject the new fields as unknown.
- Vignette and grain now use an integer fast-path, so pixel output can differ by at most a few levels from 0.5.1 on scenes that use them.

## [0.5.1] - 2026-11-25

### Added
- **Longitudinal `wave_warp` Axes (`stretch_x` / `stretch_y`)**: Rubber-band stretched typography where vertical/horizontal strokes remain sharp without sinusoidal bending.
- **Full `font_weight` Range (`100`..`900` & `thin`..`black`)**: Supports numeric weights (`100`–`900`) and named weights (`thin`, `extralight`, `light`, `normal`, `medium`, `semibold`, `bold`, `extrabold`, `black`) in JSON and HTML scenes.

## [0.5.0] - 2026-11-24

### Added
- **Non-Uniform Scaling & Custom Pivot**: Independent `scale_x` / `scale_y` (plus `AnimProperty::ScaleX` / `ScaleY`) and `pivot_x` / `pivot_y` (`transform_origin`) on layers.
- **Built-in `text_animator`**: Per-character (`char`) and per-word (`word`) staggered text animations (`start_sec`, `stagger_secs`, `duration_secs`, `x_offset`, `y_offset`, `opacity_from`, `scale_from`, `easing`).
- **Feathered Container Clip (`clip_feather`)**: Soft alpha-feathered container clipping for rack-focus, soft vignettes, and half-screen scrims in pure JSON/HTML.
- **Built-in `wave_warp` Effect**: Deterministic pixel displacement (`amplitude`, `wavelength`, `speed`, `phase`, `axis`) for elastic / stretched-type / liquid motion.
- **Advanced `video` Layer Controls & Anti-OOM Windowed Decoder**: Bounded LRU windowed video decoding for long clips (1–3+ min) without OOM, plus `playback_rate` (negative for reverse), `loop`, animatable `focal_x` / `focal_y` (dynamic 9:16 reframing), and `luma_key` (black-background transparency).
- **Zero-Encode HTTP API Preview & AI Discovery**: Added `GET /` and `GET /llms.txt` (with `RUSTREN_PUBLIC_BASE_URL` and `RUSTREN_API_NOTICE`), `POST /snapshot` (single PNG or contact sheet), `POST /layout` (bounding boxes + diagnostics), and `http_api` contracts in `GET /capabilities`.
- **Installer Agent Skill Auto-Install**: `scripts/install.sh` and `scripts/install.ps1` automatically install `SKILL.md` into `~/.claude/skills/rustren/SKILL.md`.

### Fixed
- **Transparent PNG Premultiply Alpha**: `premultiply_rgba` on image load eliminates white halo bleed from `(255, 255, 255, 0)` pixels during resize/compositing.
- **Multiline Text `line_height` & `anchor: "center"`**: Consistent `line_height` on `\n` multiline text and accurate `anchor: "center"` / `text_align: "center"` without requiring `max_width`.
- **`track_matte` inside 2.5D Containers & `waveform` Color Animation**: `matte_layer` now inherits container `layout_override`; `LayerKind::Waveform` now evaluates `AnimProperty::Color`.
- **Linter & Layout Diagnostics**: Parent container `background` is now used for text contrast checks (eliminating false positives on dark pills over light canvases), and stacked text layers have a small vertical line-height overlap tolerance.

## [0.4.1] - 2026-11-22

### Added
- **MCP Actuation & Sensors**: `rustren mcp <scene>` scene actions (`add_layer`, `remove_layer`, `add_animation`) now persist atomically to disk, and new tools `validate_scene`, `snapshot_scene`, `inspect_layout`, `diff_scenes` and `render_video` let an agent author, measure, diff and render without leaving the protocol. MCP is available in every build (no `pro` feature gate).
- **Composition Variables in the Compiler**: `data-composition-variables` defaults are applied when compiling HTML, so CLI `validate`/`snapshot`/`render` match Studio behavior.

### Changed
- **Unified Asset Resolution**: `validate --check-assets`, `snapshot`, `layout`, `diff` and `render` now resolve relative asset paths identically (scene file directory first, then the working directory).

### Fixed
- Silently-dropped HTML `snake_case` attributes (e.g. `font_size=`) now raise a `snake_case_attribute` warning with line/column, and `rustren validate --fix` renames them to kebab-case.
- `validate --fix` no longer skips attributes after a closing `</svg>` tag.

## [0.4.0] - 2026-11-22

### Added
- **Auto-Repair Scenes (`rustren validate --fix` / `--in-place`)**: Automatically fixes common AI-generated mistakes in both JSON and HTML scenes (stripping numeric units like `px`, expanding shorthand hex `#RGB` colors, normalizing named colors, moving invalid `position` values into `anchor`).
- **Structured Agent Diagnostics (`--error-format json`)**: Machine-readable JSON diagnostics with exact source line, column, and field paths across `validate`, `render`, `snapshot`, `layout`, and `diff`.
- **Built-in Examples Explorer (`rustren examples`)**: List and inspect bundled showcase scenes directly from the CLI.
- **SDK Parity Generator**: `scripts/gen_sdk.py` and `tests/sdk_parity.rs` keep `schema.json`, `sdk/python/rustren_types.py`, and `sdk/typescript/rustren.d.ts` synchronized.
- **1-Liner Installers**: `scripts/install.sh` (Linux/macOS) and `scripts/install.ps1` (Windows) for zero-Rust prebuilt binary installation.
- **Experimental CPU 3D (`--features exp-3d`)**: Opt-in software 3D rasterizer (`<mesh3d>`) with procedural primitives (`cube`, `sphere`, `pyramid`, `torus`), `.glb`/`.gltf` model loading, UV texture mapping, anti-aliasing, and Blinn-Phong specular/rim lighting.
- **Commercial License Guide**: Added [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md).

### Changed
- **Dual License**: Switched from `Apache-2.0` to dual `AGPL-3.0-only` / Commercial License (`v0.1.0`–`v0.3.1` remain `Apache-2.0`).
- **Full Engine Enabled by Default**: `default = ["pro"]` in `Cargo.toml` — `cargo install rustren` now includes Planar YUV420p, temporal frame dedup, buffer pooling, `serve`, `mcp`, and `studio` out of the box.
- **Linux Release Compatibility**: Release binaries are built on `ubuntu-22.04` (glibc 2.35) for broad Linux compatibility.

## [0.3.1] - 2026-11-19

### Added
- **SIMD Image Scaling (`fast_image_resize`)**: AVX2/SSE4.1/NEON fast-path for axis-aligned `Fill`, `Contain`, and `Cover` image/video layers.
- **Automatic GPU Hardware Encoder Probe**: Safe 1-frame dry-run probe (`h264_nvenc`, `h264_videotoolbox`, `h264_qsv`) with automatic fallback to `libx264` (`RUSTREN_HW_ENCODER=off` forces CPU).
- **Bundled Allo Font Family**: 18 static weights/obliques (SIL OFL 1.1) embedded in `FontSystem`.
- **AI Agent Skill (`SKILL.md`)**: Versioned agent workflow guide with CI drift guard (`test_skill_md_versions_match_code`).

### Fixed
- Constant-time API key comparison (`subtle::ConstantTimeEq`) and bounded `rate_limits` sweeper in `rustren serve`.
- Poison-safe mutex/rwlock recovery across renderer caches and tightened shadow/warp cache keys.
- Release profile switched to `lto = "thin"`, `codegen-units = 1`, `strip = true`.

## [0.3.0] - 2026-11-18

### Added
- **Web Studio UI (`rustren studio [file]` / `rustren preview <file>`)**: Auto-opens browser, drag-and-drop `.json`/`.html`, direct canvas manipulation, clickable diamond keyframes, and background MP4 export.
- **Audio Beat Detection (`rustren beats <audio.mp3>`)**: Extracts beat timestamps as JSON for beat-sync automation.
- **MCP Server (`rustren mcp <scene.json>`)**: Stdio JSON-RPC 2.0 server exposing `get_scene_summary`, `add_layer`, `remove_layer`, `add_animation`, and `detect_beats`.
- **2.5D & Surface Primitives**: `rotate_x`, `rotate_y`, `perspective`, `z_index`, backface culling, `echo`, `grain`, `vignette`, `halftone`, `particles`, and `track_matte`.
