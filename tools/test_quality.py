"""Contract checks for source-mapped metrics."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from quality import functions, line_counts


class Metrics(unittest.TestCase):
    def test_embedded_onnx_fixtures_match_the_synthetic_graphs(self):
        from onnx_fixtures import generate

        with tempfile.TemporaryDirectory() as work:
            generate(Path(work))
            for name in ("scalar.onnx", "yolo26s.onnx"):
                with self.subTest(model=name):
                    self.assertEqual(
                        (Path("tests/fixtures/onnx") / name).read_bytes(),
                        (Path(work) / name).read_bytes(),
                    )

    def test_quality_report_uses_streams_and_fails_for_unmeasured_functions(self):
        source = Path("crates/ringil-core/src/application.rs").resolve()
        result = subprocess.run(
            [sys.executable, "-B", "tools/quality.py"],
            input=f"SF:{source}\nDA:1,1\nend_of_record\n", text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unmapped", result.stderr)
        self.assertTrue(any(row["crap"] is None for row in json.loads(result.stdout)))

    def test_generators_cannot_be_redirected_by_path_arguments(self):
        with tempfile.TemporaryDirectory() as work:
            for name in ("quality.py", "onnx_fixtures.py"):
                with self.subTest(script=name):
                    target = Path(work) / "unexpected"
                    result = subprocess.run(
                        [sys.executable, "-B", str(Path("tools", name).resolve()), str(target)],
                        cwd=work, input="", text=True, capture_output=True,
                    )
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("usage:", result.stderr)
                    self.assertFalse(target.exists())

    def test_decisions_and_unmapped_functions(self):
        src = b"""fn decide(a: bool, b: bool) {
    if a && b { work(); }
}
fn missing() {}
"""
        first, missing = functions(src, {1: 1, 2: 0})
        self.assertEqual(first["complexity"], 3)
        self.assertEqual(first["crap"], 4.125)
        self.assertIsNone(missing["crap"])
        self.assertEqual(functions(src, {1: 0})[0]["crap"], 12)

    def test_repeated_coverage_records_and_branching(self):
        counts = line_counts("SF:lib.rs\nDA:1,0\nend_of_record\nSF:lib.rs\nDA:1,2\n")
        self.assertEqual(counts["lib.rs"][1], 2)
        src = b"fn choose(i: u8) { match i { 1 => x(), 2 => y(), _ => z() } }"
        self.assertEqual(functions(src, {1: 1})[0]["complexity"], 3)

    def test_let_else_counts_the_early_return(self):
        src = b"fn choose(i: Option<u8>) { let Some(k) = i else { return }; emit(k); }"
        self.assertEqual(functions(src, {1: 1})[0]["complexity"], 2)
