# Multi-input typed synthesis

Base: typed relation algebra 7b79d1b, local branch codex/multi-input-synthesis.
Open Brain unavailable; repository is source of truth. Preserve primary checkout.

| Milestone | Acceptance |
|---|---|
| M1 | .nsynth role declarations and operation rules, exact catalog/finite profile contracts, ordered input roles, optional output capability proof, positive cost, bounded source and negative tests. |
| M2 | Bounded deterministic Dijkstra over immutable available-role sets; exact least declared cost within completed search, shared intermediates, multiple goals, static context prerequisites, distinct no-plan vs budget exhausted. |
| M3 | Owned synthesized graph/plan, reusable finite numeric evaluator, checked standalone C# direct emission, source-provenanced failures and cross-backend parity. |
| M4 | Gravity controller synthesized from six named inputs, checked DSL parity, C# fixture, full workspace tests/lint/docs and clean local commits. |

The author certifies rule role meanings and pure numeric contracts. No
automatic arbitrary algorithm invention, numeric constraints in search,
reassignment, side effects, arbitrary host invocation, or n-ary handlers outside
the finite intrinsic subset. Multiple inputs work through ordered unary/binary
operations; larger graphs emerge by composition. Costs are declared, not timings.

## Completion ledger

- M1: `5455ed8` — exact declarations and negative contracts passed.
- M2: `8656661` — deterministic minimum cost, shared DAG, context proof,
  no-plan and both exhaustion modes passed.
- M3: `74f8b4a` — reusable runner, checked direct C# emission, finite error
  provenance and recovery tests passed.
- M4: standalone Gravity fixture produces two outputs from six inputs, seven
  operations, declared cost nine and 17 visited states. 4,096 Rust/DSL/handwritten
  differential cases and 4,096 .NET 8.0.410 C# cases matched bit-for-bit,
  including signed zero; overlapping C# buffers and unchanged outputs on
  failure verified. Full offline workspace: 1,023 passed, 0 failed, 3 ignored.
  Formatting, diff check and all-feature/all-target Clippy (Rust 1.101.0,
  existing collapsible_if allowance) passed. Local commits only, no hosted CI.
