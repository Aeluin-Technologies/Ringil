"""Reproduce the upstream SIH Zenoh trial in a disposable network namespace."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import logging
import re
from pathlib import Path
import subprocess
import tarfile
import tempfile
import urllib.request
import zipfile

from px4_observer import SIZE, inspect_cdr
from lyrical import IMAGE, SETUP, artifact, packages

REV = "48837227a15fb0e115cdaf6c1315f61d68d02f34"
MSG_REV = "e0aa3ab6a4415c6208d700256f9dd839982bd7a7"
ARTIFACT = "repos/PX4/PX4-Autopilot/actions/artifacts/17250908168/zip"
ZIP_SHA = "0284fb6d58703f7c315891c1791582a641e752b7d927232791aa1ad03291abf7"
DEB_SHA = "0478dc8e8c99b382273e87ccfeca6e822451d581dd100264656e1f21315cbaa6"
IMU_HASH = "RIHS01_e8bb561edb3106315085519255a844e4420677c58bb5dece8f7e3005f9e91d4c"
MESSAGES = {
    "CMakeLists.txt": "1d7b75b671f9649f100f3ee8535842503d8e194a5e345cba21a8f192986ac7d6",
    "package.xml": "f7d9aff7185b4892e6f758129062d2477f1e6566e8ae8ad573fd00fee1a120e3",
    "msg/SensorCombined.msg": "ccac9a26fcf460228fe55459fe6710eb2e608665ff13141676805e98cbd5e462",
}
DOWNLOAD = """
apt-get -o Dir::Etc::sourcelist=sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=- update >&2
apt-get --download-only --no-install-recommends -y install libgeotiff5 libproj25 libtiff6 bc g++ make python3-dev >&2
cd /var/cache/apt/archives
tar cf - *.deb
"""
RUN = r"""
router=$!
trap 'grep -Ei "zenoh|error|warn|disarmed" /tmp/px.log | tail -12 >&2' ERR
export CC=gcc CXX=g++
cmake -S px4_msgs -B build -DCMAKE_INSTALL_PREFIX=/tmp/ros >/tmp/config.log
cmake --build build --parallel 2 --target install >/tmp/build.log
source /tmp/ros/share/px4_msgs/local_setup.bash
grep -F "$IMU_HASH" /tmp/ros/share/px4_msgs/msg/SensorCombined.json
export PX4_SIM_MODEL=sihsim_quadx PX4_ROS2_MIDDLEWARE=zenoh
export PX4_ZENOH_LOCATOR=tcp/127.0.0.1:7447
(
  sleep 4
  printf 'ver all\nzenoh status\ncommander status\n'
  if [[ "$RESTART" == 1 ]]; then printf 'listener sensor_combined 1\n'; fi
  sleep 23
  if [[ "$RESTART" == 1 ]]; then printf 'listener sensor_combined 1\n'; fi
  printf 'commander status\nshutdown\n'
) |
  timeout 36 /opt/px4/bin/px4 >/tmp/px.log 2>&1 &
fw=$!
sleep 5
echo "Reading before interruption" >&2
python3 -u px4_observer.py
observer_status=0
if [[ "$RESTART" == 1 ]]; then
  kill -TERM "$router"
  wait "$router" || test "$?" -eq 143
  sleep 1
  /opt/ros/lyrical/lib/rmw_zenoh_cpp/rmw_zenohd >/tmp/restart.log 2>&1 &
  replacement=$!
  sleep 2
  check_replacement() {
    kill -0 "$replacement"
    python3 -c 'import socket; socket.create_connection(("127.0.0.1",7447),0.2).close()'
    echo "replacement accepting $1"
  }
  check_replacement before
  echo "Reading after router restart" >&2
  python3 -u px4_observer.py || observer_status=$?
  check_replacement after
