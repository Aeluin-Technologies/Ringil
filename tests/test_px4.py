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

    def test_streams_boot_times_and_bounds_input(self):
        from px4_native import consume
        seen = []
        messages = ['{"boot_us":4000}\n', "PX4 evidence\n", '{"boot_us":8000}\n']
        evidence, stamps = consume(messages, seen.append)
        self.assertEqual(stamps, [4000, 8000])
        self.assertEqual(stamps, seen)
        self.assertIn("PX4 evidence", evidence)
        for invalid in [0, -5, True, 2 ** 64, 1.5, "12"]:
            import json
            with self.assertRaises(ValueError):
                consume([json.dumps(dict(boot_us=invalid))], seen.append)
        with self.assertRaises(ValueError):
            consume([messages[0], messages[0]], seen.append)

    def test_clock_report_includes_interior_offsets_without_correcting_time(self):
        window = Window()
        for stamp, raw in [(4000, 4000), (8000, 8045), (12000, 11980), (16000, 16000)]:
            window.observe(stamp, raw)
        self.assertEqual(window.last, 16000)
        self.assertEqual(window.last_rmw, 16000)
        self.assertEqual(window.rmw_differences, 2)
        self.assertEqual((window.min_raw_delta, window.max_raw_delta), (-20, 45))
        self.assertEqual(window.span_us(), 12000)

    def test_bad_rmw_time_cannot_advance_either_watermark(self):
        window = Window()
        window.observe(4000, 4050)
        for raw in (0, 4050, 4049, None, False, 2**63, 8500.0):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                window.observe(8000, raw)
            self.assertEqual(window.count, 1)
        window.observe(8000, 8040)
        self.assertEqual((window.min_raw_delta, window.max_raw_delta), (40, 50))

    def test_observer_bounds_diagnostics_and_requires_exact_clock_frames(self):
        from px4_native import consume
        for line in ['{"boot_us":4000,"extra":false}', '{"boot_us":1,"boot_us":2}', 'x' * 65537]:
            with self.assertRaises(ValueError):
                consume([line])
        with self.assertRaises(ValueError):
            consume(["x" * 1024] * 65)
