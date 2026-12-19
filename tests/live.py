"""Measure isolated SIH delivery through a local Dora daemon and real nodes."""

from contextlib import contextmanager, ExitStack
import hashlib
import json
import logging
import os
from pathlib import Path
import platform
import shutil
import socket
import subprocess
import tarfile
import tempfile
import time

from px4_observer import BODY, HEADER, inspect_cdr
from px4_native import bundle, capture, verify


CLI = {
    "Darwin": (831693176, "aarch64-apple-darwin",
               "39cbd4b5995107492f903663c8259c4068ba5d411833c4b787a19833cfa44335",
               "990aec9b76c769c124ee7cd506412798e8ad993bdff66d106600416f8bf2d629"),
    "Linux": (831693183, "aarch64-unknown-linux-gnu",
              "132a8c4c0d9e988cadcd2112c7a6b8483ccc9134d54d2643de42c4b4dc583d31",
              "772323089e987b1aaacc7c22800c514189a0202875125ab87e5c53f45536f6c9"),
}


def checksum(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def checked_cli(binary):
    if checksum(binary) != CLI[platform.system()][3]:
        raise ValueError("Unexpected Dora binary digest")
    if subprocess.check_output([binary, "--version"], text=True).strip() != "dora-cli 1.2.0":
        raise RuntimeError("Expected Dora CLI 1.2.0")
    return str(binary)


def install(work, cache):
    """Verify the exact executable in the private run directory before launch."""
    if platform.machine() not in ("arm64", "aarch64"):
        raise RuntimeError("This SIH run targets ARM64")
    binary = work / "dora"
    if "DORA_BIN" in os.environ:
        shutil.copyfile(os.environ["DORA_BIN"], binary)
    else:
        asset, triplet, digest, _ = CLI[platform.system()]
        archive = cache / f"dora-cli-{triplet}.tar.gz"
        if not archive.exists():
            with archive.open("xb") as file:
                subprocess.run(["gh", "api", "-H", "Accept: application/octet-stream",
                                f"repos/dora-rs/dora/releases/assets/{asset}"],
                               check=True, stdout=file, timeout=120)
        if checksum(archive) != digest:
            raise ValueError("Unexpected Dora archive digest")
        with tarfile.open(archive, "r:gz") as source:
            with source.extractfile(f"dora-cli-{triplet}/dora") as data, binary.open("xb") as out:
                shutil.copyfileobj(data, out)
    binary.chmod(0o500)
    return checked_cli(binary)


def verify_live(samples, rows, digest):
    if not samples or len(samples) != len(rows):
        raise ValueError("Incomplete Dora stream")
    previous = None
    for raw, row in zip(samples, rows):
        stamp = inspect_cdr(raw)
        if previous is None:
            state = "First"
        else:
            if stamp <= previous:
                raise ValueError("Non-monotonic boot time")
            state = "Gap" if stamp - previous >= 20_000 else "Continuous"
        _, x, y, z, dt, offset, a, b, c, period, accel, gyro, ac, gc = BODY.unpack_from(raw, len(HEADER))
        expected = dict(boot_us=stamp, source_sha256=digest, state=state,
                        acceleration_time_us=stamp + offset, gyro_rad_s=[x, y, z],
                        acceleration_m_s2=[a, b, c], gyro_integration_us=dt,
                        acceleration_integration_us=period, acceleration_clipping=accel,
                        gyro_clipping=gyro, acceleration_calibration=ac, gyro_calibration=gc,
                        clipped=bool(accel | gyro))
        if json.dumps(row, sort_keys=True) != json.dumps(expected, sort_keys=True):
            raise ValueError("Dora lost ordering, provenance or IMU facts")
        previous = stamp


def descriptor(target):
    adapter = json.dumps(str(target / "examples/sih"))
    bridge = json.dumps(str(target / "ringil-bridge"))
    return f"""nodes:
  - id: sensor
    path: {adapter}
    args: source
    outputs: [sensor_combined_cdr]
  - id: analysis
    path: {bridge}
    args: --imu
    inputs:
      sensor_combined_cdr: sensor/sensor_combined_cdr
    outputs: [continuity]
  - id: observer
    path: {adapter}
    args: observe
    inputs:
      continuity: analysis/continuity
"""


def accept(listener, process):
    deadline = time.monotonic() + 30
    listener.settimeout(0.25)
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"Dora exited before connecting, status {process.returncode}")
        try:
            channel, _ = listener.accept()
            channel.settimeout(5)
            return channel
        except socket.timeout:
            continue
    raise TimeoutError("Dora did not start")


def environment(work, port=None):
    policy = Path("infrastructure/nix/modules/ringil/dora-loopback.json").resolve(strict=True)
    env = dict(HOME=str(work), PATH=os.defpath, RINGIL_SIH_DIR=str(work),
                DORA_ZENOH_MULTICAST="off", DORA_ZENOH_CONFIG_OVERLAY=str(policy))
    if port is not None:
        if type(port) is not int or not 1 <= port <= 65535:
            raise ValueError("Invalid local OTLP port")
        env.update(OTEL_EXPORTER_OTLP_ENDPOINT=f"http://127.0.0.1:{port}", RUST_LOG="info")
    return env


@contextmanager
def flow(work, binary):
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target")).resolve() / "debug"
    config = work / "sih.yml"
    config.write_text(descriptor(target))
    port = os.environ.get("RINGIL_SIH_OTLP_PORT")
    env = environment(work, int(port) if port is not None else None)
    with ExitStack() as stack:
        listeners = []
        for name in ("input", "output"):
            listener = stack.enter_context(socket.socket(socket.AF_UNIX))
            listener.bind(str(work / name))
            listener.listen(1)
            listeners.append(listener)
        process = subprocess.Popen([binary, "run", str(config), "--stop-after", "190s"],
                                   env=env, cwd=work, start_new_session=True)
        try:
            with accept(listeners[0], process) as tx, accept(listeners[1], process) as rx:
                with rx.makefile("rb") as responses:
                    yield tx, responses
                    tx.shutdown(socket.SHUT_WR)
                    if responses.readline(1024):
                        raise ValueError("Unexpected trailing events")
            if process.wait(timeout=12):
                raise RuntimeError(f"Dora failed with status {process.returncode}")
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def measure(work, binary, acquire):
    digest = hashlib.sha256(Path("crates/ringil-core/ontology/imu.gol").read_bytes()).hexdigest()
    rows = []
    latency = []
    with flow(work, binary) as (source, responses):
        def forward(raw):
            start = time.monotonic_ns()
            source.sendall(raw)
            row = json.loads(responses.readline(1024))
            latency.append(time.monotonic_ns() - start)
            rows.append(row)

        samples = acquire(forward)
    verify_live(samples, rows, digest)
    latency.sort()
    percentiles = [latency[(len(rows) * p - 1) // 100] for p in (50, 95, 99)]
    logging.info("Dora live samples=%d roundtrip_ns p50/p95/p99=%s", len(rows), percentiles)
    return rows


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO)
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        root = Path(directory)
        cache = Path(os.environ.get("RINGIL_ROS_CACHE", directory))
        executable = install(root, cache)
        archive = bundle(cache)
        result = measure(root, executable, lambda send: capture(archive, False, send))
        verify([[row["state"]] for row in result])
