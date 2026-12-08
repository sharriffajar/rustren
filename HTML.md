# rustren HTML DSL Reference

Declarative HTML authoring reference for `rustren` (compiled by `src/compilers/html.rs` into the exact same `Scene` IR as JSON).

> **JSON vs HTML:** Use **JSON** ([SCHEMA.md](SCHEMA.md) / [schema.json](schema.json)) as the primary format when you need 100% feature parity (2.5D world `camera`, `uv_warp`, `relight`, `depth_slot`, or typed Python/TS SDKs). Use **HTML** for concise, token-efficient authoring of UI cards, explainers, captions, modular rigs, and Lottie compositions.

## Root & Metadata Tags

| Tag | Attributes | Notes |
|---|---|---|
| `<scene>` | `width`, `height`, `fps`, `duration`, `background`, `schema-version` | Root tag (not `<html>`). |
| `<profiles>` / `<profile>` | `name`, `width`, `height`, `fps`, `duration`, `background` | Responsive compositions (`--composition <name>`). |
| `<fonts>` / `<font>` | `src` (or `path`) | Local `.ttf` / `.otf` font files. |
| `<audio-tracks>` / `<audio>` | `src`, `start`, `trim-start`, `trim-end`, `volume`, `fade-in`, `fade-out` | Always set `trim-end <= duration`. |
| `<include>` | `src` | Inline another `.html` component (max depth 8). |

## Common Layer Attributes (All Visual Layers)

Attributes accept `kebab-case` (preferred) or `snake_case`:

- **Identity & Timing:** `id` (or `name`), `start`, `end`, `parent`
- **Layout:** `position` (`relative` \| `absolute`), `anchor` (`top_left` \| `center` \| `top_center` \| `bottom_center` \| ...), `margin`, `margin-top`/`right`/`bottom`/`left`
- **Transform:** `opacity`, `scale`, `scale-x`, `scale-y`, `rotation`, `rotate-x`, `rotate-y`, `pivot-x`, `pivot-y`
- **Compositing & FX:** `blend-mode`, `motion-blur`, `blur`, `grain`, `grain-mode` (`film` \| `fine`), `vignette`, `halftone`, `clip-feather`, `wave-warp` (`wave-amplitude`, `wave-wavelength`, `wave-speed`, `wave-direction`), `track-matte` (`alpha` \| `alpha-inverted` \| `luma` \| `luma-inverted`), `<matte>` child layer

## Visual Layer Tags

| Tag | Specific Attributes |
|---|---|
| `<container>` | `x`, `y`, `width`, `height`, `radius`, `background`, `border-color`, `border-width`, `layout` (`row` \| `column`), `justify-content`, `align-items`, `gap`, `padding`, `cascade-opacity`, `clip`, `timeline` (`global` \| `local` \| `series`), `transition` (`fade` \| `pan-up` \| `pan-left` \| `iris`), `transition-duration` |
| `<rect>` | `x`, `y`, `width`, `height`, `radius`, `color`, `border-color`, `border-width` |
| `<circle>` | `cx`, `cy`, `r`, `color`, `border-color`, `border-width` *(animate `cx`/`cy`, not `x`/`y`)* |
| `<text>` | `x`, `y`, `content` (or inner text), `font-size`, `line-height` (multiplier, e.g. `1.35`), `letter-spacing`, `font-family`, `font-weight`, `text-align`, `direction`, `max-width`, `color`, `text-animator` (`mode="char\|word"`, `stagger`, `from-y`, `from-opacity`, `from-scale`) |
| `<image>` | `x`, `y`, `width`, `height`, `src`, `fit` (`cover` \| `contain` \| `fill`) |
| `<svg>` | `x`, `y`, `width`, `height`, `src` (file path or inline `<svg viewBox="0 0 W H">`), `path-progress`, `stroke-dashoffset` |
| `<video>` | `x`, `y`, `width`, `height`, `src`, `fit`, `trim-start`, `trim-end`, `playback-rate`, `loop`, `focal-x`, `focal-y`, `luma-key`, `volume`, `muted` |
| `<waveform>` | `x`, `y`, `width`, `height`, `bars`, `bar-gap`, `color`, `seed`, `speed` |
| `<lottie>` | `x`, `y`, `width`, `height`, `src`, `loop`, `speed`, `progress`, `color-overrides` (JSON map string) |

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
- Experimental `mesh3d` (`--features exp-3d`)
