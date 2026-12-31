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

## Completion ledger

- M1: `ffe71a0` — exact policy declarations and negative contracts.
- M2: `0834873` — separate producer histories, deterministic least cost,
  resource/constraint rejection, work and state exhaustion tests.
- M3: `d6c745f` — guarded reusable evaluation and exact-bit C# policy guards;
  hidden constraint roles, unseen inputs, finite failures and recovery tests.
- M4: full PD selected at declared cost 9, 7 steps, 9 work and 56 scratch
  units (17 admitted states); spring-only selected at cost 6, 5 steps,
  6 work and 40 scratch units (24 admitted states). Strict predicates with
  the smaller budget produce NoPlan across two supplied sample rows.
  8,192 Rust/checked DSL/handwritten cases and 8,192 emitted C# cases matched
  bitwise; overlapping buffers, failure atomicity and recovery verified.
  .NET SDK 8.0.410; full offline Rust workspace 1,027 passed, 0 failed,
  3 ignored; fmt, diff check and all-feature/all-target Clippy (Rust 1.101.0,
  existing collapsible_if allowance) passed. Local commits, no hosted CI.
