# Style check — night-service re-author

Worked example. This table was filled against a local render of
`references/sample/scene.json` at `work/reanimate-sample/final.mp4` (not
shipped). Re-render and re-read if you change the scene. There is no aggregate
score; states are `match | partial | absent`.

| # | style.md section | State | Evidence (file + t / layer) | Note |
|---|---|---|---|---|
| 1 | Provenance | match | `style.md` §1 | source hash, measured date, ffmpeg version recorded |
| 2 | Canvas & aspect transfer | match | `scene.json` canvas | 720×1280 @ 30 fps, same aspect, no rescale needed |
| 3 | Palette roles | match | `final.mp4 @ 1.5s` · `plate`, `word_1/2` | near-black field + warm off-white type + one accent element (rule or route) |
| 4 | Typography | match | `final.mp4 @ 3.0s` · `route` vs `destination` | same grotesk class and ≈3.2:1 hero:support ratio |
| 5 | Composition | match | `final.mp4 @ 1.5s` · `rule_1`, `kicker_1` | 10% left margin, rule at 80% width, text starts ≈44% height |
| 6 | Motion vocabulary | partial | `final.mp4 @ 0.0–0.4s` · `word_1`, `rule_1` | settle/fade/rule-whip present; `stamp` applied to `route` but reads subtly at 30 fps |
| 7 | Pacing / cut cadence | match | `final.mp4 @ 2.03s, 4.03s` | hard cuts at 2.03/4.03, three 2 s shots = 20 cuts/min |
| 8 | Transitions & motifs | match | `final.mp4 @ 0.3s, 2.6s, 4.6s` · `rule_*` | rule redrawn each shot; field persists across hard cuts |
| 9 | Style vs content | match | `scene.json` vs reference copy | no reference copy, no transit identity, hues changed, roles kept |
| 10 | Applied evidence | match | `references/sample/` | scene, render command, and this check are listed |

Blocking rows (3 palette roles, 7 cut cadence) are both `match`.

Verdict: `ship with recorded delta: stamp is subtle at 30 fps; lengthen to 0.14s if it must read`
