"""Model installation must never replace existing weights or trust a partial file."""

import hashlib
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

    def test_video_replay_uses_the_pinned_clip(self):
        root = Path("crates/ringil-perception")
        video = root / "tests/test_sample.mp4"
        self.assertEqual(hashlib.sha256(video.read_bytes()).hexdigest(),
                         "e16ba42b0337d3c497b279be98acf798e3cccf541411b9f77e63a0a322d365d0")
