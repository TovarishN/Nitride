# Experimental semantic graph

The `nitride::semantic_graph::Graph` is an owned, deterministic graph of
checked finite numeric HIR. It uses the same explicit type, input and
intrinsic contracts as the numeric plan, with no arbitrary host execution.
Unlike the optimized execution plan, the graph retains the original
operation even after folding or common-subexpression reuse. Each node has:

- local HIR identity, nominal type, original/rewrite origins and source span;
- typed operation id and ordered operand edges, or a reference, input or
  literal;
- transitive input dependency mask and reverse direct consumers;
- explicit value, smooth-in-domain arithmetic or piecewise arithmetic
  capability.

The graph rejects unsupported/effectful operations through numeric-plan
preflight. The graph's own evaluator visits original operations in order,
independently of optimized evaluation. An input dependency or graph term
ID belongs to that graph only. An embedding maps joined byte spans using
`ProgramSource` as in the controller example. The model describes a closed
numeric subset, not arbitrary languages or a persisted graph format.

Run the controller example with an output directory to write
`semantic-graph.dot` (Graphviz) alongside the C# and provenance files.
Queries use `nodes()`, `users(term)`, `affected(input_slot)`,
`inputs()` and `outputs()`. The plan is available via `plan()`.

## Typed constraints

`nitride::constraints::Constraints` builds comparisons of graph term IDs
with matching nominal types. It provides at-most, at-least, absolute
tolerance, conjunction, disjunction and negation. Evaluation returns
the root truth and reachable atomic comparisons with values and source
spans (a false atom under OR/NOT is not always a violated constraint).
The controller's `constraints.control` demonstrates a bounded joint
angle with torque magnitude minimization under a torque limit. The
host assembles predicates from checked DSL expressions; constraint
declarations are not yet a DSL syntax feature.

`solve_grid` searches one named input slot with typed bounds and a
budget of 2–100,000 samples. It returns the first sampled minimum,
sample counts, first numerical failure and source evidence. A
`NoFeasibleSample` result is not proof of infeasibility, and a sampled
optimum is not a global optimum. Numerical errors remain distinct from
false predicates.
