# Ringil phase one

This is the historical baseline. The [distribution profile](distribution.md)
records the subsequent changes to GOL binding, activation and offline replay.

The deliverable is a local analytics runtime for recorded data and isolated
simulation. **There is no approved flight or production configuration.**
The two offline examples in the [quick start](../README.md#run-locally)
require neither Docker nor a network once the pinned build has completed.

## What runs

| Status | Boundary | Reproducible observation |
| --- | --- | --- |
| Validated locally | Thermal GOL 2.0.0 | `--simulate` accepts 300,000 observations, 100,000 per class. ROS ingress also checks a 250 ms queue deadline. |
| Validated locally | IMU GOL 1.2.0 | `--imu` with the supplied Dora fixture yields First, Continuous, Gap. Zero, out-of-range and duplicate clocks are rejected. |
| Validated locally | Shared admission | [Accelerated replay](qualification.md#two-stream-admission) accepts 319,200 samples in 20 simulated minutes and detects 1,199 gaps. One stream cannot advance the other's watermark. |
| Validated locally | Perception GOL 1.0.0 | [CPU replay](qualification.md#video-replay) exercises FFmpeg, ONNX, ByteTrack and Arrow output over 577 frames. Synthetic weights run in CI. The approved local YOLO26s replay is optional. |
| Validated in isolation | Lyrical → Zenoh → Ringil | Standalone and mixed tests each receive all 30 Float64 messages across three publishers. Mixed mode uses a synthetic IMU input. OTLP is checked on loopback. |
| Experimental | Native PX4 Zenoh → Lyrical → Dora → Ringil | Typed subscription delivered 128 samples with one gap and 384 linked spans. The separate [wire and recovery trials](qualification.md#imu-wire-contract) fail. |
| Reference awaiting qualification | PX4 1.18.0 uXRCE-DDS | Disarmed SIH, progressing IMU and a disconnected client were verified. The v3 client and agent compiled independently. Connected DDS delivery and synchronized time remain untested. |
| Unqualified | Deployments | Linux system builds, Jetson, GPU inference, camera accuracy, Isaac ROS, real-time guarantees, control and fleet operation are outside the evidence. |

One recorded typed run used PX4 `48837227a15fb0e115cdaf6c1315f61d68d02f34`.
Boot time advanced from 3,248,000 to 4,096,000 µs. The offline Fast DDS
codec reproduced the 128 messages with ordered SHA-256
`cbac5a49c71328b1cf49440e46b3f4890c4d19fcb56df91644c1bb964bec7be2`.
This is one run's digest. The simulator generates new timestamps each run.

## Ownership

1. [Domain types](../crates/ringil-core/src/domain.rs) represent measurements,
   units and states. [Application code](../crates/ringil-core/src/application.rs)
   owns replay fences, admission and completion. Galadril's Rust supervisor
   reserves workers. [GOL bindings](../crates/ringil-core/src/gol.rs) use
   Galadril's parser, semantic analysis and scalar contract evaluator.
2. [Ringil Bridge](../crates/ringil-bridge/src) maps received ROS and Dora
   data into those inputs. [Ringil Dora](../crates/ringil-dora/src) supplies
   provenance envelopes and telemetry. Transport choices end here. Dora
   schedules the local graph. No Ray runtime or Galadril service is required.
3. [Perception](../crates/ringil-perception/src) owns the model sessions and
   tracking. It borrows camera data, validates obstacle facts through the core
   and publishes an Arrow batch. Neither analytics binary links the separate
   [swarm protocol](../crates/ringil-communication). PX4 owns all control
   and failsafes.

The [engineering skill](../.agents/skills/ringil-engineering/SKILL.md) covers
test-first changes, trust boundaries, dependency review and performance evidence.
The [workflow](../.github/workflows/build-check.yaml) runs the locked workspace
and coverage gates, evaluates four system derivations and exercises isolated
SIH and Lyrical on ARM64 Linux. Native PX4 trials require manual dispatch.
The strict probes retain failing exit codes. CI performs no deployment.

### Rust API migration

All five crates inherit the [workspace lints](../Cargo.toml). Ringil takes
the complete Clippy table and rustfmt settings from the pinned Galadril
revision. It forbids unsafe code, denies undocumented public APIs and
unexpected configurations, and additionally bans thread sleeps and
Tokio channel blocking calls. See the [checks](../README.md#rust-quality-checks).

`Reading::new` and `ImuStamp::new` expose `SampleError` so callers can
distinguish temperature, source time, queue age and boot time failures.
`FrameBuilder::new(id)?` now propagates pre-epoch and unrepresentable
timestamps. Callers must handle the result before setting the payload.

## Remaining work and exit criteria

| Area | Debt and evidence needed to close it |
| --- | --- |
| GOL extraction | Phase one used a local projection into the portable decoder. The [shared binding API](distribution.md#ownership) now replaces that projection and the default core no longer enables the archive feature. |
| Pipeline semantics | Local effects are limited to analytics outputs. A restart loses watermarks and reservations. Before distributed use, qualify durable replay, cancellation, authority and revocation. Published GOLC generations, tenant identity and authorized exchange require upstream Registry and policy evidence. Local hashes alone grant no rights. |
| Transport interchange | The core accepts typed samples. No live DDS source is shipped. Pin the v3 client and agent in a reproducible build, verify the type hash and clock domain, then exercise agent loss and recovery. Never feed an agent-adjusted epoch to the boot-time port. |
| Native Zenoh | Resolve the 76-byte raw payload against the 52-byte contract upstream and demonstrate recovery after router loss. Repeat both strict probes and test clock drift and reboot. Keep the EKF2 limitation explicit. |
| Dependencies and CI | Preserve expiring PX4 artifacts and rotating ROS packages by digest. Test the deployment RMW 0.10.8 against the 0.10.9 trial and revisit Dora's Kilted feature and the prerelease Rust ORT binding. Build all Linux closures and run systemd under the intended sandbox. |
| Dependency security | Both Cargo locks retain `lz4_flex` 0.10.0 through Zenoh. Treat [RUSTSEC-2026-0041](https://rustsec.org/advisories/RUSTSEC-2026-0041) as a deployment blocker. Require a compatible corrected transport in both locks and check the deployed binaries. See the [dependency review](qualification.md#dependency-review). |
| Quality and telemetry | Compare the 16 functions in the local 10–30 CRAP band with the CI JSON report. Prioritize event loop failures and camera error paths. Coverage uses executable lines and includes inline tests. Branch coverage, mutation testing, automated duplication analysis and prolonged collector loss remain open. |
| Safety and security | Preserve independent control through stalls and restarts. Demonstrate authenticated publishers, transport authorization, key rotation and fleet isolation before any network integration. Validate the EFI stop policy, recovery and provisioning on an isolated bench. |
| Hardware and performance | Review model and SDK redistribution rights, GPU ABI, sustained CPU/GPU memory, thermal and power limits, real camera calibration and accuracy. Measure allocation jitter and end-to-end latency under saturation. Current logical worker budgets exclude other processes. |

See the [qualification record](qualification.md) for measurements, artifact
pins, exact commands, component choices and [release gates](qualification.md#release-gates).
