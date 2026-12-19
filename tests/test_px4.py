"""Bounds for telemetry from an isolated PX4 simulator."""

import unittest
from px4_observer import Window


class SensorClock(unittest.TestCase):
    def test_rejects_replay_and_unsynchronized_clock_resets(self):
        window = Window()
        for stamp in (4000, 8000, 12000):
            window.observe(stamp, stamp + 45)
        self.assertEqual(window.span_us(), 8000)
        for stamp in (0, 12000, 4000):
            with self.assertRaises(ValueError):
                window.observe(stamp, stamp + 45)
        self.assertEqual(window.span_us(), 8000)

    def test_imu_replay_preserves_sensor_clock_and_order(self):
        from px4_native import dora_input
        replay = dora_input([4000, 8000, 31000])
        self.assertEqual([e.get("data") for e in replay["events"]], [[4000], [8000], [31000], None])
        self.assertEqual(replay["events"][-1]["type"], "Stop")
        with self.assertRaises(ValueError):
            dora_input([4000, 4000])

    def test_requires_continuity_after_router_restart(self):
        from px4_native import verify
        states = [["Continuous"]] * 256
        states[0] = ["First"]
        states[64] = ["Gap"]
        states[192] = ["Gap"]
        with self.assertRaises(ValueError):
            verify(states)
        states[128] = ["Gap"]
        verify(states)

    def test_detects_spurious_gaps_and_unexpected_states(self):
        from px4_native import verify
        states = [["Continuous"]] * 128
        states[0] = ["First"]
        states[64] = ["Gap"]
        for invalid in ("Gap", "First", "Unexpected"):
            states[17] = [invalid]
            with self.assertRaises(ValueError):
                verify(states)
