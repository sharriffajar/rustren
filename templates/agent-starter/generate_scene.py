#!/usr/bin/env python3
"""Starter scene generator for new rustren projects.

Usage:
  python3 templates/agent-starter/generate_scene.py out/<project>
  python3 out/<project>/generate_scene.py

The template copies itself + bundled Allo fonts into the project. Edit the
project's generate_scene.py and rerun it; do not hand-edit scene.json.
"""
import json
import shutil
import sys
from pathlib import Path

SCRIPT_PATH = Path(__file__).resolve()
IS_TEMPLATE = SCRIPT_PATH.parent.name == "agent-starter" and SCRIPT_PATH.parent.parent.name == "templates"
FONT_NAMES = ["Allo-Regular.otf", "Allo-Bold.otf"]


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


def main(argv):
    if len(argv) > 2 or (len(argv) == 2 and argv[1] in {"-h", "--help"}):
        print("Usage: python3 templates/agent-starter/generate_scene.py out/<project>")
        return 0 if len(argv) == 2 and argv[1] in {"-h", "--help"} else 2

    if len(argv) == 2:
        target = Path(argv[1])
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
            raise FileNotFoundError(
                f"bundled font not found: {name} (run from the rustren repo checkout)"
            )
        shutil.copy2(source, destination)

    target_generator = target / "generate_scene.py"
    if SCRIPT_PATH != target_generator:
        shutil.copy2(SCRIPT_PATH, target_generator)

    scene = build_scene()
    (target / "scene.json").write_text(json.dumps(scene, indent=2) + "\n")
    print(f"wrote {target / 'scene.json'} with {len(scene['layers'])} layers")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except Exception as exc:
        print(f"agent-starter: error: {exc}", file=sys.stderr)
        sys.exit(1)
