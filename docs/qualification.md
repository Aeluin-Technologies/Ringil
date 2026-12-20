# Qualification record · 19 December 2026

Keep Lyrical. Retain uXRCE-DDS as the reference to qualify.
Keep native Zenoh experimental. Neither profile is approved for hardware.
All flight experiments used a single disarmed, software-only PX4 SIH instance.
See the [phase report](phase-one.md) for these experiments and the
[distribution profile](distribution.md) for the subsequent signed replay.

## Reproduction

Run the standard Nix tests in the [quick start](../README.md) first. Use
Docker with ARM64 Linux images. The native experiment additionally requires
the GitHub CLI with read access to public Actions artifacts. Run the scripts
sequentially from the repository root with the default Cargo target directory.
The first run creates a private `target/ros-cache` for verified downloads.
Staging archives live in per-run temporary directories. Remove a partial
download before retrying. The scripts reject linked or shared cache directories.

```sh
python3 -B tests/sitl.py
python3 -B tests/lyrical.py
python3 -B tests/lyrical.py --combined
RINGIL_TRACE_LYRICAL=1 nix run .#test --accept-flake-config
python3 -B tests/live.py
nix run .#test --accept-flake-config -- --trace-sih
python3 -B tests/px4_native.py
python3 -B tests/px4_native.py --strict-wire
python3 -B tests/px4_native.py --router-restart
```

