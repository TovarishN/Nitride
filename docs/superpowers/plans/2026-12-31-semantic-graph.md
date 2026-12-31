# Nitride semantic graph milestone plan

Branch: `codex/semantic-graph`, based on local runtime milestone `5ac588d`.
Open Brain is unavailable; current repository code and documentation are the
source of truth. Preserve the user's primary checkout and the preceding branch.

| Milestone | Work and acceptance |
|---|---|
| M1 | Gravity integration contract: compile an opt-in generated controller adapter against the real Gravity MotorIntent type without modifying Gravity. Verify channel ownership, finite/physical input checks, torque bound, 60 Hz publication and eight substeps, repeated execution and zero allocations. Document the remaining real-simulation gate. |
| M2 | Checked reusable semantic graph from the numeric plan, with node type, operation, edges, input dependencies, source origins, named input slots and explicit capability classification. Stable deterministic graph inspection, reverse dependency query, graph validation and typed failure tests. |
| M3 | Bounded constraint algebra for checked numeric terms, nominal type checking for relations and targets, deterministic bounded one-variable interval/grid optimization with feasibility, objective, budget and unsatisfied source diagnostics. Use an actual typed DSL example and avoid false infeasibility claims from finite sampling. |
| M4 | Automatic differentiation on admitted scalar arithmetic with explicit derivative behavior at ties/nonsmooth nodes, finite guards and source-specific error. Verify analytical and central-difference slopes, chain rules and saturation cases against the controller. |
| M5 | Guarded transformations and backend selection using explicit capability and work estimates. Preserve finite failure order/output bits, avoid algebraic reassociation or effectful operations. Demonstrate and measure a sparse-update workload and compare against a dense workload; report measured limitations. |

Each milestone must have focused tests and a commit or ledger entry before
starting the next one. Final acceptance includes relevant crate tests,
formatting and all-feature Clippy, reproducible examples and benchmark evidence.
The scope is a vertical slice for finite numeric checked HIR (no general
effectful graph, universal solver, arbitrary code synthesis, or production
Gravity edits). Treat any external access failure as an explicit limitation.

## Milestone reports

- **M1 — passed (fixture).** Generated C# adapter compiled with the real
  Gravity `MotorIntent.cs` source. 600 frames, 4,800 substeps, bounded torque,
  trajectory endpoint identical to the handwritten fixture, zero allocated
  bytes and zero build warnings. Final target -0.5 rad; observed -0.4999985.
  [Integration notes](../../../examples/gravity-controller/integration/README.md).
  The full Gravity simulator cannot be modified in the current writable
  workspace; the actual articulated-solver gate remains open.
- **M2 — passed.** The new owned semantic graph preserves original checked
  operations, nominal types and origins, computes dependency masks
  independently and verifies them against the numeric plan, exposes
  reverse consumers and affected input queries, and emits deterministic DOT.
  Graph evaluation and optimized-plan results matched bit-for-bit on 1,024
  controller cases; tests also verified constant-folded operation identity,
  source files, unsupported operation rejection and deterministic export.
  Five controller tests passed. [Guide](../../guides/semantic-graph.md).
- **M3 — passed.** Nominally checked comparisons, Boolean predicates,
  diagnostic source evidence and bounded deterministic grid optimization
  operate over the checked graph. Joint position/torque example finds
  0.75 rad at zero torque; tests cover incompatible units, Boolean
  composition, invalid tolerance, no feasible sample and overflow at
  every sample. All six controller tests passed. Relations are composed
  by the embedding host, not yet native constraint syntax.
- **M4 — passed.** Reusable forward-mode partial derivatives for all
  admitted intrinsics. Controller analytical derivatives and central
  differences agree; tests cover both active and inactive saturation
  paths, strict and selected tie behavior, addition and division,
  invalid IDs and finite primal/derivative guards. Seven tests passed.
  Derivative units are output/input; no general dimensional type algebra
  or formal differentiability proof is claimed.
- **M5 — passed.** Guarded plan scheduling recommends sorted dependency
  lists only for sufficiently sparse single-input updates. Warm sparse
  and dense fallback runs preserve output bits, all trace bits and finite
  failure order versus the existing scan and original graph evaluator.
  The local 1,604-slot fixture measured 25.68x sparse speedup, 0.993x
  dense ratio and zero hot-path allocations. No default change.
  [Raw measurements](../../benchmarks/reports/benchmark-2026-12-31-semantic-scheduling.md).

## Final acceptance

- Rust formatting check passed.
- Affected crates (nitride, controller, core, codegen, prepare):
  450 passing tests, no failures or ignores.
- Workspace all-target/all-feature Clippy passed with warnings denied,
  retaining the pre-existing collapsible-if lint exception.
- Actual Gravity simulation integration remains an external gate.
  No Gravity repository edits, push, merge or release were performed.
- Final regenerated C# + real MotorIntent build: zero warnings/errors;
  the 4,800-substep fixture passed again with zero allocations.
