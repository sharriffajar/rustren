#!/usr/bin/env python3
"""Unit tests for probe.py (pure parsers + one synthetic end-to-end run)."""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS_DIR))

import probe  # noqa: E402

SCDET_FIXTURE = """\
frame:0    pts:0       pts_time:0
lavfi.scd.mafd=0.000
lavfi.scd.score=0.000
frame:1    pts:512     pts_time:0.0416667
lavfi.scd.mafd=0.914
lavfi.scd.score=0.914
frame:2    pts:1024    pts_time:0.0833333
lavfi.scd.mafd=1.562
lavfi.scd.score=1.562
"""


class ParseScdet(unittest.TestCase):
    def test_pairs_time_with_score(self):
        self.assertEqual(
            probe.parse_scdet(SCDET_FIXTURE),
            [(0.0, 0.0), (0.0416667, 0.914), (0.0833333, 1.562)],
        )

    def test_empty(self):
        self.assertEqual(probe.parse_scdet(""), [])


class CutDetection(unittest.TestCase):
    def test_strong_cut(self):
        series = [(0.0, 0.0), (0.5, 0.2), (1.0, 15.0), (1.5, 0.1)]
        self.assertEqual(probe.cuts_from_series(series), [1.0])

    def test_weak_colour_cut_survives_when_it_stands_out(self):
        # scdet is luma-only: red -> blue scores just above zero.
        series = [(0.0, 0.0), (0.5, 0.0), (1.0, 1.562), (1.5, 0.0)]
        self.assertEqual(probe.cuts_from_series(series), [1.0])

    def test_constant_motion_is_not_a_cut(self):
        series = [(i * 0.1, 4.0) for i in range(1, 20)]
        self.assertEqual(probe.cuts_from_series(series), [])

    def test_min_gap_keeps_one_of_two_neighbours(self):
        series = [(0.0, 0.0), (1.0, 20.0), (1.1, 20.0), (1.6, 0.0)]
        self.assertEqual(probe.cuts_from_series(series), [1.0])

    def test_zero_is_not_a_cut(self):
        self.assertEqual(probe.cuts_from_series([(0.0, 50.0)]), [])

    def test_empty(self):
        self.assertEqual(probe.cuts_from_series([]), [])

    def test_fast_bisect_matches_naive_oracle_on_300_frames(self):
        import random
        rng = random.Random(1337)
        series = [
            (round(i / 24.0, 4), 18.0 if i in (40, 140) else (2.4 if i == 90 else rng.uniform(0.0, 0.8)))
            for i in range(300)
        ]

        def naive(seq, threshold=probe.SCDET_THRESHOLD, min_gap=probe.MIN_CUT_GAP,
                  floor=1.0, window=0.5, factor=2.5):
            cuts, last = [], -1e9
            for t, score in seq:
                if t <= 0.0 or score < floor or t - last < min_gap:
                    continue
                if score < threshold:
                    local = sorted(s for tt, s in seq if 0.10 < abs(tt - t) <= window)
                    bg = local[len(local) // 2] if local else 0.0
                    if score < max(floor, bg * factor):
                        continue
                cuts.append(round(t, 3))
                last = t
            return cuts

        self.assertEqual(probe.cuts_from_series(series), naive(series))


class Windows(unittest.TestCase):
    def test_shot_windows(self):
        self.assertEqual(
            probe.shot_windows([2.0, 4.0], 6.0),
            [(0.0, 2.0), (2.0, 4.0), (4.0, 6.0)],
        )

    def test_shot_windows_zero_duration_falls_back(self):
        self.assertEqual(probe.shot_windows([], 0.0), [(0.0, 0.0)])

    def test_shot_windows_sanitizes_unsorted_duplicate_and_oob_cuts(self):
        self.assertEqual(
            probe.shot_windows([4.0, -1.0, 2.0, 2.0, 9.0, 6.0], 6.0),
            [(0.0, 2.0), (2.0, 4.0), (4.0, 6.0)],
        )

    def test_sample_times_are_sorted_and_capped(self):
        times = probe.pick_sample_times([2.0, 4.0], 6.0, 0.5, cap=12)
        self.assertEqual(len(times), 12)
        self.assertEqual(times, sorted(times))
        self.assertEqual(times, sorted(set(times)))
        self.assertTrue(all(t < 6.0 for t in times))

    def test_sample_times_prioritise_cuts(self):
        times = probe.pick_sample_times([2.0, 4.0], 6.0, 0.5, cap=3)
        self.assertEqual(times, [0.0, 2.0, 4.0])

    def test_sampled_shots_drops_empty_windows(self):
        windows = [(0.0, 2.0), (2.0, 4.0), (4.0, 6.0)]
        self.assertEqual(
            probe.sampled_shots(windows, [0.5, 1.5]), [(0.0, 2.0)]
        )

    def test_sampled_shots_never_empty(self):
        self.assertEqual(
            probe.sampled_shots([(0.0, 1.0)], [1.5]), [(0.0, 1.0)]
        )

    def test_derive_interval_follows_cadence(self):
        self.assertEqual(probe.derive_interval([2.0, 4.0], 6.0), 1.0)
        self.assertEqual(probe.derive_interval([], 6.0), 0.5)
        self.assertEqual(probe.derive_interval([10.0], 40.0), 2.0)
        self.assertEqual(probe.derive_interval([0.2], 0.4), 0.5)


class Motion(unittest.TestCase):
    def test_excludes_the_cut_frame_at_the_window_start(self):
        series = [(1.0, 50.0), (1.1, 2.0), (1.2, 4.0)]
        self.assertEqual(
            probe.motion_for_window(series, 1.0, 1.3),
            {"mean_change": 3.0, "peak_change": 4.0, "samples": 2},
        )

    def test_zero_when_no_samples(self):
        self.assertEqual(
            probe.motion_for_window([], 0.0, 1.0),
            {"mean_change": 0.0, "peak_change": 0.0, "samples": 0},
        )


class Palette(unittest.TestCase):
    def test_dominant_and_accent_roles(self):
        buf = bytes([255, 0, 0]) * 100 + bytes([0, 0, 255]) * 20
        cols = probe.palette_from_rgb(buf)
        self.assertEqual(cols[0]["hex"], "#F80000")
        self.assertEqual(cols[0]["role"], "bg")
        self.assertEqual(cols[1]["hex"], "#0000F8")
        self.assertEqual(cols[1]["role"], "accent")
        self.assertAlmostEqual(cols[0]["share"], 0.833, places=2)

    def test_top_n(self):
        buf = bytes([255, 0, 0]) * 10 + bytes([0, 255, 0]) * 5
        self.assertEqual(len(probe.palette_from_rgb(buf, top=1)), 1)

    def test_text_led_palette_roles_small_shares(self):
        buf = (
            bytes([8, 24, 16]) * 1000
            + bytes([240, 232, 216]) * 15
            + bytes([216, 160, 32]) * 10
        )
        cols = probe.palette_from_rgb(buf)
        by_hex = {c["hex"]: c["role"] for c in cols}
        self.assertEqual(by_hex["#F0E8D8"], "ink")
        self.assertEqual(by_hex["#D8A020"], "accent")

    def test_tiny_speck_is_neutral_not_accent(self):
        buf = bytes([8, 24, 16]) * 10000 + bytes([216, 160, 32])
        cols = probe.palette_from_rgb(buf)
        self.assertEqual([c["role"] for c in cols], ["bg", "neutral"])

    def test_empty(self):
        self.assertEqual(probe.palette_from_rgb(b""), [])

    def test_truncated_subpixel_buffer_and_zero_top_are_safe(self):
        self.assertEqual(probe.palette_from_rgb(b"\xff"), [])
        self.assertEqual(probe.palette_from_rgb(b"\xff\xff"), [])
        self.assertEqual(probe.palette_from_rgb(b"\xff\x00\x00", top=0), [])


class Beats(unittest.TestCase):
    def test_bpm_from_even_gaps(self):
        self.assertEqual(probe.bpm_from_times([0.5, 1.0, 1.5, 2.0]), 120.0)

    def test_bpm_needs_two(self):
        self.assertIsNone(probe.bpm_from_times([1.0]))
        self.assertIsNone(probe.bpm_from_times([]))


@unittest.skipUnless(shutil.which("ffmpeg"), "ffmpeg not on PATH")
class EndToEnd(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.dir = Path(cls.tmp.name)
        cls.clip = cls.dir / "three_shots.mp4"
        subprocess.run(
            [
                "ffmpeg", "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "color=c=black:s=320x180:r=12:d=1",
                "-f", "lavfi", "-i", "color=c=white:s=320x180:r=12:d=1",
                "-f", "lavfi", "-i", "color=c=black:s=320x180:r=12:d=1",
                "-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
                "-map", "[v]", "-c:v", "libx264", "-pix_fmt", "yuv420p",
                str(cls.clip), "-y",
            ],
            check=True,
        )

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_probe_contract(self):
        out = self.dir / "out"
        res = subprocess.run(
            [sys.executable, str(SCRIPTS_DIR / "probe.py"), str(self.clip),
             "--out", str(out), "--force"],
            capture_output=True, text=True,
        )
        self.assertEqual(res.returncode, 0, res.stderr)

        data = json.loads((out / "probe.json").read_text())
        self.assertEqual(data["probe_version"], 1)
        self.assertEqual(data["input"]["kind"], "video")
        self.assertEqual(len(data["cuts"]), 2)
        self.assertEqual(data["cuts"], [1.0, 2.0])
        self.assertEqual(len(data["sheets"]), 1)
        self.assertEqual(len(data["heroes"]), 3)
        self.assertIn("null_reason", data["beats"])
        self.assertLess(len((out / "probe.json").read_text()), 20000)

        index = json.loads((out / "frames" / "index.json").read_text())
        self.assertLessEqual(len(index), 24)
        self.assertEqual(index[0]["t_sec"], 0.0)
        self.assertEqual(index[0]["role"], "start")

    def test_relative_paths_work(self):
        out = self.dir / "rel"
        res = subprocess.run(
            [sys.executable, str(SCRIPTS_DIR / "probe.py"), "three_shots.mp4",
             "--out", "rel", "--force", "--no-audio"],
            cwd=str(self.dir), capture_output=True, text=True,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        data = json.loads((out / "probe.json").read_text())
        self.assertTrue(Path(data["input"]["path"]).is_absolute())

    def test_unsupported_input_exits_2(self):
        bogus = self.dir / "note.txt"
        bogus.write_text("hello")
        res = subprocess.run(
            [sys.executable, str(SCRIPTS_DIR / "probe.py"), str(bogus),
             "--out", str(self.dir / "out2")],
            capture_output=True, text=True,
        )
        self.assertEqual(res.returncode, 2)
        self.assertIn("unsupported input", res.stderr)

    def test_refuses_different_input_without_force(self):
        out = self.dir / "reuse"
        first = subprocess.run(
            [sys.executable, str(SCRIPTS_DIR / "probe.py"), str(self.clip),
             "--out", str(out), "--force"],
            capture_output=True, text=True,
        )
        self.assertEqual(first.returncode, 0, first.stderr)
        other = self.dir / "still.png"
        subprocess.run(
            ["ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "lavfi",
             "-i", "color=c=red:s=320x180:d=1", "-frames:v", "1", str(other), "-y"],
            check=True,
        )
        second = subprocess.run(
            [sys.executable, str(SCRIPTS_DIR / "probe.py"), str(other),
             "--out", str(out)],
            capture_output=True, text=True,
        )
        self.assertEqual(second.returncode, 2)
        self.assertIn("different input", second.stderr)


if __name__ == "__main__":
    unittest.main()
