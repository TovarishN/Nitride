# Adaptive certified domains

Base f06b4f3; local branch codex/adaptive-certified-domains.
Open Brain unavailable; existing sources authoritative. Preserve primary checkout.

| Milestone | Acceptance |
|---|---|
| M1 | Deterministic disjoint binary64 input partitions, explicit axes, adjacent/subnormal/extreme/signed-zero coverage |
| M2 | Proof-only regional joint compilation, global work and per-cell bounds/depth/leaves, no partial executable, region evidence; guarded Rust and C# dispatch |
| M3 | Gravity fixture uses different admitted strategies on different regions, no globally certified strategy; Rust/DSL/C# bitwise boundary and failure evidence |
| M4 | Workspace checks, guide, local clean commits |

Only complete coverage of the caller's root domain admits an executable.
An outside-domain input is an explicit error (no arbitrary strategy fallback).
Strategies need not be mutually equivalent; policy and author's rule admission
are the contract. Partitioning is deterministic bounded refinement, not global
optimization over all possible partition trees.

## Completion ledger

- M1 c4994d1: finite disjoint binary64 partitions, explicit depth-cycled
  axes; adjacent floats, signed zero, subnormals, extremes and 8,192
  sampled bit-pattern split attempts tested.
- M2 3974e59: proof-only regional joint compilation, bounded refinement,
  per-cell evidence and complete coverage or no executable; reusable Rust
  runner, standalone C# emitter, one-/two-/four-leaf tests, exact boundary
  dispatch and failure after partial discovery.
- M3 bd3e3f0: Gravity root NoCertifiedPlan, two certified leaves in three
  attempts, 18,130 total work units; lower spring-only core 5 to 2 ops,
  upper PD core 7 to 4 ops. 8,192 Rust/checked DSL/handwritten cases passed;
  emitted C# (.NET SDK 8.0.410) built with zero warnings/errors and passed
  8,192 independent rows, including exact split and adjacent value.
- M4: workspace tests 1,057 passed, zero failed, three ignored; cargo fmt
  clean; all-target/all-feature workspace Clippy with warnings denied and
  existing collapsible_if allowance passed (Rust 1.101.0).
  [Guide](../../guides/adaptive-certified-domains.md) covers limitations
  and reproducible verification.

Local-only verification. Primary checkout preserved. No push or merge.
