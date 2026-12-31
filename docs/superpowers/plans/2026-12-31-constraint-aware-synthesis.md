# Constraint-aware synthesis

Base d4ec4de, local branch codex/constraint-aware-synthesis. Open Brain is
unavailable; current sources are authoritative. Preserve primary checkout.

| Milestone | Acceptance |
|---|---|
| M1 | Versioned policy, complete per-rule resource estimates, resource and operation budgets, finite role range and same-nominal-type tolerance predicates, source diagnostics and rejection tests. |
| M2 | Bounded deterministic cost-optimal search over distinct candidate histories; sample constraints, resource pruning, static context, no-plan versus exhaustion, rejection evidence. |
| M3 | Rust and standalone C# enforce policy on every subsequent evaluation, finite checks, source evidence, no partial output. |
| M4 | Gravity strategy selection with resource/accuracy tradeoff, cross-backend parity and failure checks, full workspace tests/lint/docs and commits. |

Resource estimates are additive author claims, not actual measured latency or
peak memory. Numeric feasibility is only proven for the supplied finite
sample rows, not continuous domains; runtime guards reject violations.
