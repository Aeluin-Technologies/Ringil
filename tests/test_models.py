"""Model installation must never replace existing weights or trust a partial file."""

from pathlib import Path
import subprocess
import tempfile
import unittest


class Installation(unittest.TestCase):
    def test_pinned_model_rejects_bad_input_without_replacing_weights(self):
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            script = Path("models/setup_models.sh").resolve()
            source = folder / "candidate"
            source.write_bytes(b"partial")
            model = folder / "yolo26s.onnx"
            model.write_bytes(b"existing")
            result = subprocess.run(["bash", str(script), str(source), str(folder)],
                                    cwd=work, capture_output=True)
            self.assertIn(b"SHA-256", result.stderr)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(model.read_bytes(), b"existing")
