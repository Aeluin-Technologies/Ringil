---
name: ringil-engineering
description: Use for changes to Ringil's embedded Rust contracts, telemetry adapters, perception, simulation and deployment policies.
---

# Ringil engineering

Read the scoped repository instructions and [phase status](../../../docs/phase-one.md).
This workflow adapts the [Galadril engineering skills](https://github.com/Aeluin-Technologies/Galadril/tree/f7a228e171809e00965dfffd974b85db341f2195/.agents/skills)
to local telemetry. Use the rows relevant to the change.

## Before editing

1. Identify the owner of the invariant, its callers, units, clock, lifetime and failure response.
   Check the source, Cargo lock and qualification record before using a library capability.
2. Write a failing test at the owning boundary and verify the diagnostic. Keep a reproducible
   counterexample. For refactors, characterize the existing behavior first.
3. Keep changes to upstream Rust libraries separate. Use the same immutable Git revision
   for all Galadril dependencies. Review Cargo and Nix hashes together.

## Review by boundary

| Galadril guidance | Ringil evidence to provide |
| --- | --- |
| Engineering | Domain types and application code stay in `ringil-core`. Map wire data in adapters. Verify the resolved dependency graph with `tools/test_architecture.py`. |
| Ontology | Change the owning GOL source and version together. Check the symbol, units and source digest. Mutate a predicate in a test and observe the decision. Reject unavailable facts, effects and foreign authority. |
| Distributed pipelines | Describe who admits, owns and settles each ticket. Test duplicate input, saturation, orderly stop and a rejected sample followed by a valid one. Keep each clock's replay fence independent. |
| Property tests | Use an independent oracle, exhaustive finite ranges or a bounded generator. Include invalid values and exact edges. Retain the smallest failing case. |
| Security | Trace data from ingress to publication. Keep the simulator isolated and disarmed. Deny flight commands, device access and implicit trust in metadata. Keep identity data out of outputs. |
| Observability | Check emitted OTLP parent IDs, rejection counts and latency units on loopback. Keep labels bounded and discard baggage. Exercise operation without a collector. |
| Performance | Preserve bounded queues and borrowed buffers. Report input, build profile, CPU, RSS, p50/p95/p99 and exclusions. Verify the same outputs before comparing times. |
| Code quality | Review every score from 10 through 30. Missing functions and higher scores fail. Check duplicate ownership of invariants before extracting helpers. |

## Verify and hand off

Run the focused tests and the [workspace gates](../../../README.md#run-locally).
Run `nix run .#test --accept-flake-config -- --coverage` for Rust changes.
The instrumented binary is unsuitable for latency measurements. Rebuild with the normal
test app before timed replays. Use the [qualification procedures](../../../docs/qualification.md#reproduction)
for affected transports. Keep known failures visible. Provide signed commits, versions,
results, experiments that were skipped and the evidence still required for deployment.
