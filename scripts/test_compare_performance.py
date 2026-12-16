"""CLI regression tests with synthetic profiles; no game or content needed."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("compare-performance.py")
VALID = {
    "frames": 1200, "measured_seconds": 12.0, "average_fps": 100.0,
    "p50_ms": 9.0, "p95_ms": 12.0, "p99_ms": 15.0, "worst_frame_ms": 25.0,
}


def compare(base, candidate, *options):
    with tempfile.TemporaryDirectory() as tmp:
        paths = [Path(tmp, name) for name in ("base.json", "candidate.json")]
        for path, summary in zip(paths, (base, candidate)):
            path.write_text(json.dumps({"schema_version": 1, "summary": summary}), encoding="utf-8")
        return subprocess.run(
            [sys.executable, str(SCRIPT), *map(str, paths), "--json", *options],
            capture_output=True, text=True, check=False,
        )


class ProfileTests(unittest.TestCase):
    def test_shutdown_before_warmup(self):
        empty = dict.fromkeys(VALID, 0)
        result = compare(empty, empty, "--fail-p99-percent", "0")
        self.assertEqual(result.returncode, 2)
        self.assertIn("frames", result.stderr)
        self.assertEqual(result.stdout, "")

    def test_bad_measurement_on_either_side(self):
        for key, value in (("frames", 0), ("frames", True), ("frames", 1.5),
                           ("measured_seconds", 0), ("measured_seconds", float("inf")),
                           ("average_fps", -1), ("p99_ms", float("nan")), ("p95_ms", 0)):
            bad = {**VALID, key: value}
            for pair in ((bad, VALID), (VALID, bad)):
                with self.subTest(key=key, value=value, bad_is_base=pair[0] is bad):
                    result = compare(*pair, "--allow-mismatch")
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(key, result.stderr)

    def test_missing_measurement(self):
        for key in ("frames", "measured_seconds"):
            bad = VALID.copy()
            del bad[key]
            result = compare(VALID, bad)
            self.assertEqual(result.returncode, 2)
            self.assertIn(key, result.stderr)

    def test_valid_and_capped_reports(self):
        result = compare(VALID, {**VALID, "frame_limit_reached": True})
        self.assertEqual(result.returncode, 0)
        self.assertIn("frame limit reached", result.stderr)
        self.assertEqual(json.loads(result.stdout)["metrics"]["p99_ms"]["regression_percent"], 0)

    def test_threshold(self):
        slow = {**VALID, "p99_ms": 20.0}
        self.assertEqual(compare(VALID, slow, "--fail-p99-percent", "5").returncode, 1)
        for invalid in ("nan", "inf"):
            self.assertEqual(compare(VALID, slow, "--fail-p99-percent", invalid).returncode, 2)


if __name__ == "__main__":
    unittest.main()
