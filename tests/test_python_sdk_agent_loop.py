#!/usr/bin/env python3
"""Unit + smoke tests for the fail-fast Python SDK and starter generator."""

from __future__ import annotations

import importlib.util
import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SDK_PATH = ROOT / "sdk" / "python" / "rustren_sdk.py"
GENERATOR = ROOT / "templates" / "agent-starter" / "generate_scene.py"


def load_sdk():
    spec = importlib.util.spec_from_file_location("rustren_sdk", SDK_PATH)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def load_generator():
    spec = importlib.util.spec_from_file_location("agent_starter_generator", GENERATOR)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


class LocalValidationTests(unittest.TestCase):
    def test_validate_local_detects_common_authoring_mistakes(self):
        sdk = load_sdk()
        b = sdk.SceneBuilder(width=320, height=180, duration_secs=2.0)
        b.add_font("assets/fonts/Allo-Regular.otf")
        b.add_audio("voice.mp3", id="voice", trim_end_sec=3.0)
        b.add_layer({"id": "hero", "type": "rect", "width": 10, "height": 10, "color": "#FFFFFF"})
        b.add_layer({"width": 10, "height": 10, "color": "#FFFFFF"})
        b.add_layer({"type": "text", "name": "title", "content": "Hi"})
        b.add_layer({"type": "text", "name": "subtitle", "font_family": "Allo"})
        b.add_layer({
            "type": "container",
            "name": "row",
            "layout": {"direction": "row"},
            "children": [
                {"type": "rect", "name": "bad", "x": 4, "y": 4, "width": 8, "height": 8, "color": "#FFFFFF"},
                {"type": "rect", "name": "ok", "x": 4, "y": 4, "position": "absolute", "width": 8, "height": 8, "color": "#FFFFFF"},
            ],
        })
        issues = b.validate_local()
        joined = "\n".join(issues)
        self.assertIn("layers[0]: uses 'id' without 'name'", joined)
        self.assertIn("layers[1]: missing required 'type'", joined)
        self.assertIn("layers[2]: text layer missing 'font_family'", joined)
        self.assertIn("layers[3]: text layer missing 'content'", joined)
        self.assertIn("layers[4].children[0]: uses explicit x/y", joined)
        self.assertNotIn("layers[4].children[1]", joined)
        self.assertIn("audio[0]: trim_end_sec (3.0) exceeds", joined)
        # Audio id is valid and must not trigger the layer-id warning.
        self.assertNotIn("audio[0]: uses 'id'", joined)

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "scene.json"
            with self.assertRaises(ValueError):
                b.write(out, check_local=True)
            self.assertFalse(out.exists())
            b.write(out, check_local=False)
            self.assertTrue(out.exists())

    def test_validate_local_accepts_valid_scene(self):
        sdk = load_sdk()
        b = sdk.SceneBuilder(width=320, height=180, duration_secs=2.0)
        b.add_font("assets/fonts/Allo-Regular.otf")
        b.add_audio("voice.mp3", id="voice", trim_end_sec=2.0)
        b.add_layer({
            "type": "text",
            "name": "title",
            "x": 10,
            "y": 10,
            "content": "Hello",
            "font_family": "Allo",
            "font_size": 28,
            "color": "#FFFFFF",
        })
        self.assertEqual(b.validate_local(), [])


