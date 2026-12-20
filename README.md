# Ringil

Ringil analyses robotics telemetry locally. Galadril can assign a signed GOL
contract, declarative plan and optional ONNX model to one enrolled device.
The [distribution profile](docs/distribution.md) runs from a local TUF mirror,
restarts offline and returns signed observations. It is a library integration
qualified by isolated replay. PX4 retains flight control and failsafes.
There is no flight command output or approval for hardware or production.

See the [local inference measurements and raw export controls](docs/local-inference.md),
the [phase-one report and remaining work](docs/phase-one.md), the
[qualification record](docs/qualification.md) and the
[engineering skill](.agents/skills/ringil-engineering/SKILL.md).

## Run locally

Use an ARM64 Darwin or Linux host with Nix flakes. The first run needs access
to the locked Nix inputs, Cargo registry and Git dependencies. The analytics
examples then run offline without Galadril services, a broker, Ray or a GPU.

```sh
nix flake check --accept-flake-config
nix run .#test --accept-flake-config
nix run .#test --accept-flake-config -- --distribution
target/debug/ringil-bridge --simulate
work=$(mktemp -d)
DORA_TEST_WITH_INPUTS="$PWD/crates/ringil-bridge/tests/fixtures/imu.json" \
DORA_TEST_WRITE_OUTPUTS_TO="$work/imu.jsonl" \
  target/debug/ringil-bridge --imu
cat "$work/imu.jsonl"
```

Run these commands from the repository root with the default Cargo target
directory. The [thermal rules](tests/fixtures/gol/telemetry.gol) classify
300,000 observations into equal groups. Below −20 °C is cold and 60 °C or
above is hot. On the ROS path the same GOL module rejects readings held
for more than 250 ms in the local receiver. That simulation limit uses
a monotonic clock and says nothing about network transit or PX4 time.
The offline replay supplies zero queue delay.
The [IMU rule](tests/fixtures/gol/imu.gol) emits
`First`, `Continuous`, then `Gap` for 4,000, 8,000 and 28,000 µs. The
fixture also injects zero, an out-of-range Dora timestamp and a duplicate.
The bridge rejects all three and continues. These are
diagnostics and carry no authority to control the vehicle.

To run both contracts under one Galadril supervisor, use the
[combined simulation](docs/qualification.md#two-stream-admission).
The standard Nix tests include a 20-minute accelerated sensor replay.
The following command additionally requires Docker and the verified ARM64
Lyrical packages.

```sh
python3 -B tests/lyrical.py --combined
```

In `ringil-bridge --combined`, the thermal receiver runs on Dora timer
ticks and the IMU consumes Arrow frames on `sensor_combined_cdr`. The two
streams have separate clocks, rules and outputs. The Lyrical test feeds
real ROS temperature publishers and a synthetic Dora IMU fixture. The
standalone `--imu` mode needs no ROS session in the bridge.

To receive live telemetry from PX4 SIH through three processes under
`dora run`, follow the [isolated SIH procedure](docs/qualification.md#reproduction).
The observer verifies both GOL symbols, the source digest, all six axes,
the sensor times, integration windows, calibration counters, clipping masks
and derived states on every event. The `--imu` input now requires a 52-byte
`sensor_combined_cdr` Arrow UInt8 array with the pinned `ros_type_hash`
metadata. Only the typed Lyrical route has passed.
The [raw wire check](docs/qualification.md#imu-wire-contract)
and router replacement remain open. No PX4 command is sent by these nodes.

The standard tests decode the [reference clip](crates/ringil-perception/tests/test_sample.mp4)
and run a generated ONNX detector, tracking and GOL validation over all
577 frames. To repeat the [CPU replay](docs/qualification.md#video-replay)
with approved local YOLO26s weights, run the following command. The test
verifies the file digest and removes the temporary model after the run.

```sh
nix run .#test --accept-flake-config -- --camera /path/to/yolo26s.onnx
```

## Components

- [ringil-core](crates/ringil-core) runs GOL rules and invariants through
  Galadril's pinned Rust parser, semantic analyzer and scalar evaluator.
  The default library has no mission fixture. The legacy adapters opt into
  `phase-one` for their IMU, thermal and obstacle replays.
- [ringil-dora](crates/ringil-dora) binds local GOL provenance to Dora
  outputs and propagates trace parents through Galadril telemetry.
- [ringil-bridge](crates/ringil-bridge) owns the disk and TUF adapters.
  It adapts ROS 2 over Zenoh and Dora events to typed observations.
  The core has no middleware dependency.
- [ringil-perception](crates/ringil-perception) decodes ROS images in
  Arrow, evaluates an ONNX detector and tracks obstacles. Each output
  batch passes the [perception contract](tests/fixtures/gol/perception.gol)
  before publication. This process runs separately
  from the flight controller. The executable requires an absolute
  `MODEL_DIR` and an explicit `ORT_DYLIB_PATH`. The library takes the
  directory in `InstinctPipeline::new` and borrows images via `process_camera`.
  Optional embedding extraction defaults to off.
- [ringil-communication](crates/ringil-communication) uses versioned
  Passerelle contracts. Its messaging layer is outside the PX4 experiment.
- [NixOS profiles](flake.nix) separate development, simulation and
  production candidates. No production configuration is qualified.

## Rust quality checks

Each crate inherits the [workspace policy](Cargo.toml). The flake check
verifies inheritance, the [Clippy restrictions](clippy.toml) and formatting
without fetching Cargo dependencies. To format locally, run
`nix develop --accept-flake-config --command cargo fmt --all`. Only rustfmt
uses the locked nightly (2026-08-21) for Galadril's import and comment rules.
The compiler, Cargo and Clippy stay on stable Rust.

The Nix test app runs Clippy with warnings denied across all targets,
including examples, separately for `onnx-tests` and `jetson`. It builds
Rustdoc with warnings denied and runs workspace tests and doctests.
Compiling the Jetson feature does not qualify GPU execution.

Run `nix run .#test --accept-flake-config -- --coverage` for LLVM line
coverage and function-level complexity and CRAP checks. Evidence is under
`target/coverage.*/`. See [qualification](docs/qualification.md) for
reproducible PX4 and Lyrical scenarios, version pins, known failures and
hardware release criteria. The [stereo replay](ros2/README.md) requires
a separate NVIDIA environment.
