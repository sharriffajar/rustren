/**
 * three-kit/director.mjs — Pre-compiled pure-seek choreography kernel for rustren <three>.
 *
 * Wraps GSAP 3.13+ (`tl.totalTime(t, true)`) + 6 CatmullRomCurve3 camera presets +
 * deterministic `AnimationMixer.setTime(t)` binding so `--workers 1` and `--workers N`
 * produce bit-identical frames at any random-access timestamp `t`.
 */
import * as THREE from 'three';
import { gsap } from 'gsap';
import { clamp01, seekMixerStateless } from './blocks/_utils.mjs';

// Disable real-time lag smoothing; director drives GSAP strictly via totalTime(t, true).
gsap.ticker.lagSmoothing(0);

const v3 = (a, fallback = [0, 0, 0]) => {
  if (a instanceof THREE.Vector3) return a.clone();
  const src = Array.isArray(a) ? a : fallback;
  return new THREE.Vector3(src[0] ?? 0, src[1] ?? 0, src[2] ?? 0);
};

function makeCurve(points) {
  return new THREE.CatmullRomCurve3(points.map(p => v3(p)), false, 'catmullrom', 0.5);
}

function buildOrbitCurve(center, radius, startAngle, endAngle, yStart, yEnd, segments = 12) {
  const pts = [];
  for (let i = 0; i <= segments; i++) {
    const f = i / segments;
    const a = startAngle + (endAngle - startAngle) * f;
    const y = yStart + (yEnd - yStart) * f;
    pts.push(new THREE.Vector3(center.x + Math.sin(a) * radius, y, center.z + Math.cos(a) * radius));
  }
  return new THREE.CatmullRomCurve3(pts, false, 'catmullrom', 0.5);
}

/**
 * Compile a declarative camera beat spec into a pure stateless evaluator `evalCamera(u, camera)`.
 * Presets: hero_orbit | whip_pan | rack_dolly | low_reveal | top_slide | punch_in | custom_spline
 */
