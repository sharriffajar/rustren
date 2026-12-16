#!/usr/bin/env python3
"""Zero-dependency unit tests for the lyric-video toolkit (lrc_import.py, envelope.py)
plus the shared lyric layout helpers in caption-clips/build.py."""

from __future__ import annotations

import array
import io
import json
import math
import sys
import tempfile
import unittest
import wave
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "lyric-video" / "scripts"))
sys.path.insert(0, str(ROOT / "caption-clips" / "scripts"))

import build  # noqa: E402
import envelope  # noqa: E402
import lrc_import  # noqa: E402
import tap_lrc  # noqa: E402


def write_lrc(text: str) -> str:
    tmp = tempfile.NamedTemporaryFile("w", suffix=".lrc", delete=False, encoding="utf-8")
    tmp.write(text)
    tmp.close()
    return tmp.name


def write_wav(path: str, seconds: float, rate: int = 48000) -> None:
    """Half silence, half 1 kHz sine at full scale."""
    n = int(seconds * rate)
    samples = array.array("h")
    amp = 32000
    for i in range(n):
        t = i / rate
        v = 0 if t < seconds / 2 else int(amp * math.sin(2 * math.pi * 1000 * t))
        samples.append(v)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(samples.tobytes())


class TestLrcImport(unittest.TestCase):
    def test_enhanced_lrc_keeps_per_word_timing(self) -> None:
        path = write_lrc("[00:01.00]<00:01.00>one <00:01.50>two <00:02.00>three\n")
        events, meta = lrc_import.parse(path)
        lines, words, flags = lrc_import.build_words(events, 10.0, spread=False)
        self.assertEqual([w["t0"] for w in words], [1.0, 1.5, 2.0])
        self.assertEqual(len(lines), 1)
        self.assertEqual(lines[0]["words"], [0, 1, 2])
        self.assertFalse([f for f in flags if f["kind"] in ("needs_spread", "estimated_timing")])

    def test_plain_lrc_needs_spread_flag(self) -> None:
        path = write_lrc("[00:01.00]just a plain line\n")
        events, _ = lrc_import.parse(path)
        lines, words, flags = lrc_import.build_words(events, 10.0, spread=False)
        self.assertEqual(lines, [])
        self.assertEqual([w for w in words], [])
        self.assertEqual(flags[0]["kind"], "needs_spread")

    def test_plain_lrc_spread_is_flagged_and_contiguous(self) -> None:
        path = write_lrc("[00:01.00]four words here now\n[00:05.00]next line\n")
        events, _ = lrc_import.parse(path)
        lines, words, flags = lrc_import.build_words(events, 10.0, spread=True)
        self.assertIn("estimated_timing", {f["kind"] for f in flags})
        self.assertEqual(len(words), 6)
        for a, b in zip(words, words[1:]):
            self.assertLessEqual(a["t1"], b["t0"] + 1e-6)
        first_line = words[:4]
        self.assertLessEqual(first_line[-1]["t1"], 5.0 + 1e-6)

    def test_offset_and_multiple_stamps(self) -> None:
        path = write_lrc("[offset:-500]\n[00:02.00][00:09.00]chorus\n")
        events, meta = lrc_import.parse(path)
        self.assertEqual(meta["offset"], "-500")
        self.assertEqual([e["t0"] for e in events], [1.5, 8.5])
        self.assertEqual(len(events), 2)


    def test_partial_tags_are_interpolated_and_flagged(self) -> None:
        path = write_lrc("[00:01.00]<00:01.00>one two <00:03.00>three\n")
        events, _ = lrc_import.parse(path)
        _lines, words, flags = lrc_import.build_words(events, 5.0, spread=False)
        self.assertEqual([w["t0"] for w in words], [1.0, 2.0, 3.0])
        self.assertIn("partial_tags", {f["kind"] for f in flags})
        for a, b in zip(words, words[1:]):
            self.assertLessEqual(a["t1"], b["t0"] + 1e-6)

    def test_spread_close_lines_do_not_overlap(self) -> None:
        path = write_lrc("[00:01.00]one two three four\n[00:01.20]five six\n")
        events, _ = lrc_import.parse(path)
        _lines, words, _flags = lrc_import.build_words(events, 10.0, spread=True)
        self.assertEqual(len(words), 6)
        for a, b in zip(words, words[1:]):
            self.assertLessEqual(a["t1"], b["t0"] + 1e-6)
        self.assertLessEqual(words[3]["t1"], 1.2 + 1e-6)

    def test_repeated_stamp_rebases_word_tags(self) -> None:
        path = write_lrc("[00:10.00][00:55.00]<00:10.00>cho <00:10.50>rus\n")
        events, _ = lrc_import.parse(path)
        self.assertEqual([e["t0"] for e in events], [10.0, 55.0])
        _lines, words, _flags = lrc_import.build_words(events, 60.0, spread=False)
        self.assertEqual([w["t0"] for w in words], [10.0, 10.5, 55.0, 55.5])

    def test_negative_offset_keeps_words_apart(self) -> None:
        path = write_lrc("[offset:-2000]\n[00:01.00]<00:01.00>one <00:01.20>two\n")
        events, _ = lrc_import.parse(path)
        _lines, words, _flags = lrc_import.build_words(events, 10.0, spread=False)
        self.assertEqual(len(words), 2)
        self.assertLess(words[0]["t0"], words[1]["t0"])
        self.assertGreaterEqual(words[0]["t0"], 0.0)

    def test_non_monotonic_token_tags_are_ordered(self) -> None:
        path = write_lrc("[00:01.00]<00:02.00>a <00:01.00>b\n")
        events, _ = lrc_import.parse(path)
        _lines, words, _flags = lrc_import.build_words(events, 10.0, spread=False)
        self.assertLessEqual(words[0]["t0"], words[1]["t0"])
        self.assertGreater(words[0]["t1"], words[0]["t0"])