[live.py](../tests/live.py) verifies the archive and executable for
[Dora CLI 1.2.0](https://github.com/dora-rs/dora/releases/tag/v1.2.0)
on ARM64 Darwin or Linux. It accepts a verified `target/ros-cache/dora` or obtains
the pinned archive with `gh`. Two Unix sockets in a private directory carry
52-byte SensorCombined messages to the source and receive results from the observer. The
[simulation adapter](../crates/ringil-bridge/examples/sih.rs) has no Docker,
ROS or flight controller interface. The standard test app builds it with
the bridge. Use the normal uninstrumented binaries for timing runs.

The final two commands currently **fail**. Run each independently. On manual
dispatch CI attempts both trials and fails if either does. Missing artifacts and changed checksums are
errors. Network access is required for acquisition. The simulator containers
use `--network none`, no host mounts, no exported ports, dropped capabilities,
no new privileges, and memory and PID limits. Lyrical's temperature trial
uses a transient host loopback socket and Docker stdio to connect to the
container router. The PX4 trial sends bounded telemetry and diagnostics back to the
host through Docker stdio. Use an isolated test host. Local peers are not authenticated by this
setup. No hardware, fleet network or Galadril link belongs in this test.

## PX4 release and upstream comparison

The [v1.18.0 release](https://github.com/PX4/PX4-Autopilot/releases/tag/v1.18.0)
resolves to `935addf1d6bec6e955b155494a52e7eb4b750eb3`.
The [inspected main revision](https://github.com/PX4/PX4-Autopilot/compare/935addf1d6bec6e955b155494a52e7eb4b750eb3...5e6c9a650aff1c8992cd6328a201c24dd2121334)
had 2,177 commits ahead and 235 behind. The branches diverged. The comparison
is not a linear changelog.

- The pinned 1.18.0 ARM64 container in [sitl.py](../tests/sitl.py) has
  the uXRCE client. The native Zenoh command was unavailable in this image.
- The [main startup script](https://github.com/PX4/PX4-Autopilot/blob/5e6c9a650aff1c8992cd6328a201c24dd2121334/ROMFS/px4fmu_common/init.d-posix/rcS)
  selects `PX4_ROS2_MIDDLEWARE=uxrce_dds|zenoh|none`. The SITL board
  enables both clients and Zenoh publication overrides. The Zenoh module
  defaults to type hashes and experimental RMW liveliness. The locator
  can be set with `PX4_ZENOH_LOCATOR`.
- The executable tested was the upstream ARM64 package from
  [PX4 Actions run 50349891704](https://github.com/PX4/PX4-Autopilot/actions/runs/50349891704),
  artifact 17250908168, commit `48837227a15fb0e115cdaf6c1315f61d68d02f34`.
  [px4_native.py](../tests/px4_native.py) checks the ZIP, package and
  runtime Git revision. No patch or fork was applied. The SITL board,
  both topic maps, Zenoh publisher, SensorCombined and BatteryStatus
  sources matched the inspected tip. This comparison does not imply
  binary equivalence to the tip.
- The [ROS image and two RMW packages](../tests/lyrical.py), [Ubuntu
  dependencies](../tests/ubuntu-arm64.sha256) and [px4_msgs](https://github.com/PX4/px4_msgs/tree/e0aa3ab6a4415c6208d700256f9dd839982bd7a7)
  are pinned by digest or commit and checksums. Only SensorCombined is
  generated. GitHub artifacts expire and apt repositories rotate. Preserve
  the checked files and images in a controlled cache for later replay.
  This is a verified binary experiment, not a reproducible PX4 source build.

## Measurements and interpretation

| Boundary | Evidence | Limit |
| --- | --- | --- |
| uXRCE-DDS reference | 1.18.0 reported the UDP client running, disconnected from 127.0.0.1 port 8888, time sync false. IMU advanced from 3,440,000 to 5,496,000 µs. Disarmed, failsafe false, clean exit. | No agent, no DDS-to-ROS delivery. A preflight heading warning appeared in diagnostics. |
| Lyrical to Ringil | Three independent 10 Hz Float64 publishers at −25, 18 and 64 °C produced 30 outputs in order, Cold → Nominal → Hot, including publisher recreation. | Real ROS and Zenoh, Dora integration harness with 20 Hz ticks. No deployed Dora daemon. |
| PX4 native Zenoh | Two sets of 64 finite IMU readings, interrupted by subscription removal for 0.5 s of host time. On one replay the source advanced from 3,708,000 to 4,048,000 µs across the interruption. One gap, then continuous. Disarmed at both checks. | Live PX4 → router → Lyrical, followed by ordered Dora replay into the Rust pipeline. Independent of the live test below. |
| Live SIH and Dora | 128 live samples through the Lyrical observer and three local processes. Verified provenance and continuity for every response. | Checks every typed SensorCombined field through the output observer. Direct forwarding of native wire bytes remains unqualified. |
| Router replacement | Terminated the router, waited 1 s, restarted it, waited 2 s and started a fresh observer. All five runs returned zero samples during the next 8 s. | Recovery within the deadline failed. Root cause and longer-term recovery are unknown. |
| Saturation | In-process Zenoh test injected malformed CDR and 64 readings without draining a depth-one queue. One error and 63 evictions, latest retained. Two subsequent samples forced one more eviction. The queued survivor expired after the publisher stopped. After 30 ms of silence, a replacement delivered a valid sample. | Independent of the router-restart test. No radio or hardware fault injected. |

### Thermal admission and publisher loss

The ROS adapter exposes a receive-only subscription. The independent
[test publisher](../crates/ringil-bridge/tests/transport.rs) supplies the
expected domain, DDS name, key and REP-2016 hash. Its final queued reading
at source timestamp 501 was held for at least 260 ms, then submitted to
Dora before a replacement publisher's fresh reading at timestamp 65.
Only the latter produced an event. The rejected sample could not advance
the source watermark. A previously accepted source time still fences replay.

The [telemetry ontology](../tests/fixtures/gol/telemetry.gol)
moves to 2.0.0. `OperationalConstraint.queue_age_ns` replaces the unused
`max_age_ms` input. The compiled `BoundedAge` invariant admits up to
250,000,000 ns inclusive. This simulation choice tolerates five nominal
50 ms timer periods. Tests change the GOL bound, reject a missing constraint
and check the boundary to one nanosecond. The receiver measures monotonic
time from entry into the Float64 decoder to dequeue. This excludes earlier
transport delays, processing and delivery to downstream consumers. It
provides no guarantee about the age of the source measurement.

With `RINGIL_TRACE_LYRICAL=1`, the local gRPC collector received 300
`ringil.thermal.tick` spans. The `ringil.thermal.queue_age` histogram
recorded 30 observations from 2.449 to 53.895 ms. The test requires all
ten outputs in each state and checks the histogram against the GOL limit.
Dora outputs include the constraint's `SymbolRef` in `constraint_owner`
and the measured `queue_age_ns`. The Dora JSONL recorder omits metadata,
so this experiment verifies output states and OTLP measurements only.

### Two-stream admission

`ringil-bridge --combined` admits both the thermal and inertial contracts
before starting the Dora loop. The [controller](../crates/ringil-core/src/application.rs)
owns the Galadril supervisor and the two private worker identities.
Each worker reserves 250 millicores and 64 MiB from a common 500 millicore,
128 MiB controller budget. This is a logical simulation budget for these
two in-process workers. There is no global accounting across processes,
inference workers or operating system services. No production service
was switched to this mode.

A reservation precedes synchronous compilation. If compilation fails,
the controller retires that generation and confirms it stopped before
reuse. A successful worker remains reserved until the controller exits.
A second admission of the same stream fails without resetting its clock.
Tests reject a second worker at 499 millicores or 128 MiB less one byte
and confirm that the first worker still accepts samples. Each sample
settles its own ticket, including on contract rejection. A rejected IMU
observation leaves the thermal watermark intact and cannot conceal a gap.

In the combined Lyrical test, three real Float64 publishers run alongside
six synthetic SensorCombined inputs from the [Dora fixture](../crates/ringil-bridge/tests/fixtures/imu.json).
The schedule interleaves them with 300 timer events over 15 seconds.
Only the Dora event offsets change. The sensor timestamps are preserved.
The local OTLP test observed 30 thermal outputs with queue ages between
0.093 and 51.113 ms. The IMU produced First, Continuous and Gap.
The collector checked six IMU spans, three rejected samples, a clipped
reading, one gap and one malformed trace carrier. The separate process
test verifies that IMU processing continues without a thermal publisher.
This test uses Dora's integration harness. The real PX4 trial below runs
with the IMU input alone.

One mixed replay during a concurrent build produced 28 of 30 thermal
outputs and failed the ordering check. An isolated rerun delivered 30 of
30 in each mode, with 0.723–49.456 ms of local queue time in mixed mode.
The cause of the two missing outputs was not established. The depth-one
mailbox and 250 ms deadline are unchanged. Delivery under host contention
remains unqualified.

The [offline replay](../crates/ringil-core/src/simulation.rs) advances
20 minutes of sensor time without sleeping. It schedules thermal samples
at 20 Hz and IMU samples at 250 Hz, omitting the last four IMU packets
of each second. Across 295,200 accepted IMU samples, 1,199 gaps are
observable because the final outage has no following sample. All 24,000
thermal observations arrived, with 8,000 in each class. The test verifies
the exact counts on every run. Each loop allocates the timing buffers
before starting the clock and sorts after stopping it.

```sh
cargo test --workspace --locked --offline --test stream shared_runtime -- --nocapture
```

Three unoptimized ARM64 Darwin runs of the resulting test executable
under `/usr/bin/time -l` measured the following per-call latencies in
microseconds. The columns give p50, p95 and p99. Peak RSS covers the test
process including timing buffers. These measurements exclude middleware,
CPU quota enforcement and scheduling at real sensor rates.

| Loop (s) | Thermal (µs) | IMU (µs) | User CPU (s) | Peak RSS (bytes) |
| ---: | --- | --- | ---: | ---: |
| 2.029 | 3.334 / 3.666 / 4.708 | 6.375 / 6.916 / 8.958 | 2.05 | 15,761,408 |
| 2.056 | 3.334 / 3.625 / 4.750 | 6.375 / 6.833 / 9.042 | 2.06 | 15,794,176 |
| 2.032 | 3.334 / 3.583 / 4.709 | 6.375 / 6.792 / 8.959 | 2.04 | 15,745,024 |

### Live IMU and Dora

The live test uses the [local daemon](https://dora-rs.ai/dora/operations/cli)
with no coordinator. The first run replaced Dora's configuration wholesale
and triggered fallback to daemon routing. The current discovery overlay
disables multicast and gossip while preserving the explicit loopback links
assigned by Dora. A socket snapshot of the three nodes during a run showed
only IPv4 loopback endpoints. The PX4 router runs in its own network namespace.
The Nix service uses the same overlay and mounts its immutable graph inside
the writable runtime directory. Its systemd unit has only been checked statically.

In an earlier clock-only trial the probe reported 2,276,000 µs before removing the
subscription and 2,628,000 µs after restoring it. The bridge reported
exactly one gap. All three Dora processes exited successfully. The source
link used the reliable daemon path after its direct startup handshake
timed out. Direct peer delivery is not guaranteed. The measured round trip
from the local Unix socket write through the source, bridge, observer and
JSON response was 0.355 ms at p50, 0.730 ms at p95 and 1.748 ms at p99
over 128 samples. The test allows one outstanding request. Timing excludes
PX4, ROS, container output buffering and physical transport. It provides
no estimate of peak throughput or one-way sensor latency.

The `--trace-sih` run starts a transient OTLP/gRPC collector on an
OS-assigned IPv4 loopback port. It repeats the live trial with an explicit
endpoint and checks the parent IDs received from the source, bridge and
observer. It never imports ambient OTLP credentials or external endpoints
into the dataflow. The trace starts at the Unix socket reader. It covers
neither the ROS subscriber nor PX4. With export enabled, each trial delivered
128 local round trips, one GOL gap and all 384 expected spans. The Nix trials
with identity checks verified that every source trace ID was distinct.

| Trial | p50 (ms) | p95 (ms) | p99 (ms) |
| --- | ---: | ---: | ---: |
| Initial gRPC capture | 0.818 | 1.936 | 3.008 |
| Nix with trace identity checks | 0.761 | 1.761 | 3.738 |
| Nix with per-message clock checks | 0.733 | 2.008 | 3.795 |
| Nix after core extraction | 0.748 | 1.751 | 4.035 |
| Nix with full IMU samples and two GOL contracts | 0.889 | 1.641 | 3.853 |
| Full IMU and OTLP with a subsequent Fast DDS codec check | 0.865 | 2.154 | 3.371 |
| Full IMU after sharing loopback OTLP setup with Lyrical | 0.793 | 6.343 | 8.805 |
| IMU alone after controller and event loop consolidation | 0.896 | 1.873 | 3.213 |
| Phase one closeout with the separated GOL bindings | 0.685 | 2.259 | 4.423 |
| Checked numeric conversions and strict workspace lints | 1.257 | 2.857 | 5.612 |

Scheduling varied between trials. Their difference does not isolate exporter cost.

### IMU wire contract

The pinned [SensorCombined definition](https://github.com/PX4/px4_msgs/blob/e0aa3ab6a4415c6208d700256f9dd839982bd7a7/msg/SensorCombined.msg)
maps to a fixed 48-byte body preceded by a four-byte little-endian CDR
header. The test verifies the generated ROS identity before starting PX4.
Two independent raw trials (the initial probe and `--strict-wire`)
observed **76 bytes** on the first raw sample in Lyrical. Both stopped
before any raw payload crossed the simulation boundary. The pinned
[uORB publisher](https://github.com/PX4/PX4-Autopilot/blob/48837227a15fb0e115cdaf6c1315f61d68d02f34/src/modules/zenoh/publishers/uorb_publisher.hpp)
passes `os.m_size` to publish after initializing it with a safety margin.
This is consistent with the size discrepancy. The extra bytes have no
contract here. Ringil never truncates the wire frame or infers fields
from the excess. Native forwarding is blocked pending upstream resolution
and a successful repeat of the strict check.

For the typed trial, the ROS subscriber receives a generated `SensorCombined`
object. Lyrical serializes it and the probe independently checks every
field against that representation before releasing 52 bytes per sample.
The [Dora input](../crates/ringil-bridge/src/imu.rs) accepts only
`sensor_combined_cdr` with that exact non-null UInt8 length and the pinned
`ros_type_hash`. It uses Dora's CDR decoder. It rejects the relative-time
sentinel, arithmetic overflow and either timestamp outside the positive
signed metadata range before committing a sample. Applying the message's
signed accelerometer offset recovers its own sampling time in the same
boot epoch. It does not convert clocks or supply EKF2 inputs.

The [GOL rules](../tests/fixtures/gol/imu.gol) require positive
integration windows and three-bit clipping masks. The Rust domain rejects
nonfinite axes. One worker ticket covers sample checks, clipping and gap
evaluation. Invalid facts leave the accepted timestamp unchanged. A clipped
measurement remains visible as a diagnostic and increments
`ringil.imu.clipped`. All 64 mask pairs and modified GOL predicates were
tested. The observer checks `gol_owner`, `sample_owner`, source digest,
both sensor times, six axes, two integration periods, masks, calibration
counters, derived clipping and continuity against every source frame.

In the latest replacement trial a new observer received zero samples
during the eight-second window. The replacement process was running
and accepted TCP connections on 127.0.0.1:7447 before and after the
window. Independent uORB readings advanced from 2,076,000 to 17,724,000 µs,
bracketing the original 128 samples (2,904,000 to 3,752,000 µs).
Both PX4 status checks reported disarmed and the simulator shut down
cleanly. The failed observation remains a failed test. An open TCP port
does not establish that the PX4 session, discovery or routing recovered.

The full uninstrumented trial saw boot times from 3,396,000 to 4,236,000 µs.
The 64th and 65th samples were 3,648,000 and 3,984,000 µs. A single gap
was followed by continuity. Local round trips were 0.753, 1.767 and
5.422 ms at p50, p95 and p99. All 128 RMW source timestamp integers matched
the boot numbers, as they did in the separate OTLP run (3,412,000 to
4,256,000 µs). The earlier table's first four timing trials used only
timestamps. The two payload sizes and validations differ.

After PX4 exited, the same ARM64 Lyrical image loaded `rmw_fastrtps_cpp`
9.4.10 with Fast DDS 3.6.2 and Fast CDR 2.3.6. Its offline codec decoded
and re-encoded all 128 typed samples byte-for-byte. The host independently
checked their ordered SHA-256
`ae999b4a78b3d0b5055ec4200edbda6bc8b07dd78bad28a844029547e5ed91ba`.
This digest is trial-specific. A combined OTLP trial from 2,608,000 to
3,456,000 µs verified 128 samples with the same two codecs, one GOL
gap and 384 linked spans. Its ordered SHA-256 was
`e0fcb71fd0de953cc7371a20128c83d37b6855d74d9f7e34ef1df7eddd061065`.
The repeat with shared OTLP setup covered boot times from 1,988,000 to 2,836,000 µs with
no raw RMW timestamp differences and ordered digest
`c218caf06c4ada46700b3ed8038a4b8f34f09a7962ca3f31d598540ac449c451`.
With the consolidated controller the IMU-only run covered 3,436,000 to
4,288,000 µs, again with 128 identical raw timestamp pairs, a single gap
and ordered digest
`6d94c1ec41f50d2e4378ee113199eeccb2c837db999031c29deead115077b3ac`.
No DDS publisher or participant is required
for the codec check. Discovery, reliability, delivery via an XRCE agent
and time synchronization are separate gates.

The reference needs [Fast DDS 3.6.x and Micro XRCE Agent 3.0.2](https://docs.px4.io/main/en/middleware/uxrce_dds)
with `CONFIG_UXRCE_DDS_CLIENT_USE_DDS_V3=y`. The upstream default is off.
The locked Nix packages lack that agent. A disposable offline ARM64 build
linked the 1.18.0 SIH firmware with the v3 client Git submodule
`c88fb537e89a1095c49a6a535a55378d4c14cf2c` and separately built
[Agent 3.0.2](https://github.com/eProsima/Micro-XRCE-DDS-Agent/tree/a88c712b41a01e92583f4723f7f4f686863cf657)
against Lyrical's Fast DDS 3.6.2. This was a build probe only. Its temporary
inputs and binaries are outside the flake. No connected XRCE session ran.
A future pinned build must
demonstrate the matching client and agent with the same observer, ROS domain
and message hash, then exercise agent loss, clock convergence and recovery.
No fallback to an incompatible agent is configured.

The experiment used Lyrical `rmw_zenoh_cpp` and `zenoh_cpp_vendor` 0.10.9,
domain 42, TCP loopback port 7447 and sensor-data QoS. The generated
description and PX4 key for `/fmu/out/sensor_combined` agreed on
`RIHS01_e8bb561edb3106315085519255a844e4420677c58bb5dece8f7e3005f9e91d4c`.
The [observer](../tests/px4_observer.py) checks finite acceleration and
angular rates and preserves boot microseconds. The receive-only probe
checks that both clocks advance on every sample, including across the
subscription interruption. It records the count of unequal pairs and
extrema of the raw integer difference. On the instrumented run, all 128
RMW source timestamps numerically matched the boot microseconds from
2,928,000 through 3,776,000. Both extrema were zero. This does not
establish a common epoch, synchronized ROS time or one-way latency.
The GOL interval uses only boot time. The full IMU adapter separately
checks the accelerometer's signed offset in that boot epoch. The host
rejects malformed or repeated CDR frames and limits simulator diagnostics
to 64 KiB per trial.
The [publisher](https://github.com/PX4/PX4-Autopilot/blob/48837227a15fb0e115cdaf6c1315f61d68d02f34/src/modules/zenoh/publishers/zenoh_publisher.cpp)
uses the PX4 high-resolution clock. Battery temperature was NaN in SIH, so
the thermal scenario uses its own explicit ROS publisher.

[PX4 documents](https://github.com/PX4/PX4-Autopilot/blob/main/docs/en/simulation/px4_sitl_prebuilt_packages.md)
missing clock translation for incoming external measurements and limitations
on multi-vehicle simulation. EKF2 cannot fuse those external vision samples
as required. Ringil performs no timestamp correction, estimation, command
injection or workaround. The [upstream Zenoh security warning](https://docs.px4.io/main/en/middleware/zenoh)
requires isolation because the transport reaches uORB without authentication.
A domain number alone provides no access control.

## Runtime decisions and engineering audit

The phase-one workspace pinned the three
Galadril crates to [f7a228e1](https://github.com/Aeluin-Technologies/Galadril/tree/f7a228e171809e00965dfffd974b85db341f2195).
The [current manifest](../Cargo.toml) uses the subsequent upstream bindings.
Passerelle is pinned to
`cfec46dac5a36b616da61cd45baeaf5e07b4051e`. Rust 1.99.1, Dora 1.2.0,
Arrow 59.3.3 and Zenoh 1.10.2 were used for this run. Dora's available
`ros2-kilted` feature selects its generated compatibility surface. Runtime
type resolution is against the Lyrical REP-2016 description. Only the
specific contracts tested here are claimed compatible.

The [runtime dependency check](../tools/test_architecture.py) inspects
workspace pins and the resolved Cargo tree of `ringil-core`. The bridge
and perception binaries share this crate without depending on each other.
The [Dora adapter](../crates/ringil-dora) owns the wire envelope and
telemetry integration. The workspace test suite includes the core unit and
integration tests.

The [Ringil engineering skill](../.agents/skills/ringil-engineering/SKILL.md)
maps Galadril guidance to these boundaries.

- **Contracts.** The domain checks physical limits on temperature,
  finite IMU axes and positive boot stamps. The GOL parser and semantic analyser validate
  embedded, local, effect-free ontologies. The thermal and IMU modules
  use versions 2.0.0 and 1.2.0 respectively. The perception module has version 1.0.0.
  IMU elapsed time now uses unsigned 64-bit microseconds. The
  [local adapter](../crates/ringil-core/src/gol/contract.rs) now binds
  compiler-owned expressions through the upstream Rust API at startup.
  Galadril's `validation::Contract::check` evaluates each derivation and
  the owner invariants for Observation, OperationalConstraint, ImuSample,
  ImuInterval and Obstacle using bounded scalar
  bindings. Only a false single derivation becomes a Boolean false. A failed
  invariant or unavailable fact rejects the sample. This path accepts no
  external contract, traverses no reference and grants no authorization.
  The Dora adapter still enables the archive feature to serialize provenance.
  No archive publication is assumed.
  The pinned security compiler requires approved relationship and Cedar
  inputs. A local source digest cannot stand in for these authorities or a
  registry publication pin.
  The exhaustive
  thermal property test covers 127,316 centidegree values. Changes to
  predicates change results, and incompatible versions or operators fail.
  Other entities and constraints describe the contract. They are not all
  runtime monitors.
- **Execution.** The bridge uses a single
  `vision-orchestration::Supervisor` for [both streams](#two-stream-admission).
  Every settled ticket returns its worker to idle. Only a validated result
  advances the corresponding watermark.
  ROS supplies the latest reading through a callable input port. Dora
  delivers timer events and Arrow data. The IMU port accepts a typed
  `ImuSample` independently of the observer's ROS middleware. A reboot
  requires a new stream. A duplicate or regressing timestamp cannot reset it.
  Ringil owns the observation loop. Galadril's
  [pipeline package](https://github.com/Aeluin-Technologies/Galadril/tree/f7a228e171809e00965dfffd974b85db341f2195/platform/pipeline)
  defines Python routing contracts. Its distributed delivery, authorization
  and durable effects are outside this binary. No Ray runtime or central service is
  required. No central synchronization is enabled.
- **Observability.** Dora metadata carries the Galadril `SymbolRef` in
  `gol_owner`, source SHA-256 and event time. The observer decodes that
  reference with the pinned Rust crate and checks `ringil.imu` version
  1.2.0 with `ImuInterval` and `ImuSample`. Dora integer metadata is signed. The adapter
  rejects values above `i64::MAX` before advancing a stream.
  The test JSONL format omits custom metadata. The hash identifies source
  bytes and does not authenticate a publisher. The shared telemetry crate
  exposes rejection and gap counters, analysis duration and structured
  events. The bridge enables an exporter when
  `OTEL_EXPORTER_OTLP_ENDPOINT` is set. With the variable absent there is
  no collector dependency or trace carrier allocation. The [Dora adapter](../crates/ringil-dora/src/telemetry.rs)
  accepts a single W3C version 00 parent within a 1,024-byte envelope,
  strips vendor state and baggage, and starts a fresh span for invalid
  input. Trace identity grants no authority. The [replay test](../crates/ringil-bridge/tests/otlp.rs)
  checks six spans, three rejected samples, one gap, one clipped reading, four correlated warnings
  and one malformed carrier at the actual gRPC boundary. The live test
  separately checks propagation through the Dora daemon. Export under
  prolonged collector loss and durable provenance exchange remain unqualified.
- **Quality.** The offline flake check verifies workspace lint inheritance,
  prohibited APIs and formatting. The locked Nix app checks all targets
  with Clippy for both ONNX tests and Jetson, builds Rustdoc with warnings
  denied, and runs Rust tests, generated ONNX fixtures, the Jetson feature
  build check, Python tests and Nix policy assertions. The coverage mode instruments
  workspace crates with LLVM, walks Rust functions with tree-sitter, counts
  decisions including fallible propagation, and uses executable lines where
  branch counts are unavailable. CRAP is `CC + CC² × (1 − coverage)³`.
  Unmeasured functions and scores above 30 fail the check. The 10–30 band
  requires review. On ARM64 Darwin, 65 Rust tests and 38 Python tests passed.
  LLVM covered 3,499 of 3,675 executable lines in crate source trees (95.2%,
  including inline tests and excluding examples). Of 205 functions, zero were unmapped, 16 scored 10–30,
  and none exceeded 30. The highest score was 26 for the wire class match.
  The class match has full line coverage and an exhaustive wire-ID test.
  The sign-packing test covers byte order and padding. Review priorities
  are error handling in the two event loops, malformed images and tracker
  rejection paths.

### Dependency review

The [ARM64 Linux workflow](https://github.com/Aeluin-Technologies/Ringil/actions/runs/50516484697)
evaluated all four system derivation paths at `e815d12`. Evaluation does
not build, boot or exercise the services.

The GitHub alert comparison against the default branch covered four
dependencies in the workspace lock. The phase one lock has no `rsa`
package and resolves `rustls` 0.23.49 and `opentelemetry_sdk` 0.32.1.
Both [Cargo.lock](../Cargo.lock) and the [Dora CLI lock](../infrastructure/nix/modules/ringil/dora-cli.lock)
still resolve `lz4_flex` 0.10.0 via `zenoh-transport` 1.10.2. The latter
requires the 0.10 series. The [RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2026-0041)
lists corrected releases starting with 0.11.6 and 0.12.1.

```sh
cargo tree --workspace --locked --edges normal --invert lz4_flex
cargo tree --workspace --locked --edges normal,features --invert zenoh-transport
```

The Darwin workspace graph did not enable `transport_compression`.
This observation does not cover the separately built Dora CLI, ROS binaries
or deployment closures. No advisory was suppressed. Recheck both locks,
binary feature selections and transport interoperability after the upstream
dependency changes. The comparison covers the reported alerts only.

### Local latency

Three binary invocations with `/usr/bin/time -l target/debug/ringil-bridge --simulate`
on ARM64 Darwin, unoptimized profile, 300,000 observations each. The loop
includes input construction and timing, excludes rule compilation and
percentile sorting, and counts 100,000 observations per state. Percentiles
time only `Pipeline::process_thermal` with timer overhead.

| Run | Loop ms | p50 ns | p95 ns | p99 ns | User s | Peak RSS bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 995.330 | 3,208 | 3,375 | 4,250 | 1.02 | 16,482,304 |
| 2 | 1,021.126 | 3,209 | 3,458 | 4,666 | 1.04 | 16,465,920 |
| 3 | 1,021.590 | 3,250 | 3,458 | 4,541 | 1.04 | 16,449,536 |

Before consolidation, the same thermal rules took 3,208 ns at p50 on
three runs. Both sets of runs check the operational invariant with zero
simulated queue delay. The separate live ROS experiment measures actual
queue delays.

These measurements exclude transport, camera and GPU latency. The bridge
uses bounded queues. Arrow output serialization and inference still
allocate. No hard real-time guarantee follows from these results.

### Perception

The [perception ontology](../tests/fixtures/gol/perception.gol)
checks every tracked obstacle before Arrow publication. The nominal GOL
owner is `ringil.perception` version 1.0.0, entity `Obstacle`. A malformed
row, duplicate track ID or batch of more than 300 obstacles rejects the
whole frame at the [Arrow boundary](../crates/ringil-perception/src/obstacles.rs).
The output excludes embeddings and copies only an optional positive
integer `timestamp_ns` from the camera.
The adapter supplies its own symbol, ontology digest and trace parent.
This digest identifies the rule source only. Model weights require their
own verification.

GOL at the pinned revision [rejects floating-point ordering](https://github.com/Aeluin-Technologies/Galadril/blob/f7a228e171809e00965dfffd974b85db341f2195/platform/ontology/rust/tests/semantic.rs#L332).
The [binding](../crates/ringil-core/src/gol/perception.rs) projects centers
and extents into signed millipixels, rounding centers down and extents
up. This preserves the sign tests for nonnegative centers and strictly
positive dimensions. Confidence is rounded down in parts per billion,
which distinguishes adjacent binary32 values at 1. Nonfinite values and
integer overflow are rejected before conversion. Published Arrow fields
retain the original Float32 coordinates, dimensions and score. Only
axis-aligned boxes can be represented. Tests change the GOL score threshold
and check that the compiled contract changes its decision.

ORT 1.27.1 CPU uses a single process environment through the pinned
`ort` 2.0.0-rc.15 Rust binding. This prerelease remains a dependency.
The synthetic ONNX detector computes confidence from a pixel on the
last row. Two padded Dora frames in BGR and RGB order produce 0.75
and 0.5625 while retaining the same track across a rejected timestamp.
Tests also reject malformed model outputs. The optional worker has room for one waiting image. Embedding
tests use generated values only. No identity data is transmitted.

The [project YOLO26s release](https://github.com/Aeluin-Technologies/models/releases/tag/yolo26s)
asset 421788554 was checked against its digest, loaded on CPU and exercised
with a blank 64×64 RGB frame. No obstacles were emitted. The export declares
FP32 NCHW 1×3×640×640, end-to-end 1×300×6, COCO labels and AGPL-3.0
metadata. The former FP16 description was inaccurate. Check license and
distribution rights independently before installing weights. With an approved
local copy, run `bash models/setup_models.sh /path/to/yolo26s.onnx models`
from the repository root and export `MODEL_DIR="$PWD/models"` in the
development shell. The executable passes that absolute directory to the
pipeline once. Relative paths and fallback searches in the build tree
are excluded. The installer refuses digest mismatch and existing
destinations. It does not fetch identity models. Actual detector accuracy,
real embedding models, TensorRT execution and GPU load remain unqualified.

### Camera input and projection

The [frame view](../crates/ringil-perception/src/frame.rs) borrows the
selected Arrow byte range, including row padding. The adapter checks nulls
inside that range and rejects invalid dimensions, strides and payloads
above 32 MiB. The [projector](../crates/ringil-perception/src/models/yolo/input.rs)
writes normalized RGB planes directly, reusing one scanline, per-axis
triangle filter coefficients and the model input tensor. The synchronous
path keeps no owned camera copy. Only a requested asynchronous embedding
job needs an owned image after the inference call. Output events reuse
caller storage. These guarantees do not extend to ONNX Runtime internals.

The [pixel test](../crates/ringil-perception/src/models/yolo/pixel_tests.rs)
compares all tensor values with the image library's triangle filter across
changing shapes, channel orders and padding. It also checks that scratch
buffer addresses remain stable. For the HD case use

```sh
cargo test --workspace --locked --offline --lib \
  --config profile.test.package.ringil-perception.opt-level=3 \
  --config profile.test.package.image.opt-level=3 \
  hd_projection -- --nocapture
```

On ARM64 Darwin, 100 invocations of this test executable projected
1920×1080 RGB into a 640×640 tensor. Warm projection p50, p95 and p99
were 2.563, 2.987 and 4.838 ms. The independent oracle took 17.910,
19.956 and 28.380 ms including its own padded image and tensor allocation.
The oracle is a correctness reference. These numbers do not estimate
a speedup over the former binary or include ONNX inference.

### Video replay

The [integration test](../crates/ringil-perception/tests/pipeline_tests.rs)
streams a [digest-checked clip](../tests/test_models.py) through FFmpeg
9.0.2 into one reusable 640×286 RGB buffer. It checks decoder exit status,
frame boundaries, all 577 frames, unique positive IDs in each output batch,
track continuity, absence of embedding events and equality between tracker
and published row counts. The old ignored Linux rendering test and its
Rust drawing and codec dependencies have been removed. The Nix test app
and development shell provide the headless decoder. The production package
does not require FFmpeg for this path.

The normal run uses the generated ONNX graph. It produces one observation
per frame with the same ID across all 576 transitions. For the project model
run the following command with a local copy of the release file.

```sh
nix run .#test --accept-flake-config -- --camera /path/to/yolo26s.onnx
```

The test app first runs the regular gates, verifies SHA-256
`171823fbe87a1ee6178e4dc34526f3557582ac5eb7f8e1a215188d865db845d2`
on a temporary copy and runs the same test with four ORT intra-op threads.
Only `ringil-perception` is compiled at optimization level 3 in the test
profile. The timer starts after each frame read and includes frame
validation, projection into the 640×640 tensor, inference, association,
GOL checks and Arrow construction. The first frame is included. Timing
excludes model loading, decoding, transport and test assertions.

On ARM64 Darwin, YOLO26s produced 4,855 observations in 577 batches.
Of these, 4,800 shared an ID with the immediately preceding frame.
The Nix replay took 53.51 s. Per-frame p50, p95 and p99 were 90.145,
104.588 and 127.057 ms. A second run overlapping a workspace test at
the end measured 107.874, 153.631 and 231.071 ms. Its output counts
were unchanged. The system denied access to the memory counter on that
run. These timings do not establish a real-time bound.

A separate invocation of the same test executable under Darwin
`/usr/bin/time -l` with the verified weights reproduced both counts.
It reported 58.41 s elapsed, 226.63 s user CPU, 1.54 s system CPU and
252,100,608 bytes maximum resident set size (240.4 MiB). Per-frame p50,
p95 and p99 were 97.740, 120.894 and 157.060 ms. The command measures
a test run with model initialization and an FFmpeg subprocess. It cannot
isolate the detector's memory cost or predict Jetson consumption.

This clip has no ground truth here. A repeated ID measures continuity of
the tracker output and cannot establish correct association or detector
accuracy. The test runs offline, with no camera, flight controller,
embedding worker or annotated output file.

The final replay after consolidating the borrowed frame API reproduced
577 batches, 4,855 observations and 4,800 continuations in 53.39 s.
The per-frame p50, p95 and p99 were 89.482, 105.526 and 128.492 ms.

### Tracker saturation

The [ByteTrack adapter](../crates/ringil-perception/src/tracking/bytetrack.rs)
admits at most 300 detections per frame, matching the maximum accepted ONNX
output. Its update returns an error before advancing the frame if the input
exceeds that limit or counters cannot advance safely. The active set retains
at most 300 tracks. The lost history keeps the 300 most recently matched
tracks within the existing 180-frame time limit. This one-frame capacity
is an embedded memory choice. Under churn it shortens the reacquisition
window and a returning object may receive a new ID. Evictions increment
`ringil.perception.tracks.evicted` without emitting a duplicate track loss.

Before the change, three successive disjoint groups of 300 detections
already retained 600 lost tracks. The stress test now keeps the most recent
300, verifies that their IDs survive reacquisition and checks oversized
input rejection. A second test drives 600 tracks against 300 detections.
The 180,000 candidate slots occupy 1,440,000 bytes and their vector does
not grow during this trial. Other buffers and allocator overhead are extra.

```sh
cargo test --workspace --locked --offline --lib \
  --config profile.test.package.ringil-perception.opt-level=3 \
  association_capacity -- --nocapture
```

With only the perception package optimized in the test profile on ARM64
Darwin, 100 invocations of the resulting test executable gave 0.861 ms
p50, 0.925 ms p95 and 0.951 ms p99 for the third tracker update. The peak
RSS of the test process across these runs was 8,650,752 bytes measured
with `/usr/bin/time -l`. Many synthetic boxes have identical costs, so the
sort is favorable. These figures bound neither latency in varied scenes
nor end-to-end inference time. The unoptimized trial took 57.34 ms.

## Flight stack and distribution decisions

| Candidate | Decision and evidence |
| --- | --- |
| PX4 and px4_ros2_interface_lib | Keep the PX4 flight stack independent. The [BSD-3-Clause C++ library](https://github.com/Auterion/px4-ros2-interface-lib/blob/main/LICENSE) includes [experimental interfaces](https://docs.px4.io/v1.18/en/ros2/px4_ros2_interface_lib). No control modes are required for an IMU subscription. Lyrical ARM64 build pending. |
| Aerostack2 and MRS | Do not add a second mission or controller manager. The locked overlay lacks both. [MRS ROS 2](https://github.com/ctu-mrs/mrs_uav_system/tree/ros2) documents Jazzy and ARM64 containers under a [BSD license](https://raw.githubusercontent.com/ctu-mrs/mrs_uav_system/ros2/LICENSE). No Lyrical or Nix build was established. |
| MAVSDK | [BSD-3-Clause SDK](https://github.com/mavlink/MAVSDK) with [ARM64 Debian builds](https://github.com/mavlink/MAVSDK/releases). Reserve for independent ground diagnostics if required. No MAVLink command path in Ringil analytics. |
| Isaac ROS | Optional [cuVSLAM replay](../ros2/README.md) only. [5.1](https://nvidia-isaac-ros.github.io/v/release-5.1/releases/index.html) targets Lyrical and JetPack 7.2.1. Check [Orin and storage requirements](https://nvidia-isaac-ros.github.io/v/release-5.1/getting_started/index.html). The [Apache-2.0 wrapper](https://github.com/NVIDIA-ISAAC-ROS/isaac_ros_visual_slam/blob/main/LICENSE) does not grant redistribution rights to all NVIDIA binaries. No GPU validation or Nix package here. |
| ROS middleware | [rmw_zenoh](https://github.com/ros2/rmw_zenoh) is Apache-2.0. The overlay supplies 0.10.8-r1, while the ARM64 binary trials use 0.10.9. Repeat interoperability on the exact deployment closure. |

The locked [JetPack Nix overlay](https://github.com/anduril/jetpack-nixos)
resolves Orin to 7.2.2, CUDA 13.2, TensorRT 10.16.1.11 and ONNX Runtime
1.27.1. JetPack 6.2.3 resolved to TensorRT 10.7.0.23, rejected by Nix
for [CVE-2026-24188](https://nvidia.custhelp.com/app/answers/detail/a_id/5836).
No insecure package exception was added. Verify the resolved libraries
against the [NVIDIA SDK](https://developer.nvidia.com/embedded/jetpack/downloads)
on a dedicated ARM64 builder. A JetPack version alone does not determine
the overlay's TensorRT ABI.

## Release gates

1. Evaluate and build all four NixOS closures on ARM64 Linux. Nix 2.35.6
   on Darwin passed local flake checks, skipping incompatible Linux checks.
   Forcing `config.system.build.toplevel.drvPath` hit the Lyrical
   `zenoh-cpp-vendor` import of the zenoh-c Cargo lock at
   `07b0d432121933cb368528153df000463292635d`, requiring a Linux builder.
   Local evaluation of the account, device policy, network allowlist,
   real-time restriction and activation targets succeeded for all four profiles.
   Verify dependency fetches, deployment
   licenses, ROS type data, daemon startup and systemd limits on that host.
2. Keep the analytics service disabled at production boot. Its development
   unit uses the dynamic account `ringil-analysis`, closed devices, loopback access, 256 MiB and
   50% CPU. WireGuard is optional. Provision administrative keys and a
   recovery path before installation. Audit any pre-existing static
   `ringil` user on upgrades. The configuration no longer declares it or
   grants the previous hardware groups and PAM limits. The EFI monitor stops analytics
   on policy violation. It cannot wipe storage. Check read-only boot updates,
   secure boot, key handling and recovery separately. No system was activated.
3. Require exact native CDR lengths and reproduce both transports on pinned builds with receiver-only policies,
   authorized source identity, bounded recovery under router or agent loss,
   clock drift and reboot tests, and sustained live Dora capture under load. Test isolation from
   a compromised analytics process and confirm the flight controller
   remains independent during process failure or saturation.
4. Require upstream resolution of the EKF2 limitations before considering
   any affected use. Hardware testing would require separate authorization,
   a dedicated isolated bench, power and thermal measurements, GPU memory
   accounting, calibrated sensors and independently reviewed safety limits.
