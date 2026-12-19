"""Contract checks for the local Dora SIH run."""

import unittest
from live import verify_live


class DoraObserver(unittest.TestCase):
    def test_requires_exact_clock_digest_and_transition(self):
        stamps = [4000, 8000, 28000, 32000]
        from px4_observer import BODY, HEADER
        samples = [HEADER + BODY.pack(t, 1, -2, 3, 3000, -50, 4, -5, 6, 4000, 1, 0, 2, 3)
                   for t in stamps]
        digest = "a" * 64
        rows = [dict(boot_us=t, source_sha256=digest, state=state,
                     acceleration_time_us=t-50, gyro_rad_s=[1., -2., 3.],
                     acceleration_m_s2=[4., -5., 6.], gyro_integration_us=3000,
                     acceleration_integration_us=4000, acceleration_clipping=1,
                     gyro_clipping=0, acceleration_calibration=2, gyro_calibration=3, clipped=True)
                for t, state in zip(stamps, ("First", "Continuous", "Gap", "Continuous"))]
        verify_live(samples, rows, digest)
        for key in rows[2]:
            altered = [*rows[:2], dict(rows[2], **{key: None}), rows[3]]
            with self.subTest(key=key), self.assertRaises(ValueError):
                verify_live(samples, altered, digest)
        for key, value in (("boot_us", 8000), ("state", "Continuous"), ("gyro_rad_s",[1., 2., 3.]),
                           ("source_sha256", "b" * 64), ("clipped", False), ("gyro_clipping", False)):
            altered = [*rows[:2], dict(rows[2], **{key: value}), rows[3]]
            with self.assertRaises(ValueError):
                verify_live(samples, altered, digest)
        with self.assertRaises(ValueError):
            verify_live(samples, rows[:-1], digest)
        with self.assertRaises(ValueError):
            verify_live([], [], digest)

    def test_scoped_discovery_preserves_daemon_assigned_loopback_links(self):
        from live import environment
        from pathlib import Path
        import json
        env = environment(Path("/tmp"))
        self.assertNotIn("ZENOH_CONFIG", env)
        self.assertEqual(env["DORA_ZENOH_MULTICAST"], "off")
        overlay = json.loads(Path(env["DORA_ZENOH_CONFIG_OVERLAY"]).read_text())
        self.assertEqual(overlay, {"scouting": {"gossip": {"enabled": False},
                                                 "multicast": {"enabled": False}}})

    def test_refuses_unverified_daemon_before_execution(self):
        import tempfile
        from pathlib import Path
        from live import checked_cli
        with tempfile.TemporaryDirectory() as work:
            malicious = Path(work) / "dora"
            malicious.write_text("#!/bin/sh\nexit 0\n")
            malicious.chmod(0o700)
            with self.assertRaises(ValueError):
                checked_cli(malicious)

    def test_trace_collector_is_loopback_only(self):
        from pathlib import Path
        from unittest.mock import patch
        from live import environment
        with patch.dict("os.environ", {"OTEL_EXPORTER_OTLP_ENDPOINT": "http://outside",
                                       "OTEL_EXPORTER_OTLP_HEADERS": "secret"}, clear=True):
            self.assertNotIn("OTEL_EXPORTER_OTLP_ENDPOINT", environment(Path("/tmp")))
            env = environment(Path("/tmp"), 4281)
            self.assertEqual(env["OTEL_EXPORTER_OTLP_ENDPOINT"], "http://127.0.0.1:4281")
            self.assertNotIn("OTEL_EXPORTER_OTLP_HEADERS", env)
        for port in (0, 65536, -1, "1@example.com"):
            with self.assertRaises(ValueError):
                environment(Path("/tmp"), port)
