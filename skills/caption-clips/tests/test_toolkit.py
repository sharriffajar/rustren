#!/usr/bin/env python3
"""Zero-dependency unit tests for the caption-clips toolkit (ingest.py, build.py)."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS_DIR))

import build  # noqa: E402
import ingest  # noqa: E402


def w(t0: float, t1: float, text: str) -> dict:
    return {"t0": t0, "t1": t1, "text": text, "conf": 1.0}


def indexed_line(i: int, words: list[dict], offset: int) -> dict:
    """words.json shape: line.words holds indices into the flat words array."""
    return {"i": i, "t0": words[0]["t0"], "t1": words[-1]["t1"],
            "text": " ".join(x["text"] for x in words),
            "words": list(range(offset, offset + len(words)))}


class TestIngest(unittest.TestCase):
    def test_rolling_duplicates_are_dropped(self) -> None:
        lines = [
            {"t0": 1.0, "t1": 2.0, "text": "kita masih bisa", "words": [w(1.0, 1.4, "kita")]},
            {"t0": 1.1, "t1": 2.1, "text": "kita masih bisa", "words": [w(1.1, 1.5, "kita")]},
            {"t0": 2.0, "t1": 3.0, "text": "mesan paket", "words": [w(2.0, 2.4, "mesan")]},
        ]
        kept, dropped = ingest.dedupe(lines)
        self.assertEqual(dropped, 1)
        self.assertEqual([ln["text"] for ln in kept], ["kita masih bisa", "mesan paket"])

    def test_deoverlap_clamps_consecutive_words(self) -> None:
        words = [w(0.0, 2.0, "a"), w(0.5, 1.0, "b"), w(1.0, 3.0, "c")]
        fixed = ingest.deoverlap(words)
        self.assertGreaterEqual(fixed, 1)
        for a, b in zip(words, words[1:]):
            self.assertLessEqual(a["t1"], b["t0"] + 1e-6)
            self.assertGreater(a["t1"], a["t0"])

    def test_noise_tags_flagged_but_content_kept(self) -> None:
        lines = [{"t0": 0.0, "t1": 2.0, "text": "[Musik] halo",
                  "words": [w(0.0, 1.0, "[Musik]"), w(1.0, 2.0, "halo")]}]
        out_lines, out_words, flags = ingest.normalise(lines)
        self.assertIn("noise_tag", {f["kind"] for f in flags})
        self.assertEqual(len(out_lines), 1)
        self.assertEqual(len(out_words), 2)
        # final shape uses indices, not dicts
        self.assertEqual(out_lines[0]["words"], [0, 1])

    def test_coverage_is_not_double_counted(self) -> None:
        lines = [{"t0": 0.0, "t1": 2.0, "text": "a b",
                  "words": [w(0.0, 1.5, "a"), w(1.0, 2.0, "b")]}]
        _, words, _ = ingest.normalise(lines)
        span = sum(x["t1"] - x["t0"] for x in words)
        self.assertLessEqual(span, 2.0 + 1e-6)


class TestBuild(unittest.TestCase):
    def test_cards_cap_at_three_words_and_split_on_line_break(self) -> None:
        words = [w(0.0, 0.3, "a"), w(0.3, 0.6, "b"), w(0.6, 0.9, "c"), w(0.9, 1.2, "d"),
                 w(3.0, 3.3, "e")]
        lines = [indexed_line(0, words[:4], 0), indexed_line(1, words[4:], 4)]
        cards, skipped = build.group_cards(lines, words, keep_noise=False)
        self.assertEqual(skipped, 0)
        self.assertEqual([len(c["words"]) for c in cards], [3, 1, 1])
        self.assertGreater(cards[2]["t0"] - cards[1]["t1"], 1.5)

    def test_noise_words_are_skipped_when_requested(self) -> None:
        words = [w(0.0, 0.4, "[Tepuk tangan]"), w(0.4, 0.8, "halo")]
        lines = [indexed_line(0, words, 0)]
        cards, skipped = build.group_cards(lines, words, keep_noise=False)
        self.assertEqual(skipped, 1)
        self.assertEqual([x["text"] for c in cards for x in c["words"]], ["halo"])

        kept, skipped_keep = build.group_cards(lines, words, keep_noise=True)
        self.assertEqual(skipped_keep, 0)
        self.assertEqual(sum(len(c["words"]) for c in kept), 2)

    def test_fit_font_shrinks_long_cards_and_respects_floor(self) -> None:
        card = {"words": [{"text": "mikroorganisme"}, {"text": "yang"}, {"text": "panjang"}],
                "t0": 0, "t1": 1}
        ratios = {"mikroorganisme": 791.0, "yang": 250.0, "panjang": 400.0}
        fs = build.fit_font(card, ratios)
        self.assertLess(fs, build.BASE_FONT)
        self.assertGreaterEqual(fs, build.MIN_FONT)

        huge = {"words": [{"text": "x" * 80}], "t0": 0, "t1": 1}
        self.assertEqual(build.fit_font(huge, {"x" * 80: 4000.0}), build.MIN_FONT)

    def test_card_timings_never_overlap(self) -> None:
        words = [w(0.0, 0.4, "satu"), w(0.4, 0.8, "dua"), w(0.8, 1.2, "tiga"),
                 w(1.2, 1.6, "empat"), w(1.6, 2.0, "lima")]
        lines = [indexed_line(0, words, 0)]
        cards, _ = build.group_cards(lines, words, keep_noise=False)
        self.assertGreaterEqual(len(cards), 2)
        for a, b in zip(cards, cards[1:]):
            self.assertLessEqual(a["t1"], b["t0"])

    def test_card_timings_never_overlap_when_tightly_spaced(self) -> None:
        words = [
            {"t0": 1.00, "t1": 1.06, "text": "a", "conf": 1.0, "line": 0},
            {"t0": 1.10, "t1": 1.20, "text": "b", "conf": 1.0, "line": 1},
            {"t0": 1.14, "t1": 1.30, "text": "c", "conf": 1.0, "line": 2},
        ]
        lines = [indexed_line(i, [words[i]], i) for i in range(3)]
        cards, _ = build.group_cards(lines, words, keep_noise=False)
        self.assertEqual(len(cards), 3)
        for a, b in zip(cards, cards[1:]):
            self.assertLessEqual(a["t1"], b["t0"], f"card overlap: {a['t1']} > {b['t0']}")


if __name__ == "__main__":
    unittest.main()
