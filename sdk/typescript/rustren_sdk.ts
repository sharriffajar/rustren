/**
 * Official Rustren TypeScript Authoring SDK.
 *
 * Parametric scene builder, responsive layout helpers, reusable components,
 * multi-segment manifest builder, and unified CLI wrapper over `rustren.d.ts`.
 */

import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import type { AudioTrack, HexColor, IncludeLayer, Layer, RustrenScene } from "./rustren";

export type TimelineLayer = Exclude<Layer, IncludeLayer>;

export type AspectPreset = "16:9" | "9:16" | "1:1" | "720p";

const ASPECT_PRESETS: Record<AspectPreset, [number, number]> = {
  "16:9": [1920, 1080],
  "9:16": [1080, 1920],
  "1:1": [1080, 1080],
  "720p": [1280, 720],
};

export interface SafeZone {
  xMin: number;
  xMax: number;
  yMin: number;
  yMax: number;
  width: number;
  height: number;
  cx: number;
  cy: number;
}

export class ResponsiveLayout {
  constructor(
    public readonly width: number,
    public readonly height: number,
  ) {}

  px(nx: number, ny: number): [number, number] {
    return [Number((nx * this.width).toFixed(2)), Number((ny * this.height).toFixed(2))];
  }

  safeZone(): SafeZone {
    const [x0, x1, y0, y1] =
      this.height > this.width
        ? [0.08, 0.92, 0.15, 0.78]
        : this.height === this.width
          ? [0.08, 0.92, 0.08, 0.92]
          : [0.05, 0.95, 0.05, 0.95];
    const xMin = this.width * x0;
    const xMax = this.width * x1;
    const yMin = this.height * y0;
    const yMax = this.height * y1;
    return {
      xMin,
      xMax,
      yMin,
      yMax,
      width: xMax - xMin,
      height: yMax - yMin,
      cx: (xMin + xMax) * 0.5,
      cy: (yMin + yMax) * 0.5,
    };
  }
}

export interface SceneBuilderOptions {
  width?: number;
  height?: number;
  fps?: number;
  durationSecs?: number;
  background?: HexColor;
  aspect?: AspectPreset;
  schemaVersion?: string;
}

export class SceneBuilder {
  public readonly layout: ResponsiveLayout;
  private scene: RustrenScene;

  constructor(opts: SceneBuilderOptions = {}) {
    const [w, h] = opts.aspect
      ? ASPECT_PRESETS[opts.aspect]
      : [opts.width ?? 1920, opts.height ?? 1080];
    this.layout = new ResponsiveLayout(w, h);
    this.scene = {
      schema_version: opts.schemaVersion ?? "1.2",
      canvas: {
        width: w,
        height: h,
        fps: opts.fps ?? 30,
        duration_secs: opts.durationSecs ?? 5.0,
        background: opts.background ?? "#0F172A",
      },
      fonts: [],
      audio: [],
      layers: [],
    };
  }

  setDuration(durationSecs: number): this {
    this.scene.canvas.duration_secs = durationSecs;
    return this;
  }

  addFont(path: string): this {
    this.scene.fonts = [...(this.scene.fonts ?? []), path];
    return this;
  }

  setAudioMastering(loudnormLufs = -14.0, truePeakDb = -1.5, lra = 11.0): this {
    this.scene.audio_mastering = {
      loudnorm_lufs: loudnormLufs,
      true_peak_db: truePeakDb,
      lra,
    };
    return this;
  }

  addAudio(track: AudioTrack): this {
    this.scene.audio = [...(this.scene.audio ?? []), track];
    return this;
  }

  addLayer(layer: Layer): this {
    this.scene.layers.push(layer);
    return this;
  }

  addSequence(
    shots: Array<{ durationSecs: number; layers: TimelineLayer[] }>,
    opts: { startSec?: number; overlapSecs?: number; updateCanvasDuration?: boolean } = {},
  ): number {
    let cursor = opts.startSec ?? 0.0;
    const overlap = opts.overlapSecs ?? 0.0;
    shots.forEach((shot, idx) => {
      const shotStart = Math.max(0.0, cursor - (idx > 0 ? overlap : 0.0));
      const shotEnd = shotStart + shot.durationSecs;
      for (const layer of shot.layers) {
        this.scene.layers.push({
          ...layer,
          start_sec: layer.start_sec ?? Number(shotStart.toFixed(4)),
          end_sec: layer.end_sec ?? Number(shotEnd.toFixed(4)),
        });
      }
      cursor = shotEnd;
    });
    if (opts.updateCanvasDuration ?? true) {
      this.scene.canvas.duration_secs = Number(cursor.toFixed(4));
    }
    return cursor;
  }

  build(): RustrenScene {
    return this.scene;
  }

  write(filePath: string): string {
    mkdirSync(dirname(filePath), { recursive: true });
    writeFileSync(filePath, JSON.stringify(this.scene, null, 2) + "\n", "utf8");
    return filePath;
  }
}

