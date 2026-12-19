"""Receive isolated Lyrical telemetry across independent ROS processes."""

from contextlib import contextmanager
import hashlib
import json
import logging
import os
from pathlib import Path
import socket
import subprocess
import tarfile
import tempfile
import urllib.request

IMAGE = "ros@sha256:ba40db6a1701e7db1a2b5596b9fe921362e15e3c079aa3bc0c52991d2daf81e3"
PACKAGES = {
    "rmw-zenoh-cpp_0.10.9-1resolute.20261210.231843_arm64.deb":
        "d80b38f4be37fa1124762b9a255a90259982ebd837f2061b44654686a9033de0",
    "zenoh-cpp-vendor_0.10.9-1resolute.20261210.224737_arm64.deb":
        "0bed0b1e2cbc053c62606dba7c5d48d9e09da3708f059256c2e21146d99b33b5",
}
BASE = "https://repo.ros2.org/ubuntu/main/pool/main/r/ros-lyrical-"
SETUP = """
cd /tmp
tar --no-same-owner -xf -
for pkg in *.deb; do dpkg-deb -x "$pkg" /; done
source /opt/ros/lyrical/setup.bash
export RMW_IMPLEMENTATION=rmw_zenoh_cpp ROS_DOMAIN_ID=42
/opt/ros/lyrical/lib/rmw_zenoh_cpp/rmw_zenohd >/tmp/router.log 2>&1 &
python3 -c 'import socket,time
for _ in range(100):
    try:
        socket.create_connection(("127.0.0.1",7447),0.2).close()
        break
    except OSError:
        time.sleep(0.1)
else:
    raise TimeoutError("router not ready")'
"""
PUBLISH = """
source /opt/ros/lyrical/setup.bash
export RMW_IMPLEMENTATION=rmw_zenoh_cpp ROS_DOMAIN_ID=42
for value in -25.0 18.0 64.0; do
    ros2 topic pub -r 10 --times 10 -w 0 /ringil/temperature_celsius std_msgs/msg/Float64 "{data: $value}"
    sleep 0.3
done
"""
RELAY = """
import os, socket, sys, threading
sock = socket.create_connection(("127.0.0.1", 7447))
def send():
    while data := os.read(0, 65536):
        sock.sendall(data)
    sock.shutdown(socket.SHUT_WR)
threading.Thread(target=send, daemon=True).start()
while data := sock.recv(65536):
    sys.stdout.buffer.write(data)
    sys.stdout.buffer.flush()
"""


def verify(outputs):
    if any(row.get("id") != "thermal_state" for row in outputs):
        raise ValueError("Unexpected output")
    states = [row["data"] for row in outputs]
    if states != [[state] for state in ("Cold", "Nominal", "Hot") for _ in range(10)]:
        raise ValueError(f"Unexpected thermal sequence {states}")
    logging.info("Received all 30 outputs, ten per state in order")


def local_telemetry(port):
    """Keep simulated telemetry on the host without importing collector credentials."""
    if port is None:
        return {}
    if type(port) is not int or not 1 <= port <= 65535:
        raise ValueError("Invalid local OTLP port")
    return dict(OTEL_EXPORTER_OTLP_ENDPOINT=f"http://127.0.0.1:{port}", RUST_LOG="info")


def packages(directory):
    archive = directory / "ros.tar"
    with tarfile.open(archive, "w") as tar:
        for name, digest in PACKAGES.items():
            dest = directory / name
            if not dest.exists():
                url = BASE + name.split("_")[0] + "/ros-lyrical-" + name
                with urllib.request.urlopen(url, timeout=30) as response:
                    dest.write_bytes(response.read(16 << 20))
            if hashlib.sha256(dest.read_bytes()).hexdigest() != digest:
                raise ValueError(f"Unverified ROS package {name}")
            tar.add(dest, arcname=name)
    return archive


@contextmanager
def isolated_ros(archive):
    container = subprocess.check_output([
        "docker", "run", "--rm", "-d", "--network", "none", "--cap-drop",
        "ALL", "--security-opt", "no-new-privileges", "--pids-limit", "128",
        "--memory", "512m", "--platform", "linux/arm64", IMAGE, "sleep", "90",
    ], text=True, timeout=180).strip()
    try:
        with archive.open("rb") as stream:
            subprocess.run(["docker", "exec", "-i", container, "bash", "-ec", SETUP],
                           check=True, stdin=stream, timeout=25)
        yield container
    finally:
        subprocess.run(["docker", "stop", "-t", "1", container], check=True, timeout=10)


def replay(container, directory, binary):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.settimeout(20)
        port = listener.getsockname()[1]
        session = directory / "client.json5"
        session.write_text(json.dumps({
            "mode": "client", "connect": {"endpoints": [f"tcp/127.0.0.1:{port}"]},
            "listen": {"endpoints": []},
            "scouting": {"multicast": {"enabled": False}, "gossip": {"enabled": False}},
        }))
        ticks = directory / "ticks.json"
        ticks.write_text(json.dumps({
            "id": "analysis", "outputs": ["thermal_state"],
            "events": [dict(type="Input", id="tick", time_offset_secs=i / 20)
                       for i in range(300)] + [dict(type="Stop", time_offset_secs=15)],
        }))
        output = directory / "outputs.jsonl"
        env = dict(ROS_DOMAIN_ID="42", ZENOH_SESSION_CONFIG_URI=str(session),
                   AMENT_PREFIX_PATH=str(Path("crates/ringil-bridge/tests/fixtures").resolve()),
                   DORA_TEST_WITH_INPUTS=str(ticks), DORA_TEST_WRITE_OUTPUTS_TO=str(output))
        collector = os.environ.get("RINGIL_LYRICAL_OTLP_PORT")
        env.update(local_telemetry(int(collector) if collector is not None else None))
        bridge = subprocess.Popen([binary], env=env)
        try:
            channel, _ = listener.accept()
            with channel, subprocess.Popen(
                ["docker", "exec", "-i", container, "python3", "-c", RELAY],
                stdin=channel, stdout=channel,
            ) as relay:
                try:
                    subprocess.run(["docker", "exec", container, "bash", "-ec", PUBLISH],
                                   check=True, timeout=14, stdout=subprocess.DEVNULL)
                    if bridge.wait(timeout=18):
                        raise RuntimeError("Bridge exited unsuccessfully")
                    verify([json.loads(line) for line in output.read_text().splitlines()])
                finally:
                    relay.terminate()
        finally:
            if bridge.poll() is None:
                bridge.kill()
                bridge.wait()


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO)
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        cache = Path(os.environ.get("RINGIL_ROS_CACHE", work))
        with isolated_ros(packages(cache)) as ros:
            replay(ros, root, os.environ.get("RINGIL_BRIDGE", "target/debug/ringil-bridge"))
