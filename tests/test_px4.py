"""Bounds for telemetry from an isolated PX4 simulator."""

import json
import struct
import unittest

from px4_observer import BODY, HEADER, Window


def sample(stamp):
    return HEADER + BODY.pack(stamp, 1, 2, 3, 4000, 0, 4, 5, 6, 4000, 0, 0, 0, 1)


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
        samples = [sample(t) for t in (4000, 8000, 31000)]
        replay = dora_input(samples)
        self.assertEqual([e.get("data") for e in replay["events"]], [*map(list, samples), None])
        self.assertEqual(replay["events"][-1]["type"], "Stop")
        with self.assertRaises(ValueError):
            dora_input([sample(4000)] * 2)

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
        messages = ['{"imu_cdr":"' + sample(t).hex() + '"}\n' for t in (4000, 8000)]
        messages.insert(1, "PX4 evidence\n")
        evidence, samples = consume(messages, seen.append)
        self.assertEqual(samples, [sample(4000), sample(8000)])
        self.assertEqual(samples, seen)
        self.assertIn("PX4 evidence", evidence)
        for invalid in [0, -5, True, 2 ** 64, 1.5, "12"]:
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

    def test_receives_exact_sensor_combined_cdr_without_clock_conversion(self):
        from px4_observer import inspect_cdr
        from px4_native import consume

        def frame(first=1.5, dt=4000, offset=-50, mask=2):
            return b"\0\1\0\0" + struct.pack(
                "<Q3fIi3fI4B", 4000, first, -0.5, 0, dt, offset, -1, 0, 9.5, 3000, mask, 4, 1, 2)
        payload = frame()
        self.assertEqual(inspect_cdr(payload), 4000)
        seen = []
        log, samples = consume(['{"imu_cdr":"' + payload.hex() + '"}\n'], seen.append)
        self.assertEqual(log, "")
        self.assertEqual(samples, [payload])
        self.assertEqual(seen, samples)
        for bad in [payload[:-1], payload + b'\x00', bytes(4) + payload[4:],
                    frame(first=float("nan")), frame(dt=0), frame(offset=2**31 - 1),
                    frame(offset=-4000), frame(mask=8)]:
            with self.assertRaises(ValueError):
                consume(['{"imu_cdr":"' + bad.hex() + '"}\n'], seen.append)
        self.assertEqual(seen, [payload])

    def test_dds_cross_check_requires_the_exact_capture_and_codec(self):
        from px4_observer import verify_codec
        frames = [sample(t) for t in (4000, 8000, 12000)]
        verify_codec(frames, 3, lambda raw: raw)
        for invalid in [frames[:-1], [*frames, sample(16000)], frames[::-1]]:
            with self.assertRaises(ValueError):
                verify_codec(invalid, 3, lambda raw: raw)
        with self.assertRaises(ValueError):
            verify_codec(frames, 3, lambda raw: raw[:-1] + b"\x00")

    def test_recovery_requires_independent_evidence_from_router_and_simulator(self):
        from px4_native import verify_recovery
        log = """[commander] Disarmed
    timestamp: 1000 (0.000 seconds ago)
replacement accepting before
replacement accepting after
    timestamp: 12000 (0.000 seconds ago)
[commander] Disarmed
Exiting NOW.
"""
        self.assertEqual(verify_recovery(log, 4000, 8000), (1000, 12000))
        for marker in ("replacement accepting before", "replacement accepting after",
                       "[commander] Disarmed", "Exiting NOW.", "timestamp: 12000"):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                verify_recovery(log.replace(marker, ""), 4000, 8000)
        for before, after in ((4000, 12000), (1000, 8000), (1000, 0)):
            with self.assertRaises(ValueError):
                verify_recovery(log.replace("1000 ", str(before)+" ").replace("12000 ", str(after)+" "),
                                4000, 8000)
