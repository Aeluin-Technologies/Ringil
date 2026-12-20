# Signed, disconnected analytics replay

Ringil can stage an immutable Galadril assignment, execute it after losing the
mirror and return signed observations. The qualification boundary is a Rust
library and a local simulation with temporary identities and storage. The
existing Dora and ROS processes remain receive-only. No deployment input can
select a topic, command, executable, library, device, destination or PX4 mode.

## Reproduce

From the repository root on the [supported Nix host](../README.md#run-locally),
run the focused replay or the full gates.

```sh
nix run .#test --accept-flake-config -- --distribution
nix flake check --accept-flake-config
nix run .#test --accept-flake-config -- --coverage
nix run .#test --accept-flake-config
```

The [end-to-end case](../crates/ringil-bridge/tests/distribution.rs) calls
Galadril's Rust director, writes a [temporary TUF repository](../crates/ringil-bridge/tests/publication/repository.rs)
and installs it through the real client. It drops the mirror and restarts the
worker before scoring a recorded value. It then restarts again before delivery.
The receiving host commits the original report by digest in a separate store.
The test reopens that store and verifies the device signature, assignment,
score, event and OpenTelemetry correlation. Expected output is
`Offline replay verified input=21 score=42 event=true trace_matched=true receipts=1`.

The synthetic CPU graph multiplies one integer by two. The [GOL contract](../tests/fixtures/gol/scalar.gol)
requires a nonnegative observation and derives an event for scores of at least
40. The two scalar tests embed [synthetic graphs](../tests/fixtures/onnx)
independently of `MODEL_DIR`. The quality suite regenerates both graphs and
compares their bytes. The replay enables inference in the [base plan](../tests/fixtures/scalar.json)
before signing. These are integration oracles with no accuracy claim.

| Published bytes | SHA-256 in the Nix replay |
| --- | --- |
| GOL source | `f300ba0b1cabdf582eed00a3e35c0867b7cbc08d65708fcd41156a18d6579394` |
| Plan with inference enabled | `b6e0ec9f6efa546b6e0e96848999c7c92b0b14e6b33bf8283bc883da48740fa9` |
| Generated scalar.onnx | `d6533659c472dee2aa2bbef2d7b281fb2b79eea0742d1ac098c2db23fc3d90c9` |

## Ownership

| Boundary | Decision after the phase-one audit |
| --- | --- |
| Galadril | [Pinned Rust director and contract](https://github.com/Aeluin-Technologies/Galadril/blob/ebb5dbac4304a63c6ee6816968d81c31d94ef59e/platform/vision/orchestration/DEPLOYMENT.md) own inventory, resource admission, exact workload references, signatures and receipts. The host owns enrollment, current authorization and durable deduplication. No new service, scheduler or Ray dependency. |
| GOL | [Compiler-owned validation](https://github.com/Aeluin-Technologies/Galadril/blob/ebb5dbac4304a63c6ee6816968d81c31d94ef59e/platform/ontology/rust/src/validation/compile.rs) binds typed local predicates directly. Ringil supplies borrowed scalar facts. The duplicate JSON projection is gone. The Dora provenance codec still enables archive support. |
| ringil-core | [Program](../crates/ringil-core/src/deployment.rs) compiles data and evaluates facts. [Runtime](../crates/ringil-core/src/deployment/runtime.rs) sequences staging, admission and return via repository, storage, inference and delivery ports. The standalone default library excludes the three mission fixtures. |
| Phase-one adapters | The existing bridge and perception packages explicitly enable `phase-one`. Their thermal, IMU and obstacle examples use [test sources](../tests/fixtures/gol) and keep their original ABI, worker budgets and clocks. Signed updates do not replace these running processes. |
| Middleware and inference | [Bridge](../crates/ringil-bridge/src/distribution.rs) owns filesystem TUF and disk I/O. ROS 2, Zenoh and Dora remain outside the core. [Perception](../crates/ringil-perception/src/models.rs) loads verified ONNX bytes for scalar int32 or fixed-shape float32 sessions. Paths and providers are host-owned. |

## Publication and admission

1. Provision an individual Ed25519 key, enrolled tenant, separate director
   public key, trusted TUF root and private writable state outside the mirror.
   The host challenges the device and verifies its signed resource and ABI
   inventory at publication. The simulator uses a fixed challenge for repeatable
   tests. A real director must generate, persist and consume fresh challenges,
   allocate increasing sequences and authorize release of each dependency.
2. The director signs the exact assignment bytes, including tenant, device,
   increasing sequence, execution and export leases, restore intent, workload
   revision, resource reservation, ABI and length plus SHA-256 of every object.
   The device signs reports at capture. Each envelope has a separate versioned
   domain and an 8192-byte ceiling. A model never carries authorization.
3. [TUF](https://theupdateframework.github.io/specification/latest/) protects
   repository metadata and target bytes. [tough 0.24.1](https://docs.rs/tough/0.24.1/tough/)
   loads the provisioned root and persistent client metadata. The isolated
   repository uses four independent ephemeral role keys with threshold one.
   It publishes `assignment` and digest-named objects. Director signatures
   separate device authorization from repository signing, informed by
   [Uptane](https://uptane.org/docs/2.1.0/standard/uptane-standard).
   This single-repository profile has no vehicle manifests, secondary ECUs
   or full Uptane verification.
4. The runtime verifies local identity, budget, ABI and authorization before
   fetching dependencies. Verified cached objects avoid transfer at whole-object
   granularity. Limits are 4 KiB for the plan, 64 KiB for GOL and 32 MiB for
   the model. Compilation checks the module, version, fields, invariants,
   selected derivation and model presence. ORT checks tensor metadata and
   runs a preparation probe. Only a successful preparation may switch state.
5. The closed `ringil.scalar.v1` plan selects a scalar or
   `{"distance_mm":{"east":100,"north":200}}` for its `input`. Range is the
   integer floor of horizontal distance from an already localized east/north
   fix in millimetres. It cannot steer a vehicle. The scalar model ABI is
   `onnx.i32.v1`. The [tensor profile](local-inference.md) adds borrowed
   float32 inputs, CPU or TensorRT admission and optional repeat suppression. The queue deadline is configurable from 1 through 250 ms.
   Unknown fields, unsupported GOL, effects and missing facts are rejected.
   The model and predicate can change the analytic result only.

## Recovery and delivery

The host owns one blocking worker per enrolled store. Provision only an empty,
private directory. Reopen using `Disk::open` and call `Runtime::resume`.
Missing history never triggers automatic provisioning. The exclusive lease,
same-directory temporary files, file sync, atomic rename and directory sync
separate durable objects from the active checkpoint. Uncertain durability
fences subsequent writes. Restore service by reopening and verifying storage.

The checkpoint contains the active and previous signed assignment references,
maximum content revision, observed Unix time, one source watermark and a
32-report FIFO. Recovery bounds the JSON stream to 1,100,000 bytes, rejects
trailing data and limits each queued report to 1–8192 bytes during decoding.
Every assignment needs a strictly higher sequence. Renewal
keeps the identical workload. Ordinary replacement must exceed the highest
revision ever installed. An explicit fresh restore may name only the exact
previous workload and consumes that predecessor. It never lowers either fence.
Offline restart verifies all active bytes again without contacting Galadril.

Execution checks trusted Unix seconds on every admission, with an exclusive
end. The source clock is a separate strictly increasing nanosecond stream.
The caller supplies measured queue age and a valid span context. A successful
commit advances the source watermark with the signed observation, decision,
trace ID, span ID and evaluation duration. The local histogram
`ringil.deployment.evaluation` measures nanoseconds before signing and disk
I/O. `ringil.deployment.rejected` counts rejected admissions. Only trace
correlation and timing travel with the report. Baggage and arbitrary OTLP
attributes stay out of the signed schema.

Flush uses the original assignment for each queued report and stops at the
exclusive export deadline. Intake authenticates both signatures and the
capture window. The host must enforce current rights and persist by report
digest before returning a signed receipt. A lost receipt allows redelivery.
Saturation or an expired head stops progress without discarding evidence.

| Fault injected in isolation | Required observation |
| --- | --- |
| Foreign root, expired timestamp, damaged TUF target, invalid director signature, foreign device or insufficient capacity | No unauthorized activation |
| Missing object, changed bytes, invalid GOL, incompatible ONNX graph or failed checkpoint | Fail preparation or commit and retain the prior valid activation |
| Replayed sequence, implicit downgrade, explicit restore, reboot or clock regression | Preserve version and time fences, recheck leases and reject reused source time |
| Interrupted loopback TCP, lost or forged receipt, damaged queued signature, full outbox or failed time write | Retry only verified reports, stop before unauthorized delivery and retain unacknowledged data |

## Local qualification

The ARM64 Darwin Nix run exercises 17 distribution cases and six standalone
program tests. The workspace also replays the original two-stream admission
test and all 577 video frames. The Clippy gates cover the ONNX test and
Jetson feature sets separately. Rustdoc runs with warnings denied.

The LLVM report covers 4,182 of 4,329 executable lines in
`crates/*/src/**/*.rs` (96.60%, including inline tests). The deployment
module covers 554 of 556 lines and the bridge distribution adapter covers
130 of 131. All 268 functions have mappings. The 18 scores in the 10–30
review band peak at 26 for the existing obstacle mapping. The new
`Program::compile` scores 12 with every executable line covered. Each check
guards a separate admission condition and runs during staging. The outbox
commit scores 10.01 or less. Its separate branches preserve the watermark
and pending queue on failure even when a repeat is suppressed. Existing
event-loop and camera failure paths still need fault injection. These are
line measurements and do not establish branch or hardware coverage.

Three uninstrumented `target/debug/ringil-bridge --simulate` runs on Apple M2
each returned 100,000 observations in each of the three expected classes.
The synchronous loop excludes setup, I/O, transport, ONNX and persistence.
The rows include timer overhead and process peak resident bytes from
`/usr/bin/time -l`. They measure phase-one compatibility only.

| Run | Loop (s) | p50 (µs) | p95 (µs) | p99 (µs) | Peak RSS (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 1.155 | 3.375 | 3.958 | 5.500 | 16,367,616 |
| 2 | 1.108 | 3.417 | 3.584 | 10.125 | 16,384,000 |
| 3 | 1.127 | 3.417 | 3.625 | 10.083 | 16,334,848 |

## Remaining release gates

- The mirror is pre-synchronized locally. Production Registry generation
  mapping, Gateway decisions, repository signing custody, rotation, revocation
  distribution and an authenticated fleet transport remain integration work.
  Offline revocation latency is bounded by the signed lease and trusted time.
- The threat model assumes an intact host, protected monotonic state and
  clock, isolated analytics privileges and an approved model. The disk adapter
  cannot detect restoration of an entire older disk image. File sync is no
  substitute for power-loss qualification or hardware anti-rollback storage.
  ONNX parsing and execution still require an isolated resource-limited worker.
- Cache admission stops at 128 MiB or 1024 existing entries. Retention,
  audited disposal of expired results, safe garbage collection and recovery
  of lost state require operator policy. The synchronous worker allocates,
  signs and rewrites a bounded queue. No hard real-time claim applies.
- This profile consumes recorded positions, scalar facts and local tensors. Pose estimation,
  navigation control, arbitrary graphs, live dynamic camera workloads, GPU
  inference, hardware and flight are outside the evidence. Keep the
  [phase-one transport and safety gates](qualification.md#release-gates) open.
