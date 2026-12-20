# Local inference and bounded sensor export

Ringil receives a signed data-only plan, GOL source and model from Galadril.
Inference runs beside the sensor. The normal return channel carries typed
observations, events and timing. It accepts no frame, audio or point-cloud
attachment. Assignment admission, the private checkpoint and offline leases
follow the [distribution profile](distribution.md). PX4 remains independent
and neither provider has a flight command port.

## Execution

- [Vision](https://github.com/Aeluin-Technologies/Galadril/blob/ebb5dbac4304a63c6ee6816968d81c31d94ef59e/platform/vision/orchestration/src/domain/inference.rs)
  owns the Rust tensor session port, provider ABIs and checked shapes. Sessions
  borrow a contiguous float32 input and expose output only during a callback.
  There is no Ray worker or inference service.
- The [ONNX adapter](../crates/ringil-perception/src/models/tensor.rs)
  creates one session from verified bytes. It checks one fixed input and
  output with 1–8 dimensions and at most 4,194,304 elements each, then probes
  the session before activation. It rejects nonfinite inputs and outputs.
  ORT may allocate internally. The host still needs process limits for graph
  loading, intermediate tensors and execution time.
- The CPU ABI is `onnx.f32.v1`. For `tensorrt.f32.v1`, the device inventory
  must match, the signed reservation must include GPU compute and VRAM,
  and the host needs the Jetson build, provider and driver. Registration
  errors and CPU fallback are fatal. No serialized engine, provider option
  or library path comes from the signed graph. The original `onnx.i32.v1`
  scalar path remains available.
- The [example plan](../tests/fixtures/tensor.json) pins both shapes, a
  zero-based output component and a positive fixed-point scale. Ringil
  rounds the scaled component to the nearest i32, rejecting overflow. The
  resulting value supplies both observation and score to the GOL Sample
  invariant and Boolean derivation. The generic provider knows no class,
  camera, threshold or mission. The host is responsible for input units,
  preprocessing and layout. The projection currently emits one scalar
  fact per sample, with no arbitrary tensor or blob in a report.

## What crosses the link

Call `Runtime::flush_reports` when the director retains published assignments.
Resolve the report's signed assignment reference against that history before
`Identity::receive`. The assignment proves the tenant, device, model, GOL
and plan digests, revision and lease. The device signature covers the source
timestamp, capture time, observation, score, event, trace and span identifiers
and evaluation duration. The existing `flush` API also supplies the assignment
for offline hosts that lack a lookup. A lost receipt leaves the report pending.

The optional signed `heartbeat_ns` (1 through 60,000,000,000) enables exact
repeat suppression on the source clock. Send the first report after each
activation or restart, every change in observation, score or event and a
refresh at the next sample reaching the interval. Always commit the source
watermark, including on suppressed repeats. Without a heartbeat the worker
sends every accepted sample. Reconstruction by holding the last value assumes
a known sampling schedule and ordered delivery. Suppressed samples do not
provide individual remote timestamps or spans. Use the full profile where
those are required.

## Exceptional raw data

The default path retains zero raw samples. An operator can allocate one
[volatile slot](../crates/ringil-core/src/deployment/runtime/retention.rs)
per local worker, with a byte ceiling up to 8 MiB and lifetime up to 300 s
from capture, capped by the original export deadline.

1. After an eligible observation and before flushing, the host may call
   `retain_latest` once with matching sensor bytes. The host owns the
   correspondence between those bytes and the input tensor. The slot is
   cleared on replacement and drop. Call `purge` on a periodic trusted tick
   even when offline. An expired item cannot be requested or released.
   Physical erasure during an idle period depends on the tick.
2. On current local necessity, `Retention::request` describes the media,
   purpose, assignment, signed report digest, exact byte digest, length
   and window. The request is metadata and confers no rights. The director
   must check current rights and an accepted report before using
   `Identity::authorize_raw` to sign an independent permit.
3. `Runtime::release` checks the active assignment, director signature, clock,
   channel, payload, report and independently supplied purpose. The host
   must check current rights and supply an authenticated transport. A send
   attempt consumes the slot even when delivery is uncertain. Trace events
   record the purpose and outcome without payloads. Retain the signed
   authorization and an intake audit record under host policy.
4. The isolated test rejects wrong media, payload and purpose, replay,
   expiry and oversized samples. It also disconnects an authorized transfer
   and verifies the callback executes once. This is a local handoff test.
   Fleet transport, legal approval, raw archive custody and secure erasure
   of driver and caller buffers remain outside this qualification.

## Isolated replay on Apple M2

Run `nix run .#test --accept-flake-config -- --distribution`. The
[video test](../crates/ringil-bridge/tests/publication/video.rs) stages the
signed bundle through a temporary TUF mirror, removes the mirror, then
processes 577 frames of the existing 640 × 286 clip. FFmpeg resizes each
frame to 64 × 64 RGB. The test reuses planar float32 storage and simulates
a 60 Hz source clock with a one-second heartbeat. No network service,
actuator, camera or live vehicle participates.

The synthetic graph computes a weighted feature from one pixel. An independent
integer oracle uses the decoded RGB values. An initial threshold of 70 yielded
only negatives. The fixture uses 68 to exercise both outcomes on observed
scores of 67 and 68. All three measured runs reconstructed all 577 scores
and decisions exactly, including 246 positive frames and zero maximum
fixed-point error. This measures the projection and return channel on a
low-variation signal. It provides no trained model accuracy estimate or
general compression guarantee.

| Run | TUF files (B) | Signed reports (B) | Receipts (B) | Raw export (B) |
| --- | ---: | ---: | ---: | ---: |
| 1 | 6,088 | 4,966 | 2,444 | 0 |
| 2 | 6,090 | 5,038 | 2,430 | 0 |
| 3 | 6,086 | 4,997 | 2,446 | 0 |

Eleven reports per run total 7,410–7,468 bytes with receipts, against
7,090,176 bytes of resized RGB or 405,439 bytes for the compressed source
file. The return path used under 1.85% of the compressed file size. Counts
use actual application payloads and repository files. They exclude the
provisioned root, enrollment, link framing, TLS and retransmission.

| Run | Observe p50 / p95 / p99 (ms) | With local intake and receipt p50 / p95 / p99 (ms) | Wall (s) | User / system (CPU s) | Peak RSS (B) |
| --- | --- | --- | ---: | --- | ---: |
| 1 | 6.61 / 8.84 / 13.56 | 6.63 / 9.52 / 19.24 | 4.680 | 0.978 / 0.566 | 38,420,480 |
| 2 | 6.27 / 8.21 / 12.96 | 6.29 / 8.51 / 19.39 | 4.282 | 0.971 / 0.546 | 38,420,480 |
| 3 | 6.17 / 8.16 / 12.74 | 6.18 / 8.23 / 19.97 | 4.369 | 1.063 / 0.600 | 38,436,864 |

Observe includes inference, GOL and synchronous durable state. The second
timer includes a flush on every frame, often empty. Neither timer includes
decoding, preprocessing or setup. On the eleven emitted reports per run,
evaluation alone had a median of 163–179 µs. The full path exceeds the
16.67 ms frame period at p99. Keep this worker outside any real-time loop.

| Run | Power samples | System (W) | System (J) | CPU (J) | GPU (J) | GPU active ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Before replay, 4.0 s | 13 | 7.10 | 28.42 | 5.81 | 1.03 | 0.372 |
| 1 | 17 | 7.29 | 34.11 | 8.98 | 1.23 | 0.375 |
| 2 | 16 | 7.28 | 31.18 | 8.17 | 1.15 | 0.385 |
| 3 | 16 | 7.20 | 31.44 | 7.94 | 1.16 | 0.373 |

The uninstrumented debug test binary ran three times with
`video::signed_video_returns_only_changed_gol_facts --exact --nocapture`
from `crates/ringil-bridge`, with the Nix FFmpeg and ONNX Runtime 1.27.1.
CPU seconds are deltas of child resource usage including FFmpeg. RSS is
the child high-water mark, cumulative across runs. [macmon 0.11.0](https://github.com/vladkens/macmon)
sampled host counters using `macmon pipe -i 250`. Energy estimates multiply
the mean sampled power by process wall time, excluding samples ending in
the first 250 ms from the mean. System, CPU and GPU readings include other
activity and overlap. The baseline is contextual and was not subtracted.
The CPU provider ran inference. The GPU readings reflect background activity
on the Mac. TensorRT compilation and fallback rejection were checked, while
NVIDIA execution, Jetson power, VRAM and thermal performance remain unmeasured.
