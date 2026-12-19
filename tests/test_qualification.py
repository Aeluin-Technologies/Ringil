"""Regression tests for the flight boundary and simulation evidence."""

import ast
from pathlib import Path
import unittest
from xml.etree import ElementTree

from sitl import verify


class Qualification(unittest.TestCase):
    def test_px4_launcher_keeps_simulation_off_host_networks(self):
        from unittest.mock import patch
        import sitl
        with patch("sitl.subprocess.run") as run, patch("sitl.logging"):
            run.return_value.stdout = Path("tests/fixtures/sih.txt").read_text()
            sitl.main()
        command = run.call_args.args[0]
        self.assertEqual(command[command.index("--network") + 1], "none")
        self.assertEqual(command[command.index("--cap-drop") + 1], "ALL")
        self.assertRegex(sitl.IMAGE, r"@sha256:[0-9a-f]{64}$")
        self.assertFalse({"--privileged", "--device", "--mount", "-v", "-p", "--publish"}
                         .intersection(command))
        for path in Path("infrastructure").rglob("*compose*.y*ml"):
            self.assertNotIn("px4", path.read_text().lower(), str(path))

    def test_sitl_requires_live_disarmed_telemetry(self):
        log = Path("tests/fixtures/sih.txt").read_text()
        self.assertEqual(verify(log), (148000, 904000))
        for old, new in [
            ("Running, disconnected", "Running, connected"),
            ("127.0.0.1", "10.0.0.1"),
            ("timesync converged: false", "timesync converged: true"),
            ("904000", "148000"),
            ("Disarmed", "Armed"),
            ("arming_state: 1", "arming_state: 2"),
            ("failsafe: False", "failsafe: True"),
            ("Exiting NOW.", ""),
            ("1.18.0", "1.17.0"),
        ]:
            with self.subTest(field=old), self.assertRaises(ValueError):
                verify(log.replace(old, new))

    def test_bringup_has_no_control_components(self):
        root = Path("ros2/src/ringil_bringup")
        manifest = ElementTree.parse(root / "package.xml").getroot()
        self.assertEqual(manifest.attrib["format"], "3")
        deps = {d.text for d in manifest.findall("exec_depend")}
        self.assertEqual(deps, {"ament_index_python", "rclcpp_components",
                                "launch", "launch_ros", "isaac_ros_cuvslam"})
        launches = list(root.glob("launch/*.launch.py"))
        self.assertEqual(len(launches), 1)
        tree = ast.parse(launches[0].read_text())
        packages = [ast.literal_eval(k.value) for k in ast.walk(tree)
                    if isinstance(k, ast.keyword) and k.arg == "package"]
        self.assertCountEqual(packages, ["isaac_ros_cuvslam", "rclcpp_components"])
