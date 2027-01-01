# Proof-driven strategy search

Base f6ae94f, local branch codex/proof-driven-search. Open Brain unavailable;
current source authoritative. Preserve primary checkout.

| Milestone | Acceptance |
|---|---|
| M1 | Propagate finite interval bounds during policy search; prune unprovable immutable transitions and predicates, separate proof evidence, proof-only requests, no-certifiable-plan versus exhausted, shared proof calculus and tests. |
| M2 | SearchProven compilation and joint bounded optimized-core ranking over certified ordered goal-prefix DAGs; deterministic preferences, hard core count limits, no optimized candidate vs budget, no partial result on exhaustion. |
| M3 | Gravity chooses a more costly certified alternative hidden by samples, joint ranking selects by optimized work, verified Rust/checked DSL/.NET guarded output and fallback. |
| M4 | Full workspace tests, formatting and lint, guide/evidence, clean local commits. |

Proof failure is not physical infeasibility. Certificates use rectangular
finite-f64 intervals and exact self-tolerance; no arbitrary correlation or
continuous constraint narrowing. Joint objective is structural direct-core
metrics, not measured speed or live simulator performance. Original resource
estimates and outside-domain runtime policy guards remain unchanged.


## Completion ledger

- M1 7de2098: shared conservative interval admission, proof-only requests,
  distinct proof rejection evidence and exhaustion; regression tests pass.
- M2 39e02b1: SearchProven compilation and ordered joint ranking, enforced
  preferred-core limits, deterministic ties and no partial results.
- M3 abad521: Gravity certified and joint fixtures, 16,384 bitwise
  Rust/checked DSL/handwritten cases and the same 16,384 independent emitted
  C# cases (.NET SDK 8.0.410); two builds each zero warnings/errors.
- M4: workspace tests 1,044 passed, zero failed, three ignored; formatting
  clean; workspace all-target/all-feature Clippy passed with warnings
  denied and existing collapsible_if allowance (Rust 1.101.0).
  Documentation and reproducible commands in
  [the guide](../../guides/proof-driven-search.md).

Local-only verification. Primary checkout preserved; no push or merge.
