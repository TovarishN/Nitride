# Joint transition synthesis

Base c62b87c; local branch codex/joint-transition-synthesis. Open Brain
unavailable; existing sources authoritative. Preserve primary checkout.

| Milestone | Acceptance |
|---|---|
| M1 | Exhaustive regional candidate collection, bounded fail-closed storage, shared proof/core and face calculus |
| M2 | Bounded midpoint-axis tree enumeration and compatible assignment search, deterministic global objective, no partial optimum; independent final certification |
| M3 | Gravity alternative rescues independently incompatible choices; alternate axis/tree tests and Rust/DSL/C# sequence parity |
| M4 | Workspace checks, guide, local clean commits |

Optimize sum of leaf weighted structural core scores plus per-split penalty,
then declared costs, then leaf count, then deterministic discovery.
Optimality only for finite admitted midpoint trees, ordered goal-prefix
DAGs, derived core variants. Static compatibility is adjacent-face proof,
runtime guards remain separate. No stateful physical stability guarantee.

## Completion ledger

- M1 — `da97a45`: shared regional candidate and boundary-proof machinery.
- M2 — `f1e0033`: joint bounded tree/strategy search and final certification.
- M3 — `0e8dd01`: Gravity alternative, differential execution and guards.
- M4 — guide, status and regression demonstrating beneficial refinement
  of an already certified root; larger split penalty selects the root.
  Workspace: 1,067 passed, 0 failed, 3 ignored; fmt clean; all-target,
  all-feature Clippy passed with the existing collapsible_if allowance.
  Gravity: 8,192 bitwise rows each in Rust and C#, 128 switches each,
  .NET 8.0.410 build clean.