fi
wait "$fw"
grep -E 'PX4 git-hash|\[zenoh\] Connected|uORB sensor_combined|\[commander\] Disarmed|^ +timestamp:|Exiting NOW' /tmp/px.log
if [[ "$observer_status" != 0 ]]; then exit "$observer_status"; fi
RMW_IMPLEMENTATION=rmw_fastrtps_cpp python3 -c 'from px4_observer import check_fastdds; check_fastdds()'
"""


def check(path, digest):
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        raise ValueError(f"Digest mismatch for {path.name}")


def firmware():
    package = artifact("px4.deb")
    if not package.exists():
        archive = artifact("px4.zip")
        if not archive.exists():
            with archive.open("xb") as stream:
                subprocess.run(["gh", "api", ARTIFACT], stdout=stream, check=True, timeout=90)
        check(archive, ZIP_SHA)
        with zipfile.ZipFile(archive) as source, package.open("xb") as output:
            output.write(source.read("px4_1.18.0~beta1-noble_arm64.deb"))
    check(package, DEB_SHA)
    return package


def libraries(work):
    pinned = Path(__file__).with_name("ubuntu-arm64.sha256").read_text().splitlines()
    archive = artifact("ubuntu.tar")
    if not archive.exists():
        with archive.open("xb") as stream:
            subprocess.run(["docker", "run", "--rm", "--platform", "linux/arm64",
                            "--security-opt", "no-new-privileges", "--entrypoint",
                            "bash", IMAGE, "-ec", DOWNLOAD], check=True, stdout=stream, timeout=240)
    with tarfile.open(archive) as source:
        for record in pinned:
            digest, name = record.split()
            if Path(name).name != name or not name.endswith(".deb"):
                raise ValueError("Invalid package name")
            dest = work / name
            with source.extractfile(name) as stream, dest.open("xb") as output:
                output.write(stream.read())
            check(dest, digest)
            yield dest


def bundle(work):
    archive = packages(work)
    with tarfile.open(archive, "a") as tar:
        tar.add(firmware(), arcname="px4.deb")
        for library in libraries(work):
            tar.add(library, arcname=library.name)
        for name, digest in MESSAGES.items():
            dest = artifact("px4_msgs-" + Path(name).name)
            if not dest.exists():
                url = f"https://raw.githubusercontent.com/PX4/px4_msgs/{MSG_REV}/{name}"
                with urllib.request.urlopen(url, timeout=30) as data, dest.open("xb") as file:
                    file.write(data.read())
            check(dest, digest)
            tar.add(dest, arcname=f"px4_msgs/{name}")
        tar.add(Path(__file__).with_name("px4_observer.py"), arcname="px4_observer.py")
    return archive


MAX_DIAGNOSTICS = 64 * 1024
IMU_FRAME = re.compile(r'\{"imu_cdr": ?"([0-9a-f]{%d})"\}\n?' % (SIZE * 2))


def consume(lines, on_sample=None):
    """Reject malformed or replayed telemetry before forwarding any bytes."""
    remaining = MAX_DIAGNOSTICS
    evidence = []
    samples = []
    previous = 0
    for line in lines:
        if line.startswith(('{"imu_cdr"', '{"boot_us"')):
            frame = IMU_FRAME.fullmatch(line)
            if frame is None:
                raise ValueError("Invalid IMU frame")
            raw = bytes.fromhex(frame.group(1))
            stamp = inspect_cdr(raw)
            if len(samples) >= 256 or stamp <= previous:
                raise ValueError("Out-of-order or excess telemetry")
            if on_sample:
                on_sample(raw)
            samples.append(raw)
            previous = stamp
        else:
            remaining -= len(line.encode("utf-8"))
            if remaining < 0:
                raise ValueError("SIH diagnostic limit exceeded")
            logging.info("%s", line.rstrip())
            evidence.append(line)
    return "".join(evidence), samples


def verify_recovery(log, first, last):
    """Distinguish a missing subscriber stream from a stalled SIH or closed TCP port."""
    stamps = tuple(map(int, re.findall(r"^ +timestamp: (\d+) ", log, re.M)))
    checks = re.findall(r"^replacement accepting (before|after)$", log, re.M)
    if checks != ["before", "after"] or log.count("[commander] Disarmed") != 2 or "Exiting NOW." not in log:
        raise ValueError("Missing recovery diagnostics")
    if len(stamps) != 2 or not 0 < stamps[0] < first <= last < stamps[1]:
        raise ValueError("SIH clock did not bracket captured telemetry")
    return stamps


def capture(archive, restart, on_sample=None, *, strict_wire=False):
    command = [
        "docker", "run", "--rm", "-i", "--network", "none", "--cap-drop",
        "ALL", "--security-opt", "no-new-privileges", "--pids-limit", "128",
        "--memory", "1100m", "-e", f"RESTART={int(restart)}", "-e", f"STRICT_WIRE={int(strict_wire)}",
        "-e", f"IMU_HASH={IMU_HASH}", "--platform", "linux/arm64", IMAGE,
        "bash", "-ec", SETUP + RUN,
    ]
    with archive.open("rb") as stream, ThreadPoolExecutor(max_workers=1) as executor:
        with subprocess.Popen(command, stdin=stream, stdout=subprocess.PIPE, text=True) as process:
            try:
                lines = iter(lambda: process.stdout.readline(MAX_DIAGNOSTICS + 1), "")
                result = executor.submit(consume, lines, on_sample)
                log, samples = result.result(timeout=160)
                status = process.wait(timeout=10)
                if restart and samples:
                    times = verify_recovery(log, inspect_cdr(samples[0]), inspect_cdr(samples[-1]))
                    logging.info("Simulator IMU advanced from %d to %d us during recovery trial", *times)
                if status:
                    raise RuntimeError(f"PX4 experiment exited with status {status}")
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
    digest = hashlib.sha256(b"".join(samples)).hexdigest()
    for expected in [f"Fast DDS codec samples={len(samples)} sha256={digest}",
                     f"PX4 git-hash: {REV}", "[zenoh] Connected", "[commander] Disarmed",
                     "Exiting NOW", f'"hash_string": "{IMU_HASH}"',
                     f"42/fmu/out/sensor_combined/px4_msgs::msg::dds_::SensorCombined_/{IMU_HASH}"]:
        if expected not in log:
            raise ValueError(f"Missing evidence {expected}")
    if len(samples) != (256 if restart else 128) or log.count("[commander] Disarmed") != 2:
        raise ValueError("Incomplete SIH measurement")
    return samples


def dora_input(samples):
    stamps = [inspect_cdr(raw) for raw in samples]
    if not stamps or any(b <= a for a, b in zip(stamps, stamps[1:])):
        raise ValueError("Invalid source clock")
    events = [dict(type="Input", id="sensor_combined_cdr", data_type="UInt8",
                   metadata={"ros_type_hash": {"String": IMU_HASH}},
                   time_offset_secs=i / 1000, data=list(raw)) for i, raw in enumerate(samples)]
    events.append(dict(type="Stop", time_offset_secs=len(events) / 1000))
    return dict(id="imu", outputs=["continuity"], events=events)


def replay(samples, work):
    ticks = work / "imu.json"
    output = work / "result.jsonl"
    ticks.write_text(json.dumps(dora_input(samples)))
    subprocess.run(["target/debug/ringil-bridge", "--imu"],
                   env=dict(DORA_TEST_WITH_INPUTS=str(ticks), DORA_TEST_WRITE_OUTPUTS_TO=str(output)),
                   check=True, timeout=30)
    rows = [json.loads(line) for line in output.read_text().splitlines()]
    if len(rows) != len(samples) or any(row["id"] != "continuity" for row in rows):
        raise ValueError("Missing or unexpected output")
    verify([row["data"] for row in rows])


def verify(states):
    if len(states) not in (128, 256) or states[0] != ["First"]:
        raise ValueError("Missing IMU window")
    for index, state in enumerate(states[1:], 1):
        expected = "Gap" if index % 64 == 0 else "Continuous"
        if state != [expected]:
            raise ValueError(f"Expected {expected} at sample {index}, received {state}")
    logging.info("GOL detected %d gaps across %d samples", states.count(["Gap"]), len(states))


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("--router-restart", action="store_true")
    cli.add_argument("--strict-wire", action="store_true")
    args = cli.parse_args()
    logging.basicConfig(level=logging.INFO)
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        replay(capture(bundle(root), args.router_restart, strict_wire=args.strict_wire), root)
