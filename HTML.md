# rustren HTML DSL Reference

Declarative HTML authoring reference for `rustren` (compiled by `src/compilers/html.rs` into the exact same `Scene` IR as JSON).

> **JSON vs HTML:** Use **JSON** ([SCHEMA.md](SCHEMA.md) / [schema.json](schema.json)) as the primary format when you need 100% feature parity (2.5D world `camera`, `uv_warp`, `relight`, `depth_slot`, or typed Python/TS SDKs). Use **HTML** for concise, token-efficient authoring of UI cards, explainers, captions, modular rigs, and Lottie compositions.

## Root & Metadata Tags

| Tag | Attributes | Notes |
|---|---|---|
| `<scene>` | `width`, `height`, `fps`, `duration`, `background`, `schema-version` | Root tag (not `<html>`). |
| `<profiles>` / `<profile>` | `name`, `width`, `height`, `fps`, `duration`, `background` | Responsive compositions (`--composition <name>`). |
| `<fonts>` / `<font>` | `src` (or `path`) | Local `.ttf` / `.otf` font files. |
| `<audio-tracks>` / `<audio>` | `src`, `id`, `start`, `trim-start`, `trim-end`, `volume`, `playback-rate`, `fade-in`, `fade-out`, `duck-by`, `duck-db` | Always set `trim-end <= duration`. |
| `<include>` | `src` | Inline another `.html` component (max depth 8). |

## Common Layer Attributes (All Visual Layers)

Attributes accept `kebab-case` (preferred), `snake_case`, or inline CSS `style="..."` fallback (automatically strips `px` units and maps standard CSS aliases: `background-color` → `background`, `left`/`top` → `x`/`y`, `border-radius` → `radius`, `flex-direction` → `layout`):

- **Identity & Timing:** `id` (or `name`), `start`, `end`, `parent`
- **Layout:** `position` (`relative` \| `absolute`), `anchor` (`top_left` \| `center` \| `top_center` \| `bottom_center` \| ...), `margin`, `margin-top`/`right`/`bottom`/`left`
- **Transform:** `opacity`, `scale`, `scale-x`, `scale-y`, `rotation`, `rotate-x`, `rotate-y`, `pivot-x`, `pivot-y`
- **Compositing & FX:** `blend-mode`, `motion-blur`, `blur`, `grain`, `grain-mode` (`film` \| `fine`), `vignette`, `halftone`, `clip-feather`, `wave-warp-amplitude`, `wave-warp-wavelength`, `wave-warp-speed`, `wave-warp-phase`, `wave-warp-axis` (`x` \| `y` \| `stretch_x` \| `stretch_y`), `echo-count`, `echo-step`, `echo-decay`, `echo-colors`, `track-matte` (`alpha` \| `alpha-inverted` \| `luma` \| `luma-inverted`), `<matte>` child layer

## Visual Layer Tags

| Tag | Specific Attributes |
|---|---|
| `<container>` | `x`, `y`, `width`, `height`, `radius`, `background`, `border-color`, `border-width`, `layout` (`row` \| `column`), `justify-content`, `align-items`, `gap`, `padding`, `cascade-opacity`, `clip`, `timeline` (`global` \| `local` \| `series`), `transition` (`fade` \| `pan-up` \| `pan-left` \| `iris`), `transition-duration` |
| `<rect>` | `x`, `y`, `width`, `height`, `radius`, `color`, `border-color`, `border-width` |
| `<circle>` | `cx`, `cy`, `r`, `color`, `border-color`, `border-width` *(animate `cx`/`cy`, not `x`/`y`)* |
| `<text>` | `x`, `y`, `content` (or inner text), `font-size`, `line-height` (multiplier, e.g. `1.35`), `letter-spacing`, `font-family`, `font-weight`, `text-align`, `direction`, `max-width`, `color`, `outline-color`, `outline-width`, `dynamic` (`typewriter` \| `counter` \| `timecode`), `text-animator-mode` (`char` \| `word`), `text-animator-start`, `text-animator-stagger`, `text-animator-duration`, `text-animator-x-offset`, `text-animator-y-offset`, `text-animator-opacity-from`, `text-animator-scale-from`, `text-animator-easing` |
| `<image>` | `x`, `y`, `width`, `height`, `src`, `fit` (`cover` \| `contain` \| `fill`) |
| `<svg>` | `x`, `y`, `width`, `height`, `src` (file path or inline `<svg viewBox="0 0 W H">`), `scale`, `path-progress`, `stroke-dashoffset`, `stroke-dasharray` |
| `<video>` | `x`, `y`, `width`, `height`, `src`, `fit`, `trim-start`, `trim-end`, `playback-rate`, `loop`, `focal-x`, `focal-y`, `luma-key`, `volume`, `muted` *(supports VP9/VP8 alpha WebM)* |
| `<three>` | `x`, `y`, `width`, `height`, `src` (local Three.js HTML exposing `window.renderFrame(t)`), `alpha` (`true` for transparent VP9 WebM), `workers`, `fit`, `focal-x`, `focal-y` *(content-addressed `.rustren_cache/` + `--draft` aware)* |
| `<waveform>` | `x`, `y`, `width`, `height`, `bars`, `bar-gap`, `color`, `seed`, `speed`, `audio-src`, `audio-offset-sec`, `sensitivity` |
| `<lottie>` | `x`, `y`, `width`, `height`, `src`, `loop`, `speed`, `progress`, `color-overrides` (JSON map string) |
| `<particles>` | `x`, `y`, `width`, `height`, `shape` (`circle` \| `rect` \| `confetti`), `count`, `seed`, `speed`, `gravity`, `spread`, `angle`, `size`, `color`, `colors` |
| `<mesh3d>` | `x`, `y`, `width`, `height`, `primitive` (`cube` \| `sphere` \| `pyramid` \| `torus`), `src` (`.glb`/`.gltf`), `texture`, `rotate-x`, `rotate-y`, `rotate-z`, `fov`, `color`, `light-dir`, `wireframe` *(requires `--features exp-3d`)* |

## Animation Tag (`<animate>` / `<animation>`)

Place `<animate>` inside a layer or as a sibling with `target="<id>"`:

```html
<animate property="x" from="100" to="300" start="0.5" end="1.2" easing="ease_out" />
<animate property="rotation" expr="sin(t * 2.0) * 8.0" start="0" end="5" />
```

- **Attributes:** `property`, `from`, `to`, `start`, `end`, `easing` (`linear`, `ease_in`, `ease_out`, `ease_in_out`, `spring`, etc.), `expr`, `target`.

## JSON-Only Features (Not Yet in HTML DSL)

Use JSON ([SCHEMA.md](SCHEMA.md)) when you need:
- 2.5D world `camera` (`space`, `camera` keyframes)
- `depth_slot`, `uv_warp`, `relight` (living diorama / 2.5D photo relighting)
- Native `caption` (`.srt`/`.vtt` cues) and morphable `path` (`morph_keyframes`)
- `audio_mastering` (`loudnorm_lufs`, `true_peak_db`, `lra`)
