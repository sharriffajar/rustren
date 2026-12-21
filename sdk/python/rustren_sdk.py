"""Official Rustren Python Authoring SDK.

Parametric scene builder, responsive layout helpers, reusable components,
multi-segment manifest builder, and unified CLI wrapper over `rustren_types.py`.
Zero external dependencies (Python 3.9+ stdlib only).
"""

from __future__ import annotations

import json
import os
import subprocess
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Sequence, Tuple

ASPECT_PRESETS: Dict[str, Tuple[int, int]] = {
    "16:9": (1920, 1080),
    "9:16": (1080, 1920),
    "1:1": (1080, 1080),
    "720p": (1280, 720),
}


@dataclass(frozen=True)
class SafeZone:
    x_min: float
    x_max: float
    y_min: float
    y_max: float

    @property
    def width(self) -> float:
        return self.x_max - self.x_min

    @property
    def height(self) -> float:
        return self.y_max - self.y_min

    @property
    def cx(self) -> float:
        return (self.x_min + self.x_max) * 0.5

    @property
    def cy(self) -> float:
        return (self.y_min + self.y_max) * 0.5


class ResponsiveLayout:
    """Normalized (0.0..1.0) coordinate helper and platform-safe zone calculator."""

    def __init__(self, width: int, height: int) -> None:
        self.width = width
        self.height = height

    def px(self, nx: float, ny: float) -> Tuple[float, float]:
        """Convert normalized (0.0..1.0) coordinates to canvas pixels."""
        return (round(nx * self.width, 2), round(ny * self.height, 2))

    def size(self, nw: float, nh: float) -> Tuple[float, float]:
        return (round(nw * self.width, 2), round(nh * self.height, 2))

    def safe_zone(self) -> SafeZone:
        """Return safe area avoiding TikTok/Reels/Shorts HUD zones on 9:16."""
        if self.height > self.width:
            # 9:16 portrait: avoid top 15% and bottom 22%
            return SafeZone(
                x_min=self.width * 0.08,
                x_max=self.width * 0.92,
                y_min=self.height * 0.15,
                y_max=self.height * 0.78,
            )
        if self.height == self.width:
            return SafeZone(
                x_min=self.width * 0.08,
                x_max=self.width * 0.92,
                y_min=self.height * 0.08,
                y_max=self.height * 0.92,
            )
        return SafeZone(
            x_min=self.width * 0.05,
            x_max=self.width * 0.95,
            y_min=self.height * 0.05,
            y_max=self.height * 0.95,
        )


