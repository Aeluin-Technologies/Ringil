# Ringil

Ringil analyses robotics telemetry locally. The current qualification target
is a single simulated vehicle. PX4 retains responsibility for flight control
and failsafes. Ringil has no flight command output in the analytics dataflow.

## Run locally

Use an ARM64 Darwin or Linux host with Nix flakes. The first run needs access
to the locked Nix inputs, Cargo registry and Git dependencies. The analytics
examples then run offline without Galadril services, a broker, Ray or a GPU.

```sh
nix flake check --accept-flake-config
nix run .#test --accept-flake-config
target/debug/ringil-bridge --simulate
work=$(mktemp -d)
DORA_TEST_WITH_INPUTS="$PWD/crates/ringil-bridge/tests/fixtures/imu.json" \
DORA_TEST_WRITE_OUTPUTS_TO="$work/imu.jsonl" \
  target/debug/ringil-bridge --imu
cat "$work/imu.jsonl"
```

The [thermal rules](crates/ringil-bridge/ontology/telemetry.gol) classify
300,000 observations into equal groups. Below −20 °C is cold and 60 °C or
above is hot. The [IMU rule](crates/ringil-bridge/ontology/imu.gol) emits
`First`, `Continuous`, then `Gap` for 4,000, 8,000 and 28,000 µs. The
fixture also injects zero and a duplicate, both rejected. These are
diagnostics and carry no authority to control the vehicle.

## Components

- [ringil-bridge](crates/ringil-bridge) uses Galadril's pinned Rust GOL
  parser, semantic analysis, worker admission and telemetry. The typed
  observation boundary keeps transport APIs out of the domain.
- [ringil-perception](crates/ringil-perception) decodes ROS images in
  Arrow, evaluates an ONNX detector and tracks obstacles. It runs separately
  from the flight controller. Optional embedding extraction defaults to off.
- [ringil-communication](crates/ringil-communication) uses versioned
  Passerelle contracts. Its messaging layer is outside the PX4 experiment.
- [NixOS profiles](flake.nix) separate development, simulation and
  production candidates. No production configuration is qualified.

Run `nix run .#test --accept-flake-config -- --coverage` for LLVM line
coverage and function-level complexity and CRAP checks. Evidence is under
`target/coverage.*/`. See [qualification](docs/qualification.md) for
reproducible PX4 and Lyrical scenarios, version pins, known failures and
hardware release criteria. The [stereo replay](ros2/README.md) requires
a separate NVIDIA environment.
