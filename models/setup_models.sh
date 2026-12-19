#!/usr/bin/env bash
# Install only operator-approved weights. Model licensing is independent of Ringil.
set -euo pipefail
python3 - "$@" <<'PY'
import hashlib
import os
from pathlib import Path
import shutil
import sys
import tempfile

if len(sys.argv) not in (2, 3):
    raise SystemExit("usage: setup_models.sh VERIFIED_YOLO26S_FILE [EXISTING_DIRECTORY]")
digest = "171823fbe87a1ee6178e4dc34526f3557582ac5eb7f8e1a215188d865db845d2"
destination = Path(sys.argv[2] if len(sys.argv) == 3 else ".") / "yolo26s.onnx"
with tempfile.TemporaryDirectory(dir=destination.parent) as work:
    candidate = Path(work) / "yolo26s.onnx"
    with open(sys.argv[1], "rb") as source, candidate.open("xb") as target:
        shutil.copyfileobj(source, target)
    checksum = hashlib.sha256()
    with candidate.open("rb") as file:
        while chunk := file.read(1024 * 1024):
            checksum.update(chunk)
    if checksum.hexdigest() != digest:
        raise SystemExit("Unexpected YOLO26s SHA-256")
    os.link(candidate, destination)
    print(f"Installed {destination} SHA-256 {digest}")
PY
