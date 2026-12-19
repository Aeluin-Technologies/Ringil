"""Verify the ARM64 SIH baseline without access to flight hardware or networks."""

import logging
import re
import subprocess

IMAGE = "px4io/px4-sitl@sha256:7b2a575bc556e77ff35ab883a3f5505bf632cd25b12f54b2693e77f70bf72f8d"
SCENARIO = r"""
(sleep 5
 printf 'ver all\nuxrce_dds_client status\ncommander status\nlistener vehicle_status 1\nlistener sensor_combined 1\n'
 sleep 3
 printf 'listener sensor_combined 1\nshutdown\n'
) | timeout 20 /opt/px4/bin/px4
"""


def verify(log: str) -> tuple[int, int]:
    """Fail closed on missing status, stalled sensor time or premature shutdown."""
    for evidence in (
        "Startup script returned successfully",
        "PX4 version: Release 1.18.0 ",
        "[commander] Disarmed",
        "TOPIC: vehicle_status",
        "Exiting NOW.",
    ):
        if evidence not in log:
            raise ValueError(f"Missing evidence {evidence}")
    client = [line.split("] ", 1)[1] for line in log.splitlines()
              if line.startswith("INFO  [uxrce_dds_client] ")]
    for field in ("Running, disconnected", "Using transport: udp", "Agent IP: 127.0.0.1",
                  "Agent port: 8888", "timesync converged: false"):
        if field not in {" ".join(line.split()) for line in client}:
            raise ValueError(f"Unexpected agent-free uXRCE-DDS state, expected {field}")
    if re.findall(r"^ +arming_state: (\d+)", log, re.M) != ["1"]:
        raise ValueError("Expected one disarmed vehicle status")
    if re.findall(r"^ +failsafe: (\w+)", log, re.M) != ["False"]:
        raise ValueError("Unexpected failsafe status")
    readings = []
    for block in log.split("TOPIC: sensor_combined")[1:]:
        stamp = re.search(r"^ +timestamp: (\d+)", block, re.M)
        if not stamp or "gyro_rad:" not in block:
            raise ValueError("Missing IMU evidence")
        readings.append(int(stamp.group(1)))
    if len(readings) != 2 or not 0 < readings[0] < readings[1]:
        raise ValueError("IMU clock did not progress")
    return readings[0], readings[1]


def main() -> None:
    logging.basicConfig(level=logging.INFO)
    result = subprocess.run(
        ["docker", "run", "--rm", "--network", "none", "--cap-drop", "ALL",
         "--security-opt", "no-new-privileges", "--pids-limit", "128",
         "--memory", "384m", "--platform", "linux/arm64", "--entrypoint",
         "/bin/sh", IMAGE, "-ec", SCENARIO],
        check=True, stdout=subprocess.PIPE, text=True, timeout=120,
    )
    logging.info("PX4 1.18.0 disarmed, uXRCE-DDS disconnected, no timesync, simulated IMU times (us) %s", verify(result.stdout))


if __name__ == "__main__":
    main()
