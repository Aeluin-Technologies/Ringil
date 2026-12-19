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

## Rust contracts and lint policy

Follow the [engineering guidance](https://github.com/Aeluin-Technologies/Galadril/blob/f7a228e171809e00965dfffd974b85db341f2195/.agents/references/ENGINEERING.md).
When updating the Galadril revision, compare the workspace lint tables,
`clippy.toml` and `rustfmt.toml` at that revision. Update the policy test first.
Each member inherits `lints.workspace = true`. Keep rules in the root manifest.

- Validate wire data before admission. Keep units, clock domains and valid ranges
  explicit. Use private fields and checked constructors for constrained values.
  Preserve the rejected condition in a typed error. Test the exact boundary,
  both adjacent failures and the state of the next accepted sample.
- Document public contracts in English. Explain ownership, ordering, side effects,
  resource bounds and guarantees on failure when callers depend on them.
  Use Rustdoc `# Errors` for actual failure conditions and `# Panics` where
  applicable. Ringil forbids unsafe code. Check caller obligations under
  `# Safety` when reviewing upstream bindings. Run examples as doctests.
- Borrow payloads, reuse scratch space and check conversions and slice access.
  Keep blocking work off executors. Bound queues and test overload. Never
  discard a fallible result or hold a lock across an await.
- Resolve warnings in production, tests and examples. If a lint is demonstrably
  inapplicable, use the narrowest `#[expect(..., reason = "...")]` and explain
  the invariant that makes it safe. Stale expectations fail the build.
- Format with `nix develop --accept-flake-config --command cargo fmt --all`.
  Only the formatter uses a pinned nightly. Check Clippy on both feature sets
  and build Rustdoc via the Nix test app before reviewing coverage.

## Verify and hand off

Run the focused tests and the [workspace gates](../../../README.md#run-locally).
Run `nix run .#test --accept-flake-config -- --coverage` for Rust changes.
The instrumented binary is unsuitable for latency measurements. Rebuild with the normal
test app before timed replays. Use the [qualification procedures](../../../docs/qualification.md#reproduction)
for affected transports. Keep known failures visible. Use Conventional Commits and `git commit -s -S`. Provide versions,
results, experiments that were skipped and the evidence still required for deployment.
