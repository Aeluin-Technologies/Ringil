"""Receive-only PX4 SensorCombined probe for the isolated Lyrical simulation."""

from dataclasses import dataclass
import json
import math
import time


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


def receive(node, window, count):
    from px4_msgs.msg import SensorCombined
    import rclpy
    from rclpy.qos import qos_profile_sensor_data

    def record(msg, info):
        if not all(map(math.isfinite, (*msg.gyro_rad, *msg.accelerometer_m_s2))):
            raise ValueError("Non-finite IMU sample")
        window.observe(msg.timestamp, info["source_timestamp"])
        print(json.dumps({"boot_us": msg.timestamp}), flush=True)

    subscription = node.create_subscription(
        SensorCombined, "/fmu/out/sensor_combined", record, qos_profile_sensor_data)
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

    with rclpy.init():
        node = rclpy.create_node("ringil_observer", enable_rosout=False,
                                 start_parameter_services=False)
        try:
            window = Window()
            receive(node, window, 64)
            time.sleep(0.5)
            receive(node, window, 64)
        finally:
            node.destroy_node()


if __name__ == "__main__":
    main()