class RustrenCliTests(unittest.TestCase):
    def _fake_binary(self, tmp: Path) -> Path:
        script = tmp / "fake_rustren.py"
        script.write_text(
            "#!/usr/bin/env python3\n"
            "import json, os, sys\n"
            "code = int(os.environ.get('FAKE_RUSTREN_EXIT', '0'))\n"
            "print(json.dumps({'ok': code == 0, 'argv': sys.argv[1:], 'snapshots': []}))\n"
            "sys.exit(code)\n",
            encoding="utf-8",
        )
        script.chmod(script.stat().st_mode | stat.S_IXUSR)
        return script

    def test_gate_uses_json_status_and_env_binary_default(self):
        sdk = load_sdk()
        with tempfile.TemporaryDirectory() as tmp:
            fake = self._fake_binary(Path(tmp))
            with mock.patch.dict(os.environ, {"RUSTREN_BIN": str(fake)}):
                cli = sdk.RustrenCLI()
                self.assertEqual(cli.binary, str(fake))
                payload = cli.gate(
                    "scene.json",
                    timestamps=[0.2, 1.0],
                    save_snapshots="preview",
                    fix=True,
                    frames=5,
                    strict_determinism=True,
                )
                self.assertEqual(payload["exit_code"], 0)
                self.assertTrue(payload["ok"])
                argv = payload["argv"]
                self.assertEqual(argv[:2], ["gate", "scene.json"])
                self.assertIn("--allow-warnings", argv)
                self.assertIn("--strict-determinism", argv)
                self.assertIn("--fix", argv)
                self.assertIn("--save-snapshots", argv)
                self.assertEqual(argv[argv.index("--save-snapshots") + 1], "preview")
                self.assertEqual(argv[argv.index("--t") + 1], "0.2,1.0")
                self.assertEqual(argv[argv.index("--frames") + 1], "5")

    def test_gate_parses_json_on_nonzero_exit(self):
        sdk = load_sdk()
        with tempfile.TemporaryDirectory() as tmp:
            fake = self._fake_binary(Path(tmp))
            with mock.patch.dict(
                os.environ, {"RUSTREN_BIN": str(fake), "FAKE_RUSTREN_EXIT": "7"}
            ):
                payload = sdk.RustrenCLI().gate("scene.json", timestamps=[0.2, 1.0])
                self.assertEqual(payload["exit_code"], 7)
                self.assertFalse(payload["ok"])
                self.assertIn("argv", payload)

    def test_run_still_raises_on_nonzero_and_layout_and_qa_parse_status(self):
        sdk = load_sdk()
        with tempfile.TemporaryDirectory() as tmp:
            fake = self._fake_binary(Path(tmp))
            cli = sdk.RustrenCLI(binary=str(fake))
            self.assertEqual(cli.layout("scene.json", samples=3, issues_only=True)["exit_code"], 0)
            self.assertEqual(cli.qa("out.mp4")["exit_code"], 0)
            with mock.patch.dict(os.environ, {"FAKE_RUSTREN_EXIT": "7"}):
                with self.assertRaises(RuntimeError):
                    cli.validate("scene.json")


class StarterGeneratorSmokeTests(unittest.TestCase):
    def test_contact_sheet_fps_spans_full_duration(self):
        mod = load_generator()
        for duration in (6.0, 15.0):
            fps = mod.contact_sheet_fps(duration)
            self.assertAlmostEqual(fps, 16.0 / duration, places=9)
            self.assertGreaterEqual(fps * duration, 16.0 - 1e-9)

    def test_generate_scene_check_saves_two_snapshots_and_prints_json(self):
        binary = os.environ.get("RUSTREN_BIN") or str(ROOT / "target" / "debug" / "rustren")
        if not Path(binary).is_file():
            self.skipTest(f"rustren binary not built at {binary}")
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "proj"
            env = os.environ.copy()
            env.update({
                "RUSTREN_BIN": binary,
                "RUSTREN_NO_UPDATE_CHECK": "1",
                "RUSTREN_NO_SKILLS": "1",
            })
            proc = subprocess.run(
                [sys.executable, str(GENERATOR), str(target), "--check", "--t", "0.2,1.0"],
                cwd=str(ROOT),
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, f"stdout={proc.stdout}\nstderr={proc.stderr}")
            payload = json.loads(proc.stdout)
            self.assertTrue(payload.get("ok"), payload)
            self.assertEqual(len(payload.get("snapshots", [])), 2, payload)
            for snapshot in payload["snapshots"]:
                path = Path(snapshot)
                if not path.is_absolute():
                    path = ROOT / path
                self.assertTrue(path.is_file(), path)
                self.assertTrue(path.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"))
            self.assertTrue((target / "scene.json").is_file())
            self.assertTrue((target / "generate_scene.py").is_file())
            self.assertTrue((target / "assets" / "fonts" / "Allo-Regular.otf").is_file())


if __name__ == "__main__":
    unittest.main()