export class ManifestBuilder {
  private manifest: {
    manifest_version: string;
    composition?: string;
    segments: Array<{
      id?: string;
      src: string;
      transition?: { kind: string; duration_secs: number };
    }>;
    audio: AudioTrack[];
  };

  constructor(composition?: string) {
    this.manifest = { manifest_version: "1.0", segments: [], audio: [] };
    if (composition) this.manifest.composition = composition;
  }

  addSegment(src: string, opts: { id?: string; transition?: string; transitionSecs?: number } = {}): this {
    this.manifest.segments.push({
      src,
      ...(opts.id ? { id: opts.id } : {}),
      ...(opts.transition
        ? { transition: { kind: opts.transition, duration_secs: opts.transitionSecs ?? 0.5 } }
        : {}),
    });
    return this;
  }

  addAudio(track: AudioTrack): this {
    this.manifest.audio.push(track);
    return this;
  }

  write(filePath: string): string {
    mkdirSync(dirname(filePath), { recursive: true });
    writeFileSync(filePath, JSON.stringify(this.manifest, null, 2) + "\n", "utf8");
    return filePath;
  }
}

export function lowerThird(
  layout: ResponsiveLayout,
  opts: { title: string; subtitle?: string; accent?: HexColor; startSec?: number; endSec?: number },
): Layer[] {
  const safe = layout.safeZone();
  const cardW = Math.min(safe.width * 0.72, 680);
  const cardH = opts.subtitle ? 112 : 72;
  const x = Number(safe.xMin.toFixed(2));
  const y = Number((safe.yMax - cardH - 16).toFixed(2));
  const start_sec = opts.startSec ?? 0;
  const end_sec = opts.endSec ?? 4;
  const layers: Layer[] = [
    { type: "rect", x, y, width: cardW, height: cardH, radius: 14, color: "#0F172AE6", start_sec, end_sec },
    { type: "rect", x, y, width: 8, height: cardH, radius: 4, color: opts.accent ?? "#38BDF8", start_sec, end_sec },
    {
      type: "text",
      x: x + 28,
      y: y + 18,
      content: opts.title,
      font_size: 32,
      font_weight: "bold",
      color: "#FFFFFF",
      max_width: cardW - 44,
      start_sec,
      end_sec,
    },
  ];
  if (opts.subtitle) {
    layers.push({
      type: "text",
      x: x + 28,
      y: y + 62,
      content: opts.subtitle,
      font_size: 22,
      color: "#CBD5E1",
      max_width: cardW - 44,
      start_sec,
      end_sec,
    });
  }
  return layers;
}

export class RustrenCLI {
  constructor(private readonly binary = "rustren") {}

  private runJson(args: string[]): unknown {
    const stdout = execFileSync(this.binary, args, { encoding: "utf8" });
    return stdout.trim() ? JSON.parse(stdout) : {};
  }

  validate(scenePath: string, strictDeterminism = false): unknown {
    const args = ["validate", scenePath, "--error-format", "json"];
    if (strictDeterminism) args.push("--strict-determinism");
    return this.runJson(args);
  }

  snapshot(scenePath: string, timestamps: number[], output: string, sheet = true): unknown {
    const args = [
      "snapshot",
      scenePath,
      "-t",
      timestamps.map((t) => t.toFixed(3)).join(","),
      "-o",
      output,
      "--error-format",
      "json",
    ];
    if (sheet) args.push("--sheet");
    return this.runJson(args);
  }

  render(
    scenePath: string,
    output: string,
    opts: { draft?: boolean; finalQuality?: boolean; crf?: number; preset?: string; composition?: string } = {},
  ): unknown {
    const args = ["render", scenePath, "-o", output, "--error-format", "json"];
    if (opts.draft) args.push("--draft");
    if (opts.finalQuality) args.push("--final");
    if (opts.crf !== undefined) args.push("--crf", String(opts.crf));
    if (opts.preset) args.push("--preset", opts.preset);
    if (opts.composition) args.push("--composition", opts.composition);
    return this.runJson(args);
  }

  build(
    manifestPath: string,
    output: string,
    opts: {
      draft?: boolean;
      finalQuality?: boolean;
      noCache?: boolean;
      crf?: number;
      preset?: string;
      composition?: string;
    } = {},
  ): unknown {
    const args = ["build", manifestPath, "-o", output, "--error-format", "json"];
    if (opts.draft) args.push("--draft");
    if (opts.finalQuality) args.push("--final");
    if (opts.noCache) args.push("--no-cache");
    if (opts.crf !== undefined) args.push("--crf", String(opts.crf));
    if (opts.preset) args.push("--preset", opts.preset);
    if (opts.composition) args.push("--composition", opts.composition);
    return this.runJson(args);
  }
}
