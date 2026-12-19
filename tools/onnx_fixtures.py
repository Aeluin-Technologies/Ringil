"""Generate deterministic tensor contracts without distributing model weights."""

from pathlib import Path
import sys

import numpy as np
from onnx import TensorProto, checker, helper, numpy_helper, save


def fixture(path, size, outputs, metadata=None):
    """Expose the exact model I/O shapes through the real runtime."""
    tensors = [numpy_helper.from_array(data, name=f"output{i}") for i, data in enumerate(outputs)]
    graph = helper.make_graph(
        [], "ringil_contract",
        [helper.make_tensor_value_info("images", TensorProto.FLOAT, [1, 3, size, size])],
        [helper.make_tensor_value_info(t.name, t.data_type, list(t.dims)) for t in tensors],
        initializer=tensors,
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], ir_version=9)
    helper.set_model_props(model, metadata or {})
    checker.check_model(model)
    if path.exists():
        raise FileExistsError(path)
    save(model, path)


def generate(root):
    models = root / "buffalo_s"
    models.mkdir(parents=True, exist_ok=True)
    detection = np.array([[[8, 8, 56, 56, 0.9, 0]]], dtype=np.float32)
    fixture(root / "yolo26s.onnx", 64, [detection], {
        "task": "detect", "stride": "32", "imgsz": "[64, 64]", "batch": "1",
        "names": "{0: 'person'}", "end2end": "True", "channels": "3",
    })
    detection[0, 0, 0] = np.nan
    fixture(root / "invalid.onnx", 64, [detection])
    heads = [np.zeros((n, width), dtype=np.float32)
             for width in (1, 4, 10) for n in (12800, 3200, 800)]
    center = 2 * (40 * 80 + 40)
    heads[0][center] = 0.95
    heads[3][center] = [18, 18, 18, 18]
    heads[6][center] = [-8, -4, 8, -4, 0, 2, -6, 9, 6, 9]
    fixture(models / "det_10g.onnx", 640, heads)
    fixture(models / "w600k_r50.onnx", 112, [np.full((1, 512), 0.125, dtype=np.float32)])

    malformed = root / "malformed"
    malformed.mkdir()
    heads[0] = heads[0][:-1]
    fixture(malformed / "det_10g.onnx", 640, heads)
    fixture(malformed / "w600k_r50.onnx", 112, [np.zeros((1, 512), dtype=np.float32)])


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
