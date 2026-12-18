---
description: Engineering verification, cross-platform CI safety, and release discipline for the rustren repository.
---

# Rustren Workspace Engineering Rules

## 1. Never Claim Verified Before Rebuild & Execution
- Never claim a code change, fix, or feature is verified until the affected target has actually been rebuilt and executed after the final edit.
- After Rust changes, run and pass:
  - `cargo clippy --all-targets -- -D warnings`
  - `cargo test --no-default-features` (verifies Android/Termux slim build)
  - `cargo test`
- After Three.js / JS toolkit edits (`scripts/*.mjs`, `three-kit/**`), also run `node --test tests/three_kit_property.test.mjs` and `sh -n scripts/install.sh` (if installer scripts changed).
- When verifying runtime behavior via an installed binary (e.g. `/usr/local/bin/rustren`), explicitly confirm its `--version` and whether it was rebuilt or intentionally held at an older version.

## 2. Cross-Platform & Headless CI Invariants
- Never gate shared types/methods behind `#[cfg(feature = "server")]` if non-server modules reference them.
- Always guard OS-specific code (`#[cfg(unix)]`, `#[cfg(windows)]`) and fall back from `HOME` to `USERPROFILE` on Windows when resolving user directories.
- Tests must pass in headless CI without optional dependencies (e.g., `node_modules/puppeteer-core` or GPU hardware); isolate shared global cache assertions against parallel test interference.

## 3. Disciplined Versioning & Public Releases
- Never bump crate/package versions or push `v*` git tags without explicit user approval.
- Pushing a `v*` tag triggers public GitHub Releases and AI update notices (`rustren update`); treat every tag as a strict stability gate, not a routine checkpoint.
- For any version release, follow the `rustren-release` skill (`.agents/skills/rustren-release/SKILL.md`) and wait for `main` CI to turn green before pushing a `v*` tag.

## 4. Draft-First Rendering & Visual Iteration Limits (Mandatory)
- Every test render, layout check, timing check, and visual draft MUST use draft settings:
  - `rustren render ... --draft` (automatically scales to 480p / 12fps and overrides every `scene3d` layer to `spp=1`, `taa_frames=1`, `csm_cascades=1`, `rt_render_scale=0.5`, `strict=false`), or
  - `rustren snapshot` on 3-5 representative frames, or a half-resolution / `spp=1` probe.
- NEVER run a full-resolution (`1080p`) or production-quality (`spp >= 2`, full TAA/CSM) `rustren render` during drafting or while checking layout/camera/piston positions. Only run full quality after the user explicitly says "render final" / "final render".
- Limit visual iteration to at most 3 loops per task. After that, inspect a representative still or ask before spending another full pass.

## 5. Integration Gotchas (scene3d / vector2d / strict JSON)
- **Sculta Z-up -> GLB Y-up**: `scene3d.node_transforms` deltas are in glTF local axes. For a Sculta Z-up model, vertical up/down is `[0, dz, 0]` (Y), and rotation around the front/back axis is `[0, 0, -theta]` (Z). Convert a world delta `(dx, dy, dz)` to glTF as `(dx, dz, -dy)`.
- **vector2d animation sync**: `vars.<key>` keyframes interpolate linearly per segment; drawing graph curves with `curve_through` (spline) from sparse keyframes will drift off the animated points. Compute positions directly from `t` / `progress` inside the Clipen script, or use `polyline` whose segments match the keyframes 1:1.
- **Strict JSON schema**: layer objects reject an `id` property (use `name`); root audio uses `"audio": [...]` tracks (each with optional `"id"`, `"src"`, `"trim_start_sec"`, `"trim_end_sec"`); `rustren snapshot` timestamps use `-t` / `--t` (not `--time`). Run `rustren validate scene.json` early to fail fast before rendering.