class TestEnvelope(unittest.TestCase):
    def test_rms_follows_energy_and_normalises_to_unit_range(self) -> None:
        tmp = tempfile.NamedTemporaryFile(suffix=".wav", delete=False)
        tmp.close()
        write_wav(tmp.name, 2.0)
        samples, rate = envelope.read_mono(tmp.name)
        vals = envelope.smooth(envelope.rms_envelope(samples, rate, 15.0))
        self.assertEqual(len(vals), 30)
        lo = min(vals)
        norm, hi, floor = envelope.normalise(vals)
        self.assertLess(lo, 0.01)
        self.assertAlmostEqual(max(norm), 1.0, places=6)
        self.assertLess(floor, hi)
        self.assertEqual(min(norm), 0.0)

    def test_empty_audio_is_safe(self) -> None:
        tmp = tempfile.NamedTemporaryFile(suffix=".wav", delete=False)
        tmp.close()
        write_wav(tmp.name, 0.0)
        samples, rate = envelope.read_mono(tmp.name)
        vals = envelope.smooth(envelope.rms_envelope(samples, rate, 15.0))
        self.assertEqual(vals, [])
        self.assertEqual(envelope.normalise(vals), ([], 0.0, 0.0))

    def test_normalise_empty_input(self) -> None:
        self.assertEqual(envelope.normalise([]), ([], 0.0, 0.0))

    def test_read_mono_supports_24bit_stereo_and_matches_rms_oracle(self) -> None:
        rate = 8000
        frames = 8000
        buf = bytearray()
        for i in range(frames):
            v = 0 if i < frames // 2 else int(0.8 * 8388607 * math.sin(2 * math.pi * 440 * i / rate))
            b = v.to_bytes(3, "little", signed=True)
            buf.extend(b)
            buf.extend(b)
        tmp = tempfile.NamedTemporaryFile(suffix=".wav", delete=False)
        tmp.close()
        with wave.open(tmp.name, "wb") as w:
            w.setnchannels(2)
            w.setsampwidth(3)
            w.setframerate(rate)
            w.writeframes(bytes(buf))
        samples, r = envelope.read_mono(tmp.name)
        self.assertEqual(r, rate)
        self.assertEqual(len(samples), frames)
        vals = envelope.rms_envelope(samples, r, 10.0)
        self.assertEqual(len(vals), 10)
        self.assertLess(vals[1], 0.01)
        self.assertGreater(vals[7], 0.5)
        # Verify exact parity with pure-float RMS within 1 LSB (1/32768)
        hop = rate // 10
        chunk = samples[7 * hop : 8 * hop]
        ref = math.sqrt(sum(x * x for x in chunk) / len(chunk)) / 32768.0
        self.assertAlmostEqual(vals[7], ref, delta=1e-4)

    def test_rms_envelope_and_normalise_invariants(self) -> None:
        with self.assertRaises(ValueError):
            envelope.rms_envelope(array.array("h", [100]), 0, 15.0)
        with self.assertRaises(ValueError):
            envelope.rms_envelope(array.array("h", [100]), 8000, 0.0)
        norm, hi, lo = envelope.normalise([float("nan"), 0.2, float("inf"), 0.8], pct=0.1, floor_pct=0.9)
        self.assertTrue(all(0.0 <= v <= 1.0 and math.isfinite(v) for v in norm))
        self.assertLessEqual(lo, hi)


