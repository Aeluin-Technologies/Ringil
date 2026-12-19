"""Dora 1.2 records Arrow payloads but omits custom metadata in JSONL."""

import unittest
from lyrical import verify


class Lyrical(unittest.TestCase):
    def test_requires_ordered_transitions_across_restart(self):
        def sample(state):
            return dict(id="thermal_state", data=[state])

        samples = list(map(sample, ["Cold"] * 10 + ["Nominal"] * 10 + ["Hot"] * 10))
        verify(samples)
        for bad in ([], samples[:-1], samples[::-1], [dict(samples[0], id="other"), *samples]):
            with self.assertRaises(ValueError):
                verify(bad)

    def test_requires_all_ten_readings_from_each_publisher(self):
        rows = [dict(id="thermal_state", data=[state])
                for state in ("Cold", "Nominal", "Hot") for _ in range(10)]
        verify(rows)
        for partial in (rows[1:], [*rows[:11], *rows[12:]], [*rows, rows[-1]]):
            with self.assertRaises(ValueError):
                verify(partial)

    def test_otlp_endpoint_cannot_change_host_or_import_credentials(self):
        from lyrical import local_telemetry
        self.assertEqual(local_telemetry(None), {})
        self.assertEqual(local_telemetry(5819), {
            "OTEL_EXPORTER_OTLP_ENDPOINT": "http://127.0.0.1:5819",
            "RUST_LOG": "info",
        })
        for port in (0, 65536, -1, "1@example.com", True):
            with self.assertRaises(ValueError):
                local_telemetry(port)

    def test_combined_observer_checks_both_streams_without_confusing_clocks(self):
        from lyrical import combined_inputs, verify_combined
        events = combined_inputs()["events"]
        self.assertEqual(len([e for e in events if e.get("id") == "tick"]), 300)
        self.assertEqual(len([e for e in events if e.get("id") == "sensor_combined_cdr"]), 6)
        self.assertEqual(events[-1]["type"], "Stop")
        offsets = [e["time_offset_secs"] for e in events]
        self.assertTrue(all(b > a for a, b in zip(offsets, offsets[1:])))
        thermal = [dict(id="thermal_state", data=[state])
                   for state in ("Cold", "Nominal", "Hot") for _ in range(10)]
        imu = [dict(id="continuity", data=[state]) for state in ("First", "Continuous", "Gap")]
        rows = [*thermal[:5], *imu[:2], *thermal[5:], imu[2]]
        verify_combined(rows)
        for bad in (rows[:-1], rows[1:], [*rows, imu[0]], [*rows, dict(id="other", data=["Gap"])],
                    [*thermal, *imu[::-1]]):
            with self.assertRaises(ValueError):
                verify_combined(bad)
