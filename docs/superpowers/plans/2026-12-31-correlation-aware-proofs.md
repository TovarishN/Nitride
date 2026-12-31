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