class TestLyricLayout(unittest.TestCase):
    RATIOS = {"alpha": 300.0, "beta": 250.0, "gamma": 280.0, "delta": 200.0}

    def card(self, *texts: str) -> dict:
        return {"words": [{"text": t} for t in texts], "t0": 0.0, "t1": 1.0}

    def test_short_line_stays_on_one_row(self) -> None:
        rows, fs = build.layout_rows(self.card("alpha", "beta"), self.RATIOS, 112, 52, 920)
        self.assertEqual(len(rows), 1)
        self.assertEqual(fs, 112)

    def test_long_line_shrinks_before_wrapping(self) -> None:
        rows, fs = build.layout_rows(self.card("alpha", "beta", "gamma", "delta"),
                                     self.RATIOS, 112, 52, 920)
        self.assertEqual(len(rows), 1)
        self.assertLess(fs, 112)
        self.assertGreaterEqual(fs, 52)

    def test_long_line_balances_into_two_rows_when_floor_forbids_shrinking(self) -> None:
        rows, fs = build.layout_rows(self.card("alpha", "beta", "gamma", "delta"),
                                     self.RATIOS, 112, 100, 920)
        self.assertEqual(len(rows), 2)
        self.assertGreaterEqual(fs, 100)
        flat = [w["text"] for row in rows for w in row]
        self.assertEqual(flat, ["alpha", "beta", "gamma", "delta"])

    def test_rows_split_at_word_boundaries_only(self) -> None:
        rows, _ = build.layout_rows(self.card("alpha", "beta", "gamma"), self.RATIOS, 112, 130, 920)
        for row in rows:
            for w in row:
                self.assertIn(w["text"], self.RATIOS)

    def test_lyric_style_keeps_whole_line_in_one_card(self) -> None:
        words = [{"t0": i * 0.4, "t1": i * 0.4 + 0.35, "text": t, "conf": 1.0}
                 for i, t in enumerate(["alpha", "beta", "gamma", "delta"])]
        lines = [{"i": 0, "t0": 0.0, "t1": 1.55,
                  "text": "alpha beta gamma delta", "words": [0, 1, 2, 3]}]
        cards, skipped = build.group_cards(lines, words, keep_noise=False,
                                          max_words=999, pause_break=999.0,
                                          min_card=0.2, max_em=60.0)
        self.assertEqual(len(cards), 1)
        self.assertEqual(len(cards[0]["words"]), 4)
        self.assertEqual(skipped, 0)


    def test_three_row_split_is_balanced(self) -> None:
        ratios = {"a": 300.0, "b": 300.0, "c": 300.0, "d": 800.0, "e": 800.0}
        card = {"words": [{"text": t} for t in "abcde"], "t0": 0.0, "t1": 1.0}
        rows, _fs = build.layout_rows(card, ratios, 112, 100, 920)
        self.assertEqual([len(r) for r in rows], [2, 2, 1])

    def test_lyric_does_not_merge_two_short_lines(self) -> None:
        words = [{"t0": 1.0, "t1": 1.15, "text": "Oh", "conf": 1.0, "line": 0},
                 {"t0": 1.2, "t1": 1.35, "text": "yeah", "conf": 1.0, "line": 1}]
        lines = [{"i": 0, "t0": 1.0, "t1": 1.15, "text": "Oh", "words": [0]},
                 {"i": 1, "t0": 1.2, "t1": 1.35, "text": "yeah", "words": [1]}]
        cards, _skipped = build.group_cards(lines, words, keep_noise=False,
                                           max_words=999, pause_break=999.0,
                                           min_card=0.2, max_em=60.0)
        self.assertEqual(len(cards), 2)


class TestPulseAndScene(unittest.TestCase):
    def write_env(self, doc) -> str:
        tmp = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8")
        json.dump(doc, tmp)
        tmp.close()
        return tmp.name

    def test_pulse_rejects_keyframe_array(self) -> None:
        path = self.write_env([{"time": 0.0, "value": 1.0}])
        self.assertIsNone(build.pulse_layer(path, 740, 520, "#FFFFFF"))

    def test_pulse_rejects_frame_without_v(self) -> None:
        path = self.write_env({"frames": [{"t": 0.0}]})
        self.assertIsNone(build.pulse_layer(path, 740, 520, "#FFFFFF"))

    def test_pulse_rejects_non_numeric_frames(self) -> None:
        path = self.write_env({"frames": [{"t": "x", "v": 1.0}]})
        self.assertIsNone(build.pulse_layer(path, 740, 520, "#FFFFFF"))

    def test_pulse_maps_frames_to_animations(self) -> None:
        path = self.write_env({"frames": [{"t": 0.0, "v": 0.0}, {"t": 1.0, "v": 1.0}]})
        layer = build.pulse_layer(path, 740, 520, "#FFFFFF")
        self.assertIsNotNone(layer)
        self.assertEqual(layer["animations"][0]["keyframes"][1]["value"], 1.08)

    def test_credit_sits_below_the_caption_band(self) -> None:
        scene = build.emit_scene([], {}, video=None, audio=None, font=None, family="",
                                 accent="#FFFFFF", duration=10.0, style="lyric",
                                 credit="Music: test")
        credit = next(l for l in scene["layers"] if l["name"] == "credit")
        self.assertGreater(credit["y"], 740 + 520)

    def test_bad_gradient_raises(self) -> None:
        with self.assertRaises(ValueError):
            build.emit_scene([], {}, video=None, audio=None, font=None, family="",
                             accent="#FFFFFF", duration=10.0, style="lyric",
                             bg_gradient="#000000")


