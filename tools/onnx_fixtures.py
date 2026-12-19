"""Generate deterministic tensor contracts without distributing model weights."""

from pathlib import Path
import sys

import numpy as np
from onnx import TensorProto, checker, helper, numpy_helper, save


def fixture(path, size, outputs, metadata=None, *, pixel_score=False):
    """Expose the exact model I/O shapes through the real runtime."""
    tensors = [numpy_helper.from_array(data, name=f"output{i}") for i, data in enumerate(outputs)]
    nodes = []
    initializers = tensors
    if pixel_score:
        # Sampling the last row makes a wrong stride observable after inference.
        indices = np.arange(1, 4, dtype=np.int64) * size**2 - size
        weights = np.zeros((3, 6), dtype=np.float32)
        weights[:, 4] = [0.25, 0.125, 0.0625]
        initializers = [numpy_helper.from_array(indices, "indices"),
                        numpy_helper.from_array(weights, "weights"),
                        numpy_helper.from_array(outputs[0], "baseline")]
        nodes = [
            helper.make_node("Flatten", ["images"], ["planes"]),
            helper.make_node("Gather", ["planes", "indices"], ["pixel"], axis=1),
            helper.make_node("MatMul", ["pixel", "weights"], ["signal"]),
            helper.make_node("Add", ["baseline", "signal"], ["output0"]),
        ]
    graph = helper.make_graph(
        nodes, "ringil_contract",
        [helper.make_tensor_value_info("images", TensorProto.FLOAT, [1, 3, size, size])],
        [helper.make_tensor_value_info(t.name, t.data_type, list(t.dims)) for t in tensors],
        initializer=initializers,
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], ir_version=9)
    helper.set_model_props(model, metadata or {})
    checker.check_model(model)
    with path.open("xb") as output:
        save(model, output)


def generate(root):
    scalar = helper.make_graph(
        [helper.make_node("Mul", ["value", "coefficient"], ["score"])],
        "scalar",
        [helper.make_tensor_value_info("value", TensorProto.INT32, [1])],
        [helper.make_tensor_value_info("score", TensorProto.INT32, [1])],
        initializer=[numpy_helper.from_array(np.array([2], dtype=np.int32), "coefficient")],
    )
    model = helper.make_model(scalar, opset_imports=[helper.make_opsetid("", 17)], ir_version=9)
    checker.check_model(model)
    with (root / "scalar.onnx").open("xb") as output:
        save(model, output)

    models = root / "buffalo_s"
    models.mkdir()
    detection = np.array([[[8, 8, 56, 56, 0.5, 0]]], dtype=np.float32)
    fixture(root / "yolo26s.onnx", 64, [detection], {
        "task": "detect", "stride": "32", "imgsz": "[64, 64]", "batch": "1",
        "names": "{0: 'person'}", "end2end": "True", "channels": "3",
    }, pixel_score=True)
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
    if len(sys.argv) != 1:
        sys.exit("usage: onnx_fixtures.py (in an empty fixture directory)")
    generate(Path.cwd())
