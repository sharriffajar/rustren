---
description: Engineering verification, cross-platform CI safety, and release discipline for the rustren repository.
---

# Rustren Workspace Engineering Rules

> **Routing:** For video scene authoring/debugging (JSON / Clipen / Sculta), start with [AGENT-QUICKSTART.md](AGENT-QUICKSTART.md); for Rust/repo changes follow the rules below.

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

## 5. Integration Gotchas (scene3d / vector2d / strict JSON)
- **Fonts must be bundled + explicit**: never rely on the host/VPS default font for production scenes. Copy font files into the project's `assets/fonts/` (the rustren repo ships `assets/fonts/allo/Allo-Regular/Medium/SemiBold/Bold/Black.otf`), list them in root `"fonts": [...]`, and set `"font_family"` on every text layer. System fallback fonts are wider and cause wrapping/overlap. After changing fonts, snapshot densest text moments and widen `max_width` or reduce `font_size` until single-line with no collision.
- **Sculta Z-up -> GLB Y-up**: `scene3d.node_transforms` deltas are in glTF local axes. For a Sculta Z-up model, vertical up/down is `[0, dz, 0]` (Y), and rotation around the front/back axis is `[0, 0, -theta]` (Z). Convert a world delta `(dx, dy, dz)` to glTF as `(dx, dz, -dy)`.
- **vector2d animation sync**: `vars.<key>` keyframes interpolate linearly per segment; drawing graph curves with `curve_through` (spline) from sparse keyframes will drift off the animated points. Compute positions directly from `t` / `progress` inside the Clipen script, or use `polyline` whose segments match the keyframes 1:1.
- **Strict JSON schema**: layer objects reject an `id` property (use `name`); root audio uses `"audio": [...]` tracks (each with optional `"id"`, `"src"`, `"trim_start_sec"`, `"trim_end_sec"`); `rustren snapshot` timestamps use `-t` / `--t` (not `--time`). Run `rustren validate scene.json` early to fail fast before rendering.
- **`layout --diagnose` is bbox-based**: `vector2d`/`scene3d` art layers and full-card/container backdrops are excluded from sibling-overlap checks, but residual bbox advisories around decorative rect glows/overlays can still be false positives. Use `--samples N --diagnose --issues-only` for compact text-only audits; confirm genuine collisions with full-res snapshots.

## 6. Time-Saving Workflow Rules (Mandatory)
1. **Never rebuild rustren unless a `.rs` or `Cargo.toml` file changed.** If only JSON, Python generators, assets, fonts, or docs changed, reuse the existing compiled `rustren` binary.
2. **Keep `target/` bounded without killing rebuild speed:** dev profile uses `debug = 1`; incremental stays enabled. When `target/` exceeds ~16 GiB, run `./scripts/prune-target.sh` (or `MAX_TARGET_GB=<n> ./scripts/prune-target.sh`) to remove only `incremental` caches, preserving compiled dependencies. Avoid routine `cargo clean`.

## 7. Verified Practices & Evidence
- **Cache keys must include every input that changes output** (script, quantized vars, dimensions, flags, and only `t`/`progress` when the script reads them). Build expensive geometry/BVH topology once and refit per frame.
- **Delegation is an integration audit:** fresh-context agents expose missing DSL features, stale docs, and telemetry mismatches. Fix and add tests for every real gotcha they report before calling integration complete.
- **Verify real output, not exit codes:** inspect full-res rendered PNGs/frames and validate telemetry dimensions against the actual layer dimensions.
- **Keep source and generator in sync:** regenerate output from the generator script after source edits; never hand-edit generated JSON as a separate source of truth.

## 8. 3D Asset Creation Workflow
1. **Spec first:** define purpose/style, real dimensions, PBR materials, animated parts + pivots, triangle budget, and `.glb` output.
2. **Hard-surface/mechanical assets use Sculta:** write `.sculta` source under `out/<project>/`, named parts, `group(..., pivot=...)` for moving parts, `mat(...)` PBR materials, bevel/boolean only where needed.
3. **Organic/character/UV-heavy assets:** use Blender (or an appropriate sculpted/sourced asset) rather than forcing Sculta parametric modeling.
4. **Validate geometry:** `sculta lint --critique --json` (seat parts flush or with clearance to clear `PART_INTERSECTION`/`GRAZING_GAP`), then `sculta eval --scene --out model.glb --render preview.png --view iso`; inspect quad/front/side views for manifoldness, floating parts, scale, orientation, and contacts. `sculta spec` only documents `scene`, `deform`, `curves`, `remesh`, and `uv`; unknown topics print nothing.
5. **Integrate:** place GLB under `assets/`, register per strict schema, run `rustren validate`, set studio (`clean_white` or `dark_studio`) and front 3/4 camera. Remember Sculta Z-up -> glTF Y-up: world delta `(dx, dy, dz)` becomes `(dx, dz, -dy)`.
6. **Visual QA:** full-res `rustren snapshot` at representative angles/times; check silhouette, contact shadow, proportions, and moving parts; fix `.sculta` and regenerate GLB. Full video render only on explicit final request.
7. **Deliver:** `.sculta`/generator source, `.glb`, preview snapshots, and validated `scene.json`.
