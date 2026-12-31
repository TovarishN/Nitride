# Typed relation algebra — bounded vertical slice

Base: merged PR #106, 2f55bbc. Open Brain unavailable; repository is source of truth.
Preserve existing primary checkout and branches. Work locally on codex/typed-relation-algebra.

| Milestone | Acceptance |
|---|---|
| M1 | Versioned .nrel syntax with catalog-grounded type and operation identities, user-defined capability nodes, directed/symmetric typed edges, unary costed conversions, declaration/arity/cardinality checks, byte origins. |
| M2 | Deterministic bounded relation queries with explicit proof paths. Equivalence is symmetric/transitive, refinement and capability implication directed/transitive, compatibility symmetric/direct, dependency directed/transitive, implementation via capability implication. Unknown/budget/no-proof distinct. |
| M3 | Least-cost unary conversion chains with exact nominal continuity and optional final capability, explicit context prerequisites, bounded search and blocked explanations. No inferred coercion from equivalence. |
| M4 | Reject contradictory symmetric facts (including equivalent endpoints) and cycles in strict refinement/implication or capability dependencies; explain source edges. Validate budgets and negative cases. |
| M5 | Runnable Gravity and parametric CAD-style cross-catalog proof; query original checked graph operation membership, compose declared conversions, run examples via independent host calculation; document limitations, full tests and local clean commits. |

The author asserts non-executable relations. Catalog signatures are checked; domain
facts, costs and host implementation semantics are not automatically proven. No arbitrary
inference language, generic theorem prover, n-ary invocation planner, solver integration,
production Gravity/CAD edits, or new IDE support. Each milestone reported after tests.

## Reports

- M1 passed: owned, catalog-grounded entities and typed relation declarations,
  exact signature/handler checks across supplied catalogs, explicit unary
  conversion cardinality and positive costs, duplicate and endpoint validation,
  bounded source/declaration size and byte provenance. Two focused tests pass.
- M2 passed: incident-edge indexed BFS with deterministic shortest proof
  chains, explicit direction and relation IDs (source spans via relation),
  bounded edge examinations, reflexive equivalence/refinement/implication,
  compatibility only through one asserted edge plus equivalence,
  no conversion/compatibility inference from unrelated facts. Three focused
  tests passed, including bad endpoint and budget exhaustion.
- M3 passed: deterministic positive-cost Dijkstra over exact unary
  catalog conversions, optional last-step capability proof, static context
  implication and transitive explicit operation prerequisites. Reports
  first missing prerequisite per blocked conversion, witness of supplied
  capability and global edge budget. Tests select cost 5 with calibrated
  context, cost 9 with only basic context, no path without context, and
  reject implicit equivalence coercion. Four focused tests passed.
- M4 passed: iterative cycle checks over equivalence classes reject strict
  refinement/implication and capability dependency cycles; compatibility
  contradictions (including aliases) report the involved declaration spans
  and equivalence evidence. Equivalence cycles remain legal. Deterministic
  equal-cost choice, exact budget exhaustion and oversized context rejection
  verified. Six focused tests passed.
- M5 passed: local operation aliases preserve catalog identity even when a
  type and constructor share a name; original graph terms bind with exact
  signatures and handler. The generated CAD language's typed clockwise
  sketch angle composes into a Gravity target by cost-4 two-step bridge or
  cost-1 calibrated direct bridge, both -1.570796327 rad and torque
  -1.132741229 N·m matching the handwritten controller. Length parameter
  stays 1,250 mm; angle misuse rejected. Inherited capability prerequisites
  are enforced without fabricating context. Eight algebra tests and 13
  controller tests pass; full workspace **1,019 passed, zero failed, three
  ignored**. Formatting and workspace all-target/all-feature Clippy passed
  (existing collapsible-if exception). [Guide, syntax and reproduction](../../guides/typed-relations.md).
  Costs are declared weights, not performance measurements. No actual CAD
  kernel, full Gravity integration, IDE integration, n-ary synthesis,
  arbitrary theorem proving, push, merge or release.