function compileCameraPreset(beat) {
  const preset = beat.preset || 'rack_dolly';
  const baseFov = beat.fov ?? null;
  const fromFov = beat.fromFov ?? baseFov;
  const toFov = beat.toFov ?? baseFov;
  const baseRoll = beat.roll ?? 0;
  const rollPeak = beat.rollPeak ?? 0;

  let posCurve = null;
  let lookCurve = null;
  let defaultEase = 'power2.inOut';

  if (preset === 'hero_orbit') {
    const target = v3(beat.target, [0, 1.0, 0]);
    const radius = beat.radius ?? 7.5;
    const fromAngle = beat.fromAngle ?? -0.55;
    const toAngle = beat.toAngle ?? 0.55;
    const height = beat.height ?? (target.y + 1.8);
    const heightEnd = beat.heightEnd ?? (height + (beat.heightDelta ?? 0.4));
    posCurve = buildOrbitCurve(target, radius, fromAngle, toAngle, height, heightEnd, 14);
    lookCurve = makeCurve([target, v3(beat.targetEnd, [target.x, target.y, target.z])]);
    defaultEase = 'sine.inOut';
  } else if (preset === 'whip_pan') {
    const fromPos = v3(beat.fromPos, [-6, 2.5, 9]);
    const toPos = v3(beat.toPos, [6, 2.5, 9]);
    const midPos = beat.midPos
      ? v3(beat.midPos)
      : fromPos.clone().lerp(toPos, 0.5).add(new THREE.Vector3(0, 0, beat.arcZ ?? -1.2));
    const fromTarget = v3(beat.fromTarget, [-4, 1.5, 0]);
    const toTarget = v3(beat.toTarget, [4, 1.5, 0]);
    posCurve = makeCurve([fromPos, midPos, toPos]);
    lookCurve = makeCurve([fromTarget, fromTarget.clone().lerp(toTarget, 0.5), toTarget]);
    defaultEase = 'expo.inOut';
  } else if (preset === 'rack_dolly') {
    const fromPos = v3(beat.fromPos, [0, 2.0, 11.0]);
    const toPos = v3(beat.toPos, [0, 1.8, 6.2]);
    const midPos = beat.midPos
      ? v3(beat.midPos)
      : fromPos.clone().lerp(toPos, 0.5).add(new THREE.Vector3(beat.arcX ?? 0.35, beat.arcY ?? 0.2, 0));
    const fromTarget = v3(beat.fromTarget ?? beat.target, [0, 1.2, 0]);
    const toTarget = v3(beat.toTarget ?? beat.target, [fromTarget.x, fromTarget.y, fromTarget.z]);
    posCurve = makeCurve([fromPos, midPos, toPos]);
    lookCurve = makeCurve([fromTarget, fromTarget.clone().lerp(toTarget, 0.5), toTarget]);
    defaultEase = 'power2.inOut';
  } else if (preset === 'low_reveal') {
    const targetStart = v3(beat.fromTarget ?? beat.target, [0, 0.6, 0]);
    const targetEnd = v3(beat.toTarget, [targetStart.x, targetStart.y + (beat.tiltUp ?? 2.6), targetStart.z]);
    const dist = beat.distance ?? 8.5;
    const lateral = beat.lateral ?? 1.4;
    const fromPos = v3(beat.fromPos, [targetStart.x - lateral, beat.baseY ?? 0.65, targetStart.z + dist * 0.82]);
    const midPos = new THREE.Vector3(targetStart.x, (fromPos.y + (beat.topY ?? 3.6)) * 0.55, targetStart.z + dist * 0.96);
    const toPos = v3(beat.toPos, [targetStart.x + lateral * 0.5, beat.topY ?? 3.6, targetStart.z + dist]);
    posCurve = makeCurve([fromPos, midPos, toPos]);
    lookCurve = makeCurve([targetStart, targetStart.clone().lerp(targetEnd, 0.5), targetEnd]);
    defaultEase = 'power3.out';
  } else if (preset === 'top_slide') {
    const height = beat.height ?? 10.5;
    const offsetZ = beat.offsetZ ?? 2.2;
    const fromCenter = v3(beat.fromTarget, [-4.5, 0, 0]);
    const toCenter = v3(beat.toTarget, [4.5, 0, 0]);
    const fromPos = v3(beat.fromPos, [fromCenter.x, height, fromCenter.z + offsetZ]);
    const toPos = v3(beat.toPos, [toCenter.x, height, toCenter.z + offsetZ]);
    posCurve = makeCurve([fromPos, fromPos.clone().lerp(toPos, 0.5), toPos]);
    lookCurve = makeCurve([fromCenter, fromCenter.clone().lerp(toCenter, 0.5), toCenter]);
    defaultEase = 'power1.inOut';
  } else if (preset === 'punch_in') {
    const target = v3(beat.target, [0, 1.2, 0]);
    const fromPos = v3(beat.fromPos, [target.x, target.y + 0.5, target.z + 10.0]);
    const toPos = v3(beat.toPos, [target.x, target.y + 0.2, target.z + 5.0]);
    posCurve = makeCurve([fromPos, fromPos.clone().lerp(toPos, 0.5), toPos]);
    lookCurve = makeCurve([target, target]);
    defaultEase = 'expo.out';
  } else if (preset === 'custom_spline') {
    if (!Array.isArray(beat.points) || beat.points.length < 2) {
      throw new Error('custom_spline beat requires `points` array with >= 2 [x,y,z] waypoints');
    }
    posCurve = makeCurve(beat.points);
    const targetPts = Array.isArray(beat.targets) && beat.targets.length >= 2
      ? beat.targets
      : [beat.target ?? [0, 0, 0], beat.target ?? [0, 0, 0]];
    lookCurve = makeCurve(targetPts);
    defaultEase = 'power2.inOut';
  } else {
    throw new Error(`Unknown camera preset "${preset}". Expected: hero_orbit, whip_pan, rack_dolly, low_reveal, top_slide, punch_in, custom_spline.`);
  }

  const tmpPos = new THREE.Vector3();
  const tmpLook = new THREE.Vector3();
  const whipKick = preset === 'whip_pan' ? (beat.rollPeak ?? 0.085) : rollPeak;

  return {
    ease: beat.ease || defaultEase,
    evalCamera(u, camera) {
      const cu = clamp01(u);
      posCurve.getPoint(cu, tmpPos);
      lookCurve.getPoint(cu, tmpLook);
      camera.position.copy(tmpPos);
      camera.up.set(0, 1, 0);
      camera.lookAt(tmpLook);
      const roll = baseRoll + whipKick * Math.sin(cu * Math.PI);
      if (Math.abs(roll) > 1e-6) {
        camera.rotateZ(roll);
      }
      if (fromFov !== null && toFov !== null) {
        const nextFov = fromFov + (toFov - fromFov) * cu;
        if (Math.abs(camera.fov - nextFov) > 1e-4) {
          camera.fov = nextFov;
          camera.updateProjectionMatrix();
        }
      }
    },
  };
}

export const CAMERA_PRESETS = [
  'hero_orbit',
  'whip_pan',
  'rack_dolly',
  'low_reveal',
  'top_slide',
  'punch_in',
  'custom_spline',
];

