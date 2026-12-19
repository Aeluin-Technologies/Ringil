"""Enforce the direction of dependencies at the embedded runtime boundary."""

from pathlib import Path
import subprocess
import tomllib
import unittest


def manifest(name):
    return tomllib.loads((Path("crates") / name / "Cargo.toml").read_text())


def runtime_dependencies(package):
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "--package", package, "--edges", "normal",
         "--prefix", "none", "--format", "{p}"], text=True)
    return {line.split()[0] for line in tree.splitlines()}


class RuntimeBoundary(unittest.TestCase):
    def test_workspace_binaries_do_not_link_the_swarm_transport(self):
        for package in ("ringil-bridge", "ringil-perception"):
            names = runtime_dependencies(package)
            with self.subTest(package=package):
                self.assertLessEqual({"ringil-core", "ringil-dora"}, names)
                self.assertFalse({"ringil-communication", "passerelle"} & names)

    def test_workspace_has_one_release_identity_and_lint_policy(self):
        workspace = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]
        self.assertEqual(workspace["package"]["repository"],
                         "https://github.com/Aeluin-Technologies/Ringil")
        for directory in workspace["members"]:
            member = manifest(Path(directory).name)
            self.assertTrue(member["lints"]["workspace"])
            for key in ("repository", "license-file", "edition", "version"):
                self.assertTrue(member["package"][key]["workspace"])
            for key in ("anyhow", "tracing", "serde", "serde_json"):
                for section in ("dependencies", "dev-dependencies"):
                    if key in member.get(section, {}):
                        self.assertEqual(member[section][key], {"workspace": True})

    def test_domain_has_no_transport_or_inference_dependencies(self):
        deps = manifest("ringil-core")["dependencies"]
        self.assertLessEqual({"galadril-ontology", "vision-orchestration"}, deps.keys())
        self.assertFalse(any(name.startswith(("dora", "zenoh", "ort", "ringil-", "ros"))
                             for name in deps))
        for name in ("ringil-bridge", "ringil-perception"):
            with self.subTest(name=name):
                imports = manifest(name)["dependencies"]
                self.assertIn("ringil-core", imports)
                self.assertIn("ringil-dora", imports)
                self.assertNotIn("ringil-bridge", imports)
                self.assertNotIn("ringil-perception", imports)

    def test_resolved_runtime_has_no_middleware_or_ray(self):
        names = runtime_dependencies("ringil-core")
        self.assertLessEqual({"galadril-ontology", "vision-orchestration"}, names)
        forbidden = {"dora", "zenoh", "rcl", "rclrs", "ros2", "rustdds", "ort", "ray", "rdkafka"}
        self.assertFalse({name for name in names if name.split("-")[0] in forbidden})

    def test_galadril_sources_share_an_immutable_upstream_revision(self):
        workspace = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]
        names = {"galadril-ontology", "vision-orchestration", "galadril-telemetry"}
        pins = set()
        for name in names:
            dep = workspace["dependencies"][name]
            self.assertEqual(dep["git"], "https://github.com/Aeluin-Technologies/Galadril.git")
            self.assertRegex(dep["rev"], r"^[0-9a-f]{40}$")
            pins.add(dep["rev"])
        self.assertEqual(len(pins), 1)
        for directory in workspace["members"]:
            member = manifest(Path(directory).name)
            for section in ("dependencies", "dev-dependencies", "build-dependencies"):
                deps = member.get(section, {})
                for key in deps.keys() & names:
                    self.assertTrue(deps[key]["workspace"])
