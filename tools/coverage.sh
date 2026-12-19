#!/usr/bin/env bash
# Instrument workspace crates only, keeping dependencies on the normal build path.
set -euo pipefail
mkdir -p "${CARGO_TARGET_DIR:-target}"
out=$(mktemp -d "${CARGO_TARGET_DIR:-target}/coverage.XXXXXXXX")
export LLVM_PROFILE_FILE="$out/%m-%p.profraw"
cat > "$out/rustc" <<'WRAPPER'
#!/usr/bin/env bash
exec "$@" -C instrument-coverage
WRAPPER
chmod +x "$out/rustc"
export RUSTC_WORKSPACE_WRAPPER="$(cd "$out" && pwd)/rustc"
cargo test --workspace --tests --locked --features ringil-perception/onnx-tests --message-format=json > "$out/build.jsonl"
python3 - "$out/build.jsonl" > "$out/objects" <<'PY'
import json
import sys

with open(sys.argv[1]) as events:
    for event in map(json.loads, events):
        if event["reason"] == "build-finished":
            break
        if event.get("executable") and event["reason"] == "compiler-artifact":
            print(event["executable"])
PY
llvm-profdata merge -sparse "$out"/*.profraw -o "$out/profile"
objects=()
while IFS= read -r executable; do
  objects+=(-object "$executable")
done < "$out/objects"
llvm-cov export -format=lcov -instr-profile="$out/profile" "${objects[@]}" > "$out/coverage.info"
echo "Coverage evidence in $out"
python3 -B -m unittest discover -s tools
python3 -B tools/quality.py < "$out/coverage.info" > "$out/coverage.json"
