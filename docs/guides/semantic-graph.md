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
