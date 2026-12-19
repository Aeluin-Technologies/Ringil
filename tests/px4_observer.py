"""Receive-only PX4 SensorCombined probe for the isolated Lyrical simulation."""

from dataclasses import dataclass
import hashlib
import json
import math
import os
import struct
import time

# Only this fixed-size, little-endian ROS 2 SensorCombined layout is admitted.
BODY = struct.Struct("<Q3fIi3fI4B")
HEADER = b"\x00\x01\x00\x00"
SIZE = len(HEADER) + BODY.size


def inspect_cdr(raw):
    """Bound the stream on both sides of the isolated simulator."""
    if len(raw) != SIZE or not raw.startswith(HEADER):
        raise ValueError(f"Unexpected SensorCombined layout ({len(raw)} bytes)")
    stamp, x, y, z, dt, offset, a, b, c, period, accel, gyro, _, _ = BODY.unpack_from(raw, 4)
    if not all(map(math.isfinite, (x, y, z, a, b, c))):
        raise ValueError("Non-finite IMU sample")
    if not 0 < stamp < 2**63 or offset == 2**31 - 1 or not 0 < stamp + offset < 2**63:
        raise ValueError("Invalid IMU time")
    if not dt or not period or (accel | gyro) > 7:
        raise ValueError("Invalid integration or clipping")
    return stamp


@dataclass
class Window:
    count: int = 0
    first: int = 0
    last: int = 0
    first_rmw: int = 0
    last_rmw: int = 0
    rmw_differences: int = 0
    min_raw_delta: int = 0
    max_raw_delta: int = 0

    def observe(self, stamp_us, rmw_stamp):
        """Compare raw integers without assuming a common epoch or time unit."""
        if type(stamp_us) is not int or not self.last < stamp_us < 2**63:
            raise ValueError("Invalid or non-monotonic PX4 sample")
        if type(rmw_stamp) is not int or not self.last_rmw < rmw_stamp < 2**63:
            raise ValueError("Invalid or non-monotonic RMW source timestamp")
        delta = rmw_stamp - stamp_us
        if not self.count:
            self.first = stamp_us
            self.first_rmw = rmw_stamp
            self.min_raw_delta = self.max_raw_delta = delta
        else:
            self.min_raw_delta = min(self.min_raw_delta, delta)
            self.max_raw_delta = max(self.max_raw_delta, delta)
        self.rmw_differences += int(delta != 0)
        self.last = stamp_us
        self.last_rmw = rmw_stamp
        self.count += 1

    def span_us(self):
        return self.last - self.first


def verify_codec(frames, expected, roundtrip):
    """Require lossless decoding of the complete, ordered telemetry capture."""
    digest = hashlib.sha256()
    previous = count = 0
    for raw in frames:
        stamp = inspect_cdr(raw)
        if stamp <= previous or count >= expected:
            raise ValueError("Invalid DDS replay order or count")
        if roundtrip(raw) != raw:
            raise ValueError("SensorCombined codec mismatch")
        digest.update(raw)
        previous = stamp
        count += 1
    if count != expected:
        raise ValueError("Incomplete DDS replay")
    return digest.hexdigest()


def check_fastdds():
    """Exercise the second RMW codec after PX4 exits, without a DDS participant."""
    from px4_msgs.msg import SensorCombined
    from rclpy.serialization import deserialize_message, serialize_message
    from rclpy.utilities import get_rmw_implementation_identifier

    if get_rmw_implementation_identifier() != "rmw_fastrtps_cpp":
        raise RuntimeError("Fast DDS required for codec verification")
    count = 256 if os.environ["RESTART"] == "1" else 128
    with open("imu.cdr", "rb") as stream:
        digest = verify_codec(iter(lambda: stream.read(SIZE), b""), count,
                              lambda raw: serialize_message(deserialize_message(raw, SensorCombined)))
    print(f"Fast DDS codec samples={count} sha256={digest}")


def receive(node, window, count, capture):
    from px4_msgs.msg import SensorCombined
    import rclpy
    from rclpy.qos import qos_profile_sensor_data
    from rclpy.serialization import deserialize_message, serialize_message

    strict = os.environ.get("STRICT_WIRE") == "1"

    def record(data, info):
        if strict:
            stamp = inspect_cdr(data)
            msg, raw = deserialize_message(data, SensorCombined), data
        else:
            msg, raw = data, serialize_message(data)
            stamp = inspect_cdr(raw)
        expected = BODY.pack(
            msg.timestamp, *msg.gyro_rad, msg.gyro_integral_dt, msg.accelerometer_timestamp_relative,
            *msg.accelerometer_m_s2, msg.accelerometer_integral_dt, msg.accelerometer_clipping,
            msg.gyro_clipping, msg.accel_calibration_count, msg.gyro_calibration_count)
        if raw != HEADER + expected:
            raise ValueError("CDR differs from generated SensorCombined")
        window.observe(stamp, info["source_timestamp"])
        capture.write(raw)
        print(json.dumps({"imu_cdr": raw.hex()}), flush=True)

    subscription = node.create_subscription(
        SensorCombined, "/fmu/out/sensor_combined", record, qos_profile_sensor_data, raw=strict)
    try:
        deadline = time.monotonic() + 8
        target = window.count + count
        while window.count < target and time.monotonic() < deadline:
            rclpy.spin_once(node, timeout_sec=0.1)
        if window.count < target:
            raise TimeoutError(f"Only {window.count} samples received")
        print(json.dumps(vars(window)), flush=True)
    finally:
        node.destroy_subscription(subscription)


def main():
    import rclpy

    with rclpy.init(), open("imu.cdr", "ab") as capture:
        node = rclpy.create_node("ringil_observer", enable_rosout=False,
                                 start_parameter_services=False)
        try:
            window = Window()
            receive(node, window, 64, capture)
            time.sleep(0.5)
            receive(node, window, 64, capture)
        finally:
            node.destroy_node()


if __name__ == "__main__":
    main()