class SceneBuilder:
    """Fluent parametric builder for Rustren Schema v1.2 scenes."""

    def __init__(
        self,
        *,
        width: int = 1920,
        height: int = 1080,
        fps: int = 30,
        duration_secs: float = 5.0,
        background: str = "#0F172A",
        aspect: Optional[str] = None,
        schema_version: str = "1.2",
    ) -> None:
        if aspect is not None:
            if aspect not in ASPECT_PRESETS:
                raise ValueError(f"Unknown aspect preset '{aspect}' (expected one of {list(ASPECT_PRESETS)})")
            width, height = ASPECT_PRESETS[aspect]
        self.layout = ResponsiveLayout(width, height)
        self._scene: Dict[str, Any] = {
            "schema_version": schema_version,
            "canvas": {
                "width": width,
                "height": height,
                "fps": fps,
                "duration_secs": duration_secs,
                "background": background,
            },
            "fonts": [],
            "audio": [],
            "layers": [],
        }

    def set_duration(self, duration_secs: float) -> "SceneBuilder":
        self._scene["canvas"]["duration_secs"] = duration_secs
        return self

    def add_font(self, path: str) -> "SceneBuilder":
        self._scene["fonts"].append(path)
        return self

    def set_world(self, **world_spec: Any) -> "SceneBuilder":
        self._scene["world"] = world_spec
        return self

    def set_audio_mastering(
        self,
        *,
        loudnorm_lufs: float = -14.0,
        true_peak_db: float = -1.5,
        lra: float = 11.0,
    ) -> "SceneBuilder":
        self._scene["audio_mastering"] = {
            "loudnorm_lufs": loudnorm_lufs,
            "true_peak_db": true_peak_db,
            "lra": lra,
        }
        return self

    def add_audio(
        self,
        src: str,
        *,
        id: Optional[str] = None,
        start_sec: float = 0.0,
        volume: float = 1.0,
        trim_start_sec: Optional[float] = None,
        trim_end_sec: Optional[float] = None,
        duck_by: Optional[str] = None,
        duck_db: float = -10.0,
        fade_in_secs: float = 0.0,
        fade_out_secs: float = 0.0,
    ) -> "SceneBuilder":
        track: Dict[str, Any] = {
            "src": src,
            "start_sec": start_sec,
            "volume": volume,
        }
        if id is not None:
            track["id"] = id
        if trim_start_sec is not None:
            track["trim_start_sec"] = trim_start_sec
        if trim_end_sec is not None:
            track["trim_end_sec"] = trim_end_sec
        if duck_by is not None:
            track["duck_by"] = duck_by
            track["duck_db"] = duck_db
        if fade_in_secs > 0:
            track["fade_in_secs"] = fade_in_secs
        if fade_out_secs > 0:
            track["fade_out_secs"] = fade_out_secs
        self._scene["audio"].append(track)
        return self

    def add_layer(self, layer: Dict[str, Any]) -> "SceneBuilder":
        self._scene["layers"].append(layer)
        return self

    def add_component(
        self,
        component_fn: Callable[..., Sequence[Dict[str, Any]]],
        *args: Any,
        **kwargs: Any,
    ) -> "SceneBuilder":
        """Compose a reusable parametric component function returning 1+ layers."""
        for layer in component_fn(self.layout, *args, **kwargs):
            self._scene["layers"].append(layer)
        return self

    def add_sequence(
        self,
        shots: Sequence[Tuple[float, Sequence[Dict[str, Any]]]],
        *,
        start_sec: float = 0.0,
        overlap_secs: float = 0.0,
        update_canvas_duration: bool = True,
    ) -> float:
        """Append sequential shots `(duration, layers)` and return total end time."""
        cursor = start_sec
        for idx, (dur, layers) in enumerate(shots):
            shot_start = max(0.0, cursor - (overlap_secs if idx > 0 else 0.0))
            shot_end = shot_start + dur
            for layer in layers:
                cloned = dict(layer)
                cloned.setdefault("start_sec", round(shot_start, 4))
                cloned.setdefault("end_sec", round(shot_end, 4))
                self._scene["layers"].append(cloned)
            cursor = shot_end
        if update_canvas_duration:
            self._scene["canvas"]["duration_secs"] = round(cursor, 4)
        return cursor

    def add_caption(
        self,
        *,
        src: Optional[str] = None,
        cues: Optional[List[Dict[str, Any]]] = None,
        preset: str = "pill",
        y: Optional[float] = None,
        font_size: float = 44.0,
        color: str = "#FFFFFF",
        highlight_color: str = "#FACC15",
        background: Optional[str] = "#000000B3",
    ) -> "SceneBuilder":
        safe = self.layout.safe_zone()
        layer: Dict[str, Any] = {
            "type": "caption",
            "x": round(safe.cx, 2),
            "y": round(y if y is not None else safe.y_max - font_size, 2),
            "anchor": "center",
            "preset": preset,
            "font_size": font_size,
            "color": color,
            "highlight_color": highlight_color,
            "max_width": round(safe.width, 2),
        }
        if src is not None:
            layer["src"] = src
        if cues is not None:
            layer["cues"] = cues
        if background is not None:
            layer["background"] = background
        return self.add_layer(layer)

    def build(self) -> Dict[str, Any]:
        return self._scene

    def validate_local(self) -> List[str]:
        """Fast stdlib-only structural checks before invoking the Rust CLI.

        Catches the common AI-authoring mistakes that do not need a subprocess:
        layer `id` instead of `name`, missing layer `type`, text layers missing
        `content`/`font_family`, flex children using explicit x/y without
        `position: "absolute"`, and audio `trim_end_sec` past the canvas end.
        """
        issues: List[str] = []
        scene = self._scene
        canvas = scene.get("canvas") if isinstance(scene.get("canvas"), dict) else {}
        duration_raw = canvas.get("duration_secs")
        duration: Optional[float]
        try:
            duration = float(duration_raw) if duration_raw is not None else None
        except (TypeError, ValueError):
            duration = None
        fonts = scene.get("fonts")
        has_fonts = isinstance(fonts, list) and len(fonts) > 0

        def check_layer(layer: Any, path: str) -> None:
            if not isinstance(layer, dict):
                issues.append(f"{path}: layer must be an object")
                return
            if "id" in layer and "name" not in layer:
                issues.append(
                    f"{path}: uses 'id' without 'name' (layer property is 'name')"
                )
            layer_type = layer.get("type")
            if "type" not in layer or layer_type is None or layer_type == "":
                issues.append(f"{path}: missing required 'type'")
            if layer_type == "text":
                if "content" not in layer or layer.get("content") is None:
                    issues.append(f"{path}: text layer missing 'content'")
                if has_fonts and (
                    "font_family" not in layer or layer.get("font_family") is None
                ):
                    issues.append(
                        f"{path}: text layer missing 'font_family' while root 'fonts' is non-empty"
                    )
            children = layer.get("children")
            if isinstance(children, list):
                layout = layer.get("layout")
                direction = layout.get("direction") if isinstance(layout, dict) else None
                for child_idx, child in enumerate(children):
                    child_path = f"{path}.children[{child_idx}]"
                    if (
                        direction in ("row", "column")
                        and isinstance(child, dict)
                        and ("x" in child or "y" in child)
                        and child.get("position") != "absolute"
                    ):
                        issues.append(
                            f"{child_path}: uses explicit x/y inside flex container "
                            "(layout.direction row/column) without position='absolute'"
                        )
                    check_layer(child, child_path)

        layers = scene.get("layers")
        if isinstance(layers, list):
            for layer_idx, layer in enumerate(layers):
                check_layer(layer, f"layers[{layer_idx}]")

        audio = scene.get("audio")
        if isinstance(audio, list) and duration is not None:
            for idx, track in enumerate(audio):
                if not isinstance(track, dict):
                    continue
                trim_end = track.get("trim_end_sec")
                if (
                    isinstance(trim_end, (int, float))
                    and not isinstance(trim_end, bool)
                    and trim_end > duration
                ):
                    issues.append(
                        f"audio[{idx}]: trim_end_sec ({trim_end}) exceeds "
                        f"canvas.duration_secs ({duration})"
                    )
        return issues

    def write(self, path: str | Path, check_local: bool = False) -> Path:
        if check_local:
            issues = self.validate_local()
            if issues:
                raise ValueError(
                    "SceneBuilder local validation failed:\n"
                    + "\n".join(f"- {issue}" for issue in issues)
                )
        out = Path(path)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(self._scene, indent=2) + "\n", encoding="utf-8")
        return out


