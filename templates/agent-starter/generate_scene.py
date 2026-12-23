#!/usr/bin/env python3
"""Starter scene generator for new rustren projects.

Usage:
  python3 templates/agent-starter/generate_scene.py out/<project>
  python3 templates/agent-starter/generate_scene.py out/<project> --check --t 0.2,1.0
  python3 out/<project>/generate_scene.py [--check] [--draft]

The template copies itself + bundled Allo fonts into the project. Edit the
project's generate_scene.py and rerun it; do not hand-edit scene.json.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

SCRIPT_PATH = Path(__file__).resolve()
IS_TEMPLATE = SCRIPT_PATH.parent.name == "agent-starter" and SCRIPT_PATH.parent.parent.name == "templates"
FONT_NAMES = [
    "Allo-Regular.otf",
    "Allo-Medium.otf",
    "Allo-SemiBold.otf",
    "Allo-Bold.otf",
    "Allo-Black.otf",
]


def find_font_source(name):
    for base in [SCRIPT_PATH.parent, *SCRIPT_PATH.parents]:
        candidate = base / "assets" / "fonts" / "allo" / name
        if candidate.is_file():
            return candidate
    return None


def build_scene():
    return {
        "schema_version": "1.2",
        "canvas": {
            "width": 480,
            "height": 480,
            "fps": 30,
            "duration_secs": 2.0,
            "background": "#0B1220",
        },
        "fonts": [
            "assets/fonts/Allo-Regular.otf",
            "assets/fonts/Allo-Bold.otf",
        ],
        "audio": [],
        "layers": [
            {
                "type": "rect",
                "name": "background",
                "x": 0,
                "y": 0,
                "width": 480,
                "height": 480,
                "color": "#0B1220",
            },
            {
                "type": "rect",
                "name": "card",
                "x": 40,
                "y": 52,
                "width": 400,
                "height": 376,
                "radius": 30,
                "color": "#14213D",
                "animations": [
                    {
                        "property": "opacity",
                        "from": 0,
                        "to": 1,
                        "start_sec": 0.0,
                        "end_sec": 0.35,
                        "easing": "ease_out",
                    }
                ],
            },
            {
                "type": "rect",
                "name": "accent",
                "x": 80,
                "y": 150,
                "width": 96,
                "height": 12,
                "radius": 6,
                "color": "#2DD4BF",
                "animations": [
                    {
                        "property": "scale",
                        "from": 0,
                        "to": 1,
                        "start_sec": 0.1,
                        "end_sec": 0.5,
                        "easing": "ease_out",
                    }
                ],
            },
            {
                "type": "text",
                "name": "title",
                "x": 80,
                "y": 190,
                "content": "AGENT LOOP",
                "font_family": "Allo",
                "font_size": 46,
                "font_weight": "bold",
                "color": "#F8FAFC",
                "max_width": 340,
                "animations": [
                    {
                        "property": "opacity",
                        "from": 0,
                        "to": 1,
                        "start_sec": 0.2,
                        "end_sec": 0.7,
                        "easing": "ease_out",
                    },
                    {
                        "property": "y",
                        "from": 230,
                        "to": 190,
                        "start_sec": 0.2,
                        "end_sec": 0.7,
                        "easing": "ease_out",
                    },
                ],
            },
            {
                "type": "text",
                "name": "subtitle",
                "x": 80,
                "y": 280,
                "content": "quickstart template",
                "font_family": "Allo",
                "font_size": 28,
                "font_weight": "regular",
                "color": "#94A3B8",
                "max_width": 320,
                "animations": [
                    {
                        "property": "opacity",
                        "from": 0,
                        "to": 1,
                        "start_sec": 0.45,
                        "end_sec": 0.9,
                        "easing": "ease_out",
                    }
                ],
            },
        ],
    }


def _rustren_binary():
    return os.environ.get("RUSTREN_BIN", "rustren")


def _forward_result(proc):
    if proc.stdout:
        sys.stdout.write(proc.stdout)
        if not proc.stdout.endswith("\n"):
            sys.stdout.write("\n")
    if proc.stderr:
        sys.stderr.write(proc.stderr)


def run_check(target, scene_path, *, times=None, fix=False):
    preview_dir = target / "preview"
    if times is not None and preview_dir.is_dir():
        for stale in preview_dir.glob("frame_*.png"):
            stale.unlink(missing_ok=True)
    cmd = [
        _rustren_binary(),
        "gate",
        str(scene_path),
        "--allow-warnings",
        "--save-snapshots",
        str(preview_dir),
        "--error-format",
        "json",
    ]
    if times is not None:
        cmd += ["--t", times]
    if fix:
        cmd.append("--fix")
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    _forward_result(proc)
    return proc.returncode


def contact_sheet_fps(duration_secs):
    """FPS for a single 4x4 (16-tile) contact sheet that spans the full clip."""
    return 16.0 / max(float(duration_secs), 0.5)


def run_draft(target, scene_path):
    preview_dir = target / "preview"
    preview_dir.mkdir(parents=True, exist_ok=True)
    draft_path = preview_dir / "preview_draft.mp4"
    proc = subprocess.run(
        [_rustren_binary(), "render", str(scene_path), "-o", str(draft_path), "--draft"],
        capture_output=True,
        text=True,
        check=False,
    )
    _forward_result(proc)
    if proc.returncode != 0:
        return proc.returncode

    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        print("agent-starter: ffmpeg not found; skipped contact_sheet.png", file=sys.stderr)
        return 0
    sheet = preview_dir / "contact_sheet.png"
    scene = json.loads(scene_path.read_text(encoding="utf-8"))
    sheet_fps = contact_sheet_fps(scene["canvas"]["duration_secs"])
    sheet_proc = subprocess.run(
        [
            ffmpeg,
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            str(draft_path),
            "-vf",
            f"fps={sheet_fps:.6f},scale=240:-1,tile=4x4",
            "-frames:v",
            "1",
            str(sheet),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    if sheet_proc.stdout:
        sys.stdout.write(sheet_proc.stdout)
    if sheet_proc.stderr:
        sys.stderr.write(sheet_proc.stderr)
    if sheet_proc.returncode != 0:
        print(
            f"agent-starter: ffmpeg contact sheet failed (exit {sheet_proc.returncode})",
            file=sys.stderr,
        )
        return sheet_proc.returncode
    print(f"wrote {draft_path} and {sheet}", file=sys.stderr)
    qa_proc = subprocess.run(
        [_rustren_binary(), "qa", str(draft_path), "--json"],
        capture_output=True,
        text=True,
        check=False,
    )
    if qa_proc.returncode == 0 and qa_proc.stdout.strip().startswith("{"):
        try:
            qa = json.loads(qa_proc.stdout)
            blacks = len(qa.get("black_segments", []))
            freezes = len(qa.get("freeze_segments", []))
            codes = [i.get("code", "?") for i in qa.get("issues", [])]
            print(
                f"draft qa: verdict={qa.get('verdict')} black_segments={blacks} freeze_segments={freezes} issues={codes}",
                file=sys.stderr,
            )
        except json.JSONDecodeError:
            pass
    return 0


def main(argv):
    parser = argparse.ArgumentParser(
        description="Generate a starter rustren project scene, optionally gate-check or draft-preview it."
    )
    parser.add_argument(
        "target",
        nargs="?",
        help="Project output directory (default: out/agent-starter for the template, or the script directory)",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Run `rustren gate --allow-warnings --save-snapshots <target>/preview --error-format json` and print its JSON",
    )
    parser.add_argument(
        "--fix",
        action="store_true",
        help="With --check, opt in to safe auto-fixes (`gate --fix`) before validating",
    )
    parser.add_argument(
        "--t",
        dest="times",
        metavar="TIMES",
        help="With --check, explicit comma-separated gate timestamps (e.g. 0.2,1.0)",
    )
    parser.add_argument(
        "--draft",
        action="store_true",
        help="Render <target>/preview/preview_draft.mp4 (--draft) and contact_sheet.png via ffmpeg",
    )
    args = parser.parse_args(argv)
    if args.fix and not args.check:
        parser.error("--fix requires --check")
    if args.times is not None and not args.check:
        parser.error("--t requires --check")

    if args.target is not None:
        target = Path(args.target)
    elif IS_TEMPLATE:
        target = Path("out/agent-starter")
    else:
        target = SCRIPT_PATH.parent
    target = target.resolve()
    fonts_dir = target / "assets" / "fonts"
    fonts_dir.mkdir(parents=True, exist_ok=True)

    for name in FONT_NAMES:
        destination = fonts_dir / name
        if destination.is_file():
            continue
        source = find_font_source(name)
        if source is None:
            if name in ("Allo-Regular.otf", "Allo-Bold.otf"):
                raise FileNotFoundError(
                    f"bundled font not found: {name} (run from the rustren repo checkout)"
                )
            continue
        shutil.copy2(source, destination)

    target_generator = target / "generate_scene.py"
    if SCRIPT_PATH != target_generator:
        shutil.copy2(SCRIPT_PATH, target_generator)

    scene = build_scene()
    scene_path = target / "scene.json"
    scene_path.write_text(json.dumps(scene, indent=2) + "\n")
    wrote = f"wrote {scene_path} with {len(scene['layers'])} layers"
    if args.check:
        print(wrote, file=sys.stderr)
        code = run_check(target, scene_path, times=args.times, fix=args.fix)
        if code != 0:
            return code
    else:
        print(wrote)

    if args.draft:
        code = run_draft(target, scene_path)
        if code != 0:
            return code
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Exception as exc:
        print(f"agent-starter: error: {exc}", file=sys.stderr)
        sys.exit(1)