/**
 * Create a deterministic pure-seek Director driving a Three.js camera, GSAP timeline,
 * registered blocks `{ update(t) }`, and glTF `AnimationMixer` instances.
 */
export function createDirector(camera, opts = {}) {
  const tl = gsap.timeline({ paused: true });
  const cameraBeats = [];
  const blocks = [];
  const mixers = [];
  const defaultFov = camera.fov;

  function addCameraBeats(beats) {
    for (const beat of beats) {
      const start = Number.isFinite(Number(beat.start)) ? Number(beat.start) : 0;
      const rawEnd = beat.end !== undefined ? Number(beat.end) : (start + Number(beat.duration ?? 2.0));
      const end = Number.isFinite(rawEnd) ? Math.max(start + 1e-4, rawEnd) : start + 2.0;
      const duration = end - start;
      const compiled = compileCameraPreset(beat);
      const proxy = { u: 0 };
      tl.fromTo(
        proxy,
        { u: 0 },
        { u: 1, duration, ease: compiled.ease, immediateRender: false },
        start
      );
      cameraBeats.push({ start, end, proxy, evalCamera: compiled.evalCamera });
    }
    cameraBeats.sort((a, b) => a.start - b.start);
    return api;
  }

  /**
   * Add a deterministic GSAP `fromTo` tween (always use `fromTo`, never relative `.to()`,
   * so cold-starting workers at any timestamp `t` produce identical state).
   */
  function fromTo(target, fromVars, toVars, position = 0) {
    tl.fromTo(target, { ...fromVars }, { ...toVars, immediateRender: false }, position);
    return api;
  }

  /** Register any three-kit block `{ object, update(t) }` or raw `(t) => void` updater. */
  function register(blockOrFn) {
    if (typeof blockOrFn === 'function') {
      blocks.push(blockOrFn);
    } else if (blockOrFn && typeof blockOrFn.update === 'function') {
      blocks.push((t) => blockOrFn.update(t));
    }
    return api;
  }

  /**
   * Bind a THREE.AnimationMixer deterministically using `mixer.setTime(localT)`.
   * Never call `mixer.update(dt)` inside multi-worker renders.
   */
  function bindMixer(mixer, { start = 0, timeScale = 1.0, loopDuration = null } = {}) {
    mixers.push({ mixer, start, timeScale, loopDuration });
    return api;
  }

  let hasSeeked = false;

  /** O(1) deterministic seek to elapsed time `t` (seconds). Safe for any worker chunk. */
  function seek(t) {
    const sec = Math.max(0, Number(t) || 0);
    if (!hasSeeked) {
      hasSeeked = true;
      // GSAP skips totalTime(0) when timeline starts at 0; nudge once so fromTo(..., 0) renders frame 0 identically!
      if (sec === 0) tl.totalTime(1e-6, true);
    }
    tl.totalTime(sec, true);

    if (cameraBeats.length > 0) {
      // Prefer the latest beat whose [start, end] interval actually contains `sec`
      // (so a short nested cutaway beat returns cleanly to an enclosing longer beat).
      // If between beats, hold the latest started beat; before all beats, hold beat 0.
      let active = null;
      let lastStarted = cameraBeats[0];
      for (let i = 0; i < cameraBeats.length; i++) {
        const b = cameraBeats[i];
        if (sec >= b.start - 1e-6) {
          lastStarted = b;
          if (sec <= b.end + 1e-6) {
            active = b;
          }
        } else {
          break;
        }
      }
      if (!active) active = lastStarted;
      const u = sec <= active.start ? 0 : sec >= active.end ? 1 : active.proxy.u;
      if (Math.abs(camera.fov - defaultFov) > 1e-4) {
        camera.fov = defaultFov;
        camera.updateProjectionMatrix();
      }
      active.evalCamera(u, camera);
    }

    for (const m of mixers) {
      const elapsed = Math.max(0, sec - m.start);
      const raw = elapsed * m.timeScale;
      let lt;
      if (m.loopDuration && m.loopDuration > 0) {
        lt = ((raw % m.loopDuration) + m.loopDuration) % m.loopDuration;
      } else {
        lt = Math.max(0, raw);
      }
      seekMixerStateless(m.mixer, lt);
    }

    for (const fn of blocks) {
      fn(sec);
    }
  }

  const api = {
    timeline: tl,
    addCameraBeats,
    fromTo,
    register,
    bindMixer,
    seek,
  };

  if (Array.isArray(opts.beats) && opts.beats.length > 0) {
    addCameraBeats(opts.beats);
  }
  return api;
}
