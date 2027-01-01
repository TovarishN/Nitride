# Correlation-aware semantic proof plan

Base cc9afdc; isolated local branch codex/correlation-aware-proofs.
Primary checkout preserved. Open Brain unavailable; existing sources authoritative.

| Milestone | Acceptance |
|---|---|
| M1 | Bounded affine facts with exact integer coefficients, conservative IEEE rounding residual, opaque fallback, cancellation/independence and exponent-range tests |
| M2 | Shared facts in optimizer, incremental search and whole-domain certificates; bit-preserving correlated branch specialization with provenance; regression checks |
| M3 | Gravity policy previously unprovable using intervals, now certified and specialized; Rust/checked DSL/emitted C# differential evidence including fallback |
| M4 | Workspace checks, guide and completion record; clean local commits |

Scope: correlations among immutable finite arithmetic values; not an arbitrary
SMT solver, real-number reassociation or proof of arbitrary physical constraints.
Runtime guards/fallback remain mandatory.

## Completion ledger

- M1 2ceffdf: sparse affine facts, conservative rounded residuals, opaque
  fallback, sampled exponent-range and exact identity/independence tests.
- M2 0b9f61c: shared proof facts, finite cancellation, correlated difference
  queries and policy certificates, exact min/max specialization with source
  evidence; 34 facade tests and existing Gravity tests passed.
- M3 b5c8532: proof-only and joint Gravity fixture certifies desired minus
  spring torque near [-1, -0.5], exact final torque difference [0, 0],
  specializes eight to four operations with two scratch slots. 8,192
  Rust/checked DSL/handwritten cases passed; emitted .NET 8.0.410 build clean
  (zero warnings/errors) and 8,192 independent C# cases passed.
- M4: workspace tests 1,051 passed, zero failed, three ignored; cargo fmt
  clean; all-target/all-feature workspace Clippy passed with warnings
  denied and existing collapsible_if allowance (Rust 1.101.0).
  [Guide](../../guides/correlation-aware-proofs.md) records assumptions,
  proof limitations and reproducible commands.

Local-only verification; primary checkout preserved, no push or merge.
