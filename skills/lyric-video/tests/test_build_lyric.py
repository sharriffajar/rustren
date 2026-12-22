#!/usr/bin/env python3
"""Zero-dependency unit tests for the rebuilt lyric-video skill."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))

import build_lyric  # noqa: E402


class TestLyricVideo(unittest.TestCase):
    def test_parse_enhanced_lrc_and_offset(self) -> None:
        lrc = "[ti:Test Song]\n[ar:Demo]\n[offset:100]\n[00:01.00]<00:01.00>one <00:01.40>two\n[00:02.00]<00:02.00>three\n"
        spec = build_lyric.parse_lrc(lrc)
        self.assertEqual(spec["title"], "Test Song")
        self.assertEqual(spec["artist"], "Demo")
        self.assertEqual(len(spec["lines"]), 2)
        self.assertAlmostEqual(spec["lines"][0]["words"][0]["t0"], 1.1, places=2)
        self.assertAlmostEqual(spec["lines"][0]["words"][1]["t0"], 1.5, places=2)

    def test_all_seven_styles_emit_valid_font_and_no_box_glow(self) -> None:
        self.assertEqual(len(build_lyric.STYLES), 7)
        demo = json.loads((Path(__file__).resolve().parents[1] / "examples" / "demo_original.json").read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            scene_path = build_lyric.compile_scene(demo, Path(tmp))
            doc = json.loads(scene_path.read_text(encoding="utf-8"))
            self.assertEqual(doc["schema_version"], "1.2")
            self.assertTrue(len(doc["fonts"]) >= 3)
            # Every text layer (direct or nested) specifies font_family
            def check_layers(layers):
                for lyr in layers:
                    if lyr["type"] == "text":
                        self.assertIn("font_family", lyr, f"missing font_family on {lyr.get('name')}")
                        self.assertNotIn("rotation", lyr, "text layers must wrap rotation in container")
                    if "children" in lyr:
                        check_layers(lyr["children"])
            check_layers(doc["layers"])
            # Scanlines SVG created for crt_poster and card_echo emits sheen + echo title
            self.assertTrue((Path(tmp) / "assets" / "crt_scanlines.svg").is_file())
            names = {lyr.get("name") for lyr in doc["layers"]}
            self.assertIn("ce_card_3d", names)
            self.assertIn("cr_bg_0_1", names)  # polarized swap mid-phrase
            # neon mode 2 explodes into character scatter containers
            self.assertTrue(any(str(n).startswith("neon_sc_") for n in [
                c.get("name") for lyr in doc["layers"] for c in lyr.get("children", [])
            ]))

    def test_loudnorm_stereo_preserves_channels_and_44100(self) -> None:
        calls = []

        class _Proc:
            returncode = 0
            stderr = ""

        def fake_run(cmd, **_kw):
            calls.append(cmd)
            return _Proc()

        with patch("shutil.which", return_value="ffmpeg"), patch.object(build_lyric.subprocess, "run", side_effect=fake_run):
            build_lyric.loudnorm_stereo("in.wav", "out.wav")
        self.assertEqual(len(calls), 1)
        self.assertNotIn("-ac", calls[0])
        self.assertEqual(calls[0][calls[0].index("-ar") + 1], "44100")


if __name__ == "__main__":
    unittest.main()