class ManifestBuilder:
    """Builder for multi-segment `rustren build` manifests."""

    def __init__(self, composition: Optional[str] = None) -> None:
        self._manifest: Dict[str, Any] = {
            "manifest_version": "1.0",
            "segments": [],
            "audio": [],
        }
        if composition:
            self._manifest["composition"] = composition

    def add_segment(
        self,
        src: str,
        *,
        id: Optional[str] = None,
        transition: Optional[str] = None,
        transition_secs: float = 0.5,
    ) -> "ManifestBuilder":
        seg: Dict[str, Any] = {"src": src}
        if id:
            seg["id"] = id
        if transition:
            seg["transition"] = {"kind": transition, "duration_secs": transition_secs}
        self._manifest["segments"].append(seg)
        return self

    def add_audio(self, src: str, **kwargs: Any) -> "ManifestBuilder":
        self._manifest["audio"].append({"src": src, **kwargs})
        return self

    def write(self, path: str | Path) -> Path:
        out = Path(path)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(self._manifest, indent=2) + "\n", encoding="utf-8")
        return out


# --- Built-in Reusable Parametric Components ---


def lower_third(
    layout: ResponsiveLayout,
    *,
    title: str,
    subtitle: str = "",
    accent: str = "#38BDF8",
    start_sec: float = 0.0,
    end_sec: float = 4.0,
) -> List[Dict[str, Any]]:
    """Reusable broadcast lower-third card placed inside the platform safe zone."""
    safe = layout.safe_zone()
    card_w = min(safe.width * 0.72, 680.0)
    card_h = 112.0 if subtitle else 72.0
    x = round(safe.x_min, 2)
    y = round(safe.y_max - card_h - 16.0, 2)
    layers: List[Dict[str, Any]] = [
        {
            "type": "rect",
            "x": x,
            "y": y,
            "width": round(card_w, 2),
            "height": card_h,
            "radius": 14.0,
            "color": "#0F172AE6",
            "start_sec": start_sec,
            "end_sec": end_sec,
        },
        {
            "type": "rect",
            "x": x,
            "y": y,
            "width": 8.0,
            "height": card_h,
            "radius": 4.0,
            "color": accent,
            "start_sec": start_sec,
            "end_sec": end_sec,
        },
        {
            "type": "text",
            "x": x + 28.0,
            "y": y + 18.0,
            "content": title,
            "font_size": 32.0,
            "font_weight": "bold",
            "color": "#FFFFFF",
            "max_width": round(card_w - 44.0, 2),
            "start_sec": start_sec,
            "end_sec": end_sec,
        },
    ]
    if subtitle:
        layers.append(
            {
                "type": "text",
                "x": x + 28.0,
                "y": y + 62.0,
                "content": subtitle,
                "font_size": 22.0,
                "color": "#CBD5E1",
                "max_width": round(card_w - 44.0, 2),
                "start_sec": start_sec,
                "end_sec": end_sec,
            }
        )
    return layers


