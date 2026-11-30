#!/usr/bin/env python3
"""Zero-dependency unit tests for dark-story toolkit (rig_builder.py, subs_gen.py, qa_shot.py)."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
import wave
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS_DIR))

import qa_shot  # noqa: E402
import rig_builder  # noqa: E402
import subs_gen  # noqa: E402


class TestDarkStoryToolkit(unittest.TestCase):
    def test_local_act_over_60s_allowed_and_max_duration_enforced(self) -> None:
        act = {
            "canvas": {"width": 1920, "height": 1080, "fps": 30},
            "palette": "amber",
            "shots": [
                {"id": "s1", "duration_secs": 40.0, "transition": "cut"},
                {"id": "s2", "duration_secs": 35.0, "transition": "cut"},
            ],
        }
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "act_long"
            scene_path, scene_doc = rig_builder.compile_act(act, out)
            self.assertTrue(scene_path.is_file())
            self.assertAlmostEqual(scene_doc["canvas"]["duration_secs"], 75.0, places=2)
            manifest = json.loads((out / "shot_windows.json").read_text(encoding="utf-8"))
            self.assertTrue(manifest["local_only_over_60s"])
            self.assertEqual(len(manifest["shot_windows"]), 2)

            with self.assertRaises(ValueError):
                rig_builder.compile_act(act, Path(tmp) / "act_vps", max_duration=60.0)

    def test_ground_y_maps_to_exact_hip_y_with_foot_height(self) -> None:
        act = {
            "canvas": {"width": 1920, "height": 1080, "fps": 30},
            "palette": "amber",
            "characters": [{"id": "hero", "style": "silhouette"}],
            "shots": [
                {
                    "id": "s1",
                    "duration_secs": 2.0,
                    "characters": [
                        {
                            "id": "hero",
                            "scale": 1.0,
                            "idle_breathe": False,
                            "keyframes": [{"t": 0.0, "x": 500, "ground_y": 900, "pose": "idle"}],
                        }
                    ],
                }
            ],
        }
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "act_ground"
            rig_builder.compile_act(act, out)
            rig = json.loads((out / "assets" / "s1_rig.json").read_text(encoding="utf-8"))
            root = next(layer for layer in rig["layers"] if layer["nm"] == "hero_root")
            pos = root["ks"]["p"]["k"]
            # Default upper_leg(82) + lower_leg(80) + foot_height(9) = 171 -> hip_y = 900 - 171 = 729
            self.assertAlmostEqual(pos[1], 729.0, places=1)

    def test_crossfade_shot_windows_manifest_exposes_shift(self) -> None:
        act = {
            "canvas": {"width": 1920, "height": 1080, "fps": 30},
            "shots": [
                {"id": "s1", "duration_secs": 5.0, "transition": "cut"},
                {"id": "s2", "duration_secs": 5.0, "transition": "crossfade", "crossfade_secs": 0.5},
            ],
        }
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "act_cf"
            rig_builder.compile_act(act, out)
            manifest = json.loads((out / "shot_windows.json").read_text(encoding="utf-8"))
            self.assertAlmostEqual(manifest["total_duration_secs"], 9.5, places=2)
            self.assertAlmostEqual(manifest["shot_windows"][1]["start_sec"], 4.5, places=2)
            self.assertAlmostEqual(manifest["shot_windows"][1]["fade_in_sec"], 0.5, places=2)

    def test_qa_shot_audio_sample_rate_check_stdlib_wave(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            for name, sr in (("a44.wav", 44100), ("a48.wav", 48000)):
                with wave.open(str(tmp_dir / name), "wb") as wf:
                    wf.setnchannels(1)
                    wf.setsampwidth(2)
                    wf.setframerate(sr)
                    wf.writeframes(b"\x00\x00" * 100)
            scene = {"audio": [{"src": "a44.wav"}, {"src": "a48.wav"}]}
            advisories = qa_shot.check_audio_sample_rates(scene, tmp_dir)
            self.assertTrue(any("44100Hz" in a for a in advisories))
            self.assertTrue(any("mismatched" in a for a in advisories))

    def test_subs_gen_rejects_overlap(self) -> None:
        subs = {
            "cues": [
                {"start": 0.0, "end": 3.0, "text": "Satu"},
                {"start": 2.5, "end": 5.0, "text": "Dua"},
            ]
        }
        _, errs = subs_gen.validate_and_build_subtitles(subs, 1920, 1080, 10.0)
        self.assertTrue(any("overlaps" in e for e in errs))


if __name__ == "__main__":
    unittest.main()