class TestTapLrc(unittest.TestCase):
    LINES = ["one two", "three four"]

    def test_word_mode_stamps_flatten_in_order(self) -> None:
        s = tap_lrc.TapSession(self.LINES, mode="word")
        self.assertEqual(len(s.items), 4)
        for t in (1.0, 1.5, 2.0):
            self.assertTrue(s.press(t))
        self.assertEqual(s.progress(), (3, 4))
        self.assertFalse(s.done)
        s.press(2.5)
        self.assertTrue(s.done)
        self.assertFalse(s.press(3.0), "no stamps past the end")
        lrc = s.to_lrc()
        self.assertIn("[00:01.00]", lrc)
        self.assertIn("<00:02.00>three", lrc)

    def test_undo_and_shift(self) -> None:
        s = tap_lrc.TapSession(self.LINES, mode="line")
        s.press(1.0)
        s.press(2.0)
        self.assertTrue(s.undo())
        self.assertEqual(s.progress(), (1, 2))
        s.shift(-0.2)
        self.assertAlmostEqual(s.stamps[0], 0.8, places=3)
        self.assertTrue(s.undo())
        self.assertFalse(s.undo())

    def test_missing_stamps_are_interpolated_monotonically(self) -> None:
        s = tap_lrc.TapSession(["a b c"], mode="word")
        s.press(1.0)          # a
        s.press(1.9)          # b
        # c left unstamped
        doc = s.to_lrc()
        import re as _re
        found = [float(m[0]) * 60 + float(m[1]) for m in
                 _re.findall(r"<(\d{2}):(\d{2}\.\d{2})>", doc)]
        self.assertEqual(len(found), 3)
        self.assertEqual(found, sorted(found))
        self.assertGreater(found[2], found[1])

    def test_multiple_missing_stamps_get_distinct_times(self) -> None:
        s = tap_lrc.TapSession(["a b c d e"], mode="word")
        s.stamps[0] = 1.0
        s.stamps[4] = 5.0
        doc = s.to_lrc()
        import re as _re
        found = [float(m[0]) * 60 + float(m[1]) for m in
                 _re.findall(r"<(\d{2}):(\d{2}\.\d{2})>", doc)]
        self.assertEqual(len(found), 5)
        self.assertEqual(len(set(found)), 5)
        self.assertEqual(found, sorted(found))
        self.assertAlmostEqual(found[2], 3.0, places=2)

    def test_line_start_never_precedes_previous_line_words(self) -> None:
        s = tap_lrc.TapSession(["one two", "three four"], mode="word")
        s.press(1.0)
        s.press(1.4)
        doc = s.to_lrc()
        import re as _re
        starts = [float(m[0]) * 60 + float(m[1]) for m in
                  _re.findall(r"^\[(\d{2}):(\d{2}\.\d{2})\]", doc, _re.M)]
        self.assertEqual(len(starts), 2)
        self.assertGreater(starts[1], 1.4)

    def test_unstamped_line_leaves_room_for_the_next(self) -> None:
        s = tap_lrc.TapSession(["a b", "c d", "e f"], mode="word")
        s.press(1.0)
        doc = s.to_lrc()
        import re as _re
        starts = [float(m[0]) * 60 + float(m[1]) for m in
                  _re.findall(r"^\[(\d{2}):(\d{2}\.\d{2})\]", doc, _re.M)]
        self.assertEqual(len(starts), 3)
        self.assertGreater(starts[2], starts[1] + 0.5)

    def test_fmt_rolls_over_to_whole_minutes(self) -> None:
        self.assertEqual(tap_lrc.fmt(59.999), "01:00.00")
        self.assertEqual(tap_lrc.fmt(3599.999), "60:00.00")

    def test_line_mode_emits_one_stamp_per_line(self) -> None:
        s = tap_lrc.TapSession(self.LINES, mode="line")
        s.press(0.5)
        s.press(4.0)
        lrc = s.to_lrc()
        self.assertIn("[00:00.50]one two", lrc)
        self.assertIn("[00:04.00]three four", lrc)
        self.assertNotIn("<", lrc)

    def test_offset_applies_to_every_stamp(self) -> None:
        s = tap_lrc.TapSession(["x"], mode="word", offset=-0.25)
        s.press(1.0)
        self.assertAlmostEqual(s.stamps[0], 0.75, places=3)


if __name__ == "__main__":
    unittest.main()