class RustrenCLI:
    """Unified Python wrapper for `rustren` CLI subcommands."""

    def __init__(self, binary: Optional[str] = None) -> None:
        self.binary = binary if binary is not None else os.environ.get("RUSTREN_BIN", "rustren")

    def _run(self, args: List[str]) -> Dict[str, Any]:
        proc = subprocess.run(
            [self.binary, *args],
            capture_output=True,
            text=True,
            check=False,
        )
        try:
            payload = json.loads(proc.stdout) if proc.stdout.strip() else {}
        except json.JSONDecodeError:
            payload = {"stdout": proc.stdout, "stderr": proc.stderr}
        if proc.returncode != 0:
            raise RuntimeError(f"rustren failed (exit {proc.returncode}): {proc.stderr or proc.stdout}")
        return payload

    def _run_json_status(self, args: List[str]) -> Dict[str, Any]:
        """Run a JSON-emitting command and return its payload even on non-zero exit."""
        proc = subprocess.run(
            [self.binary, *args],
            capture_output=True,
            text=True,
            check=False,
        )
        try:
            parsed = json.loads(proc.stdout) if proc.stdout.strip() else {}
        except json.JSONDecodeError:
            parsed = {"stdout": proc.stdout, "stderr": proc.stderr}
        if isinstance(parsed, dict):
            payload = dict(parsed)
        else:
            payload = {"result": parsed}
        payload["exit_code"] = proc.returncode
        return payload

    def validate(self, scene_path: str | Path, *, strict_determinism: bool = False) -> Dict[str, Any]:
        args = ["validate", str(scene_path), "--error-format", "json"]
        if strict_determinism:
            args.append("--strict-determinism")
        return self._run(args)

    def snapshot(
        self,
        scene_path: str | Path,
        timestamps: Sequence[float],
        output: str | Path,
        *,
        sheet: bool = True,
    ) -> Dict[str, Any]:
        t_arg = ",".join(f"{t:.3f}" for t in timestamps)
        args = ["snapshot", str(scene_path), "-t", t_arg, "-o", str(output), "--error-format", "json"]
        if sheet:
            args.append("--sheet")
        return self._run(args)

    def render(
        self,
        scene_path: str | Path,
        output: str | Path,
        *,
        draft: bool = False,
        final_quality: bool = False,
        crf: Optional[int] = None,
        preset: Optional[str] = None,
        composition: Optional[str] = None,
    ) -> Dict[str, Any]:
        args = ["render", str(scene_path), "-o", str(output), "--error-format", "json"]
        if draft:
            args.append("--draft")
        if final_quality:
            args.append("--final")
        if crf is not None:
            args += ["--crf", str(crf)]
        if preset is not None:
            args += ["--preset", preset]
        if composition is not None:
            args += ["--composition", composition]
        return self._run(args)

    def build(
        self,
        manifest_path: str | Path,
        output: str | Path,
        *,
        draft: bool = False,
        final_quality: bool = False,
        no_cache: bool = False,
        crf: Optional[int] = None,
        preset: Optional[str] = None,
        composition: Optional[str] = None,
    ) -> Dict[str, Any]:
        args = ["build", str(manifest_path), "-o", str(output), "--error-format", "json"]
        if draft:
            args.append("--draft")
        if final_quality:
            args.append("--final")
        if no_cache:
            args.append("--no-cache")
        if crf is not None:
            args += ["--crf", str(crf)]
        if preset is not None:
            args += ["--preset", preset]
        if composition is not None:
            args += ["--composition", composition]
        return self._run(args)

    def gate(
        self,
        scene_path: str | Path,
        *,
        allow_warnings: bool = True,
        strict_determinism: bool = False,
        frames: int = 3,
        timestamps: Optional[Sequence[float]] = None,
        save_snapshots: Optional[str | Path] = None,
        fix: bool = False,
    ) -> Dict[str, Any]:
        args = ["gate", str(scene_path), "--error-format", "json"]
        if allow_warnings:
            args.append("--allow-warnings")
        if strict_determinism:
            args.append("--strict-determinism")
        args += ["--frames", str(frames)]
        if timestamps is not None:
            if isinstance(timestamps, str):
                t_arg = timestamps
            else:
                t_arg = ",".join(str(t) for t in timestamps)
            args += ["--t", t_arg]
        if save_snapshots is not None:
            args += ["--save-snapshots", str(save_snapshots)]
        if fix:
            args.append("--fix")
        return self._run_json_status(args)

    def layout(
        self,
        scene_path: str | Path,
        *,
        timestamps: Optional[Sequence[float]] = None,
        t: Optional[Sequence[float]] = None,
        samples: Optional[int] = None,
        diagnose: bool = False,
        issues_only: bool = False,
        composition: Optional[str] = None,
    ) -> Dict[str, Any]:
        args = ["layout", str(scene_path), "--error-format", "json"]
        times = timestamps if timestamps is not None else t
        if times is not None:
            t_arg = times if isinstance(times, str) else ",".join(str(v) for v in times)
            args += ["--t", t_arg]
        if samples is not None:
            args += ["--samples", str(samples)]
        if diagnose or issues_only:
            args.append("--diagnose")
        if issues_only:
            args.append("--issues-only")
        if composition is not None:
            args += ["--composition", composition]
        return self._run_json_status(args)

    def qa(self, video_path: str | Path, *, json: bool = True) -> Dict[str, Any]:
        args = ["qa", str(video_path)]
        if json:
            args.append("--json")
        return self._run_json_status(args)
