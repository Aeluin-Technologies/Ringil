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
    def test_embedded_core_uses_checked_compiler_and_external_workloads(self):
        root = Path("crates/ringil-core")
        self.assertFalse((root / "ontology").exists())
        self.assertNotIn("Contract::decode", (root / "src/gol/contract.rs").read_text())
        self.assertNotIn("tough", manifest("ringil-core")["dependencies"])
        self.assertIn("tough", manifest("ringil-bridge")["dependencies"])
        self.assertEqual(manifest("ringil-core")["features"]["default"], [])
        for name in ("telemetry", "perception", "imu"):
            self.assertTrue((Path("tests/fixtures/gol") / (name + ".gol")).is_file())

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

    def test_rust_policy_covers_public_contracts_and_runtime_hazards(self):
        policy = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["lints"]
        required = {
            "rust": """missing_docs unsafe_code unsafe_op_in_unsafe_fn unused_must_use
                unexpected_cfgs unfulfilled_lint_expectations""",
            "rustdoc": "broken_intra_doc_links bare_urls",
            "clippy": """allow_attributes allow_attributes_without_reason as_ptr_cast_mut
                await_holding_invalid_type await_holding_lock await_holding_refcell_ref
                bool_to_int_with_if borrow_as_ptr case_sensitive_file_extension_comparisons
                cast_possible_truncation cast_possible_wrap cast_ptr_alignment cast_sign_loss
                cast_slice_different_sizes checked_conversions clone_on_copy clone_on_ref_ptr
                cloned_instead_of_copied dbg_macro disallowed_methods disallowed_types
                expect_used expl_impl_clone_on_copy fn_to_numeric_cast_any implicit_clone
                indexing_slicing inefficient_to_string invalid_upcast_comparisons large_enum_variant
                large_stack_arrays large_stack_frames let_underscore_must_use lossy_float_literal
                mem_forget missing_errors_doc missing_panics_doc missing_safety_doc
                mixed_read_write_in_expression mutex_atomic needless_pass_by_value panic
                ptr_as_ptr rc_buffer rc_mutex redundant_clone redundant_iter_cloned
                rest_pat_in_fully_bound_structs string_slice todo transmute_ptr_to_ptr
                transmute_ptr_to_ref undocumented_unsafe_blocks unimplemented unwrap_in_result unwrap_used""",
        }
        self.assertEqual(policy["clippy"]["all"], {"level": "deny", "priority": -1})
        self.assertEqual(policy["rust"]["unsafe_code"], "forbid")
        for tool, rules in required.items():
            missing = {rule for rule in rules.split()
                       if policy[tool].get(rule) not in ("deny", "forbid")}
            self.assertEqual(missing, set(), tool)
        config = tomllib.loads(Path("clippy.toml").read_text())
        methods = {row["path"] for row in config["disallowed-methods"] if row["reason"]}
        self.assertLessEqual({"std::thread::sleep", "std::sync::mpsc::channel",
                              "tokio::sync::mpsc::Receiver::blocking_recv",
                              "tokio::sync::mpsc::Sender::blocking_send",
                              "tokio::sync::mpsc::unbounded_channel", "std::env::set_var",
                              "std::env::remove_var", "std::os::unix::process::CommandExt::pre_exec"},
                             methods)
        types = {row["path"] for row in config["disallowed-types"] if row["reason"]}
        self.assertLessEqual({"std::sync::mpsc::Sender", "tokio::sync::mpsc::UnboundedSender",
                              "tokio::sync::mpsc::UnboundedReceiver"}, types)
