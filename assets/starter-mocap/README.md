# Public CC0 Basic Mocap Starter Pack & Mixamo Guide

This folder bundles a **100% public-domain (`CC0 1.0`)** starter pack of 12 essential humanoid animations so anyone who clones `rustren` can immediately test rigged character animation (`three-kit/blocks/modular_humanoid.mjs`) out of the box—no account or external downloads required.

---

## 1. Included Public Starter Pack (`CC0 1.0`)

- **File**: `quaternius_ual_basic_cc0.glb` (`277 KB`, skeleton + 52-bone rotation tracks + Hips translation, mesh pruned)
- **Source & Credit**: Extracted from the free **Universal Animation Library (Standard)** created by **[@Quaternius](https://quaternius.com)** ([itch.io pack](https://quaternius.itch.io/universal-animation-library))
- **License**: **CC0 1.0 Universal (Public Domain)** — free for personal, open-source, and commercial projects with no royalties or attribution required (full text in [`LICENSE-CC0.txt`](./LICENSE-CC0.txt)).
- **12 Basic Clips Included**:
  - `Idle_Loop`, `Idle_Talking_Loop`
  - `Walk_Loop`, `Jog_Fwd_Loop`, `Sprint_Loop`
  - `Jump_Start`, `Jump_Loop`, `Jump_Land`
  - `Sitting_Idle_Loop`, `Sitting_Talking_Loop`
  - `Dance_Loop`, `Interact`

### Quick Usage in Any `<three>` Stage
`scripts/render_three.mjs` automatically mounts this directory at `/starter-mocap/`:

```js
import { loadModularHumanoid } from '/three-kit/blocks/modular_humanoid.mjs';

const hero = await loadModularHumanoid('./assets/character.glb');
await hero.loadClips('/starter-mocap/quaternius_ual_basic_cc0.glb');

window.renderFrame = (t) => {
  hero.setClipPose('Idle_Talking_Loop', t);
  renderer.render(scene, camera);
};
```

---

## 2. Adding Your Own Adobe Mixamo `.fbx` Clips (License Compliance & Quick Guide)

> **Why raw Mixamo `.fbx` files are NOT included in this repository:**
> Out of respect for **Adobe Mixamo's Terms of Use**, raw Mixamo `.fbx` / `.dae` files are **never redistributed** in this public repository (`*.fbx` and `local-assets/` are strictly gitignored). Adobe allows free royalty-free use of Mixamo animations in personal and commercial renders/videos, provided each creator downloads the source files directly from [mixamo.com](https://www.mixamo.com).

### 1-Minute Setup for Your Own Mixamo Clips
1. Sign in at **[mixamo.com](https://www.mixamo.com)** (free Adobe account) and select a neutral rig such as **Y Bot** or **X Bot** in the *Characters* tab.
2. Search and download any basic clips you want (good starters: *Breathing Idle*, *Walking*, *Running*, *Talking*, *Sitting Talking*, *Waving*, *Jumping*) using these download settings:
   - **Format**: `FBX Binary (.fbx)`
   - **Skin**: `Without Skin`
   - **Frames per Second**: `30`
   - **Keyframe Reduction**: `none`
   - *(Tip: For **Walking / Running**, check **In Place** if you want in-place loops — though `modular_humanoid.mjs` also auto-strips root-motion drift with `inPlace: 'auto'` and exposes `clip.rootVelocity.z` for zero-skate ground locking!)*
3. Drop your downloaded `.fbx` files into **`local-assets/mocap/`** (already gitignored).
4. Load them directly in any `stage.html` via the automatic `/mocap/` mount, or search your local library with the CLI:
   ```bash
   node scripts/mocap_catalog.mjs search "talking" --inspect
   ```
   ```js
   await hero.loadClip('/mocap/Talking.fbx', { name: 'talk', mode: 'hybrid', inPlace: 'auto' });
   hero.setClipPose('talk', t);
   ```
