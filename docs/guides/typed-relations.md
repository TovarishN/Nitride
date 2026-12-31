# Typed relation algebra (experimental)

The relation layer connects catalog types and operations with author-defined
capabilities. It is not a solver for arbitrary equations and does not
execute a host operation on its own. It complements the numeric semantic
graph and .nsem profiles: the graph describes a checked program; relations
describe declared domain contracts between concepts.

## Declarations

Use a versioned line-oriented `.nrel` profile, with one declaration per
line, whitespace separators and `#` comments. Declare types and entities
before their use. For example, from the independently generated Gravity and
parametric CAD catalog fixture:

```text
relations 1
type ParametricCad.ClockwiseRadians
type ParametricCad.CounterclockwiseRadians
type GravityController.Angle
operation ParametricCad.ReverseWinding ParametricCad.ClockwiseRadians -> ParametricCad.CounterclockwiseRadians
operation ParametricCad.Bridge ParametricCad.CounterclockwiseRadians -> GravityController.Angle
capability UnitConvention
capability ControlTarget
capability AngleParameter
relation target-is-parameter refines ControlTarget AngleParameter
relation needs-convention depends ParametricCad.ReverseWinding UnitConvention
relation provides-target implements ParametricCad.Bridge ControlTarget
convert reverse-winding ParametricCad.ReverseWinding 2
convert to-gravity ParametricCad.Bridge 2
```

- `type NAME` binds a fully qualified catalog type; shared names denote
  shared nominal types. It does not certify their physical dimension.
- `operation NAME ARG... -> RESULT` requires all declared type endpoints
  and exact catalog signatures/handlers across the supplied catalogs.
  An alias, `operation ALIAS = CATALOG_ID ARG... -> RESULT`, allows a type
  and its constructor to share a catalog name without a relation-local
  collision. A catalog operation may have at most one declaration.
- `capability NAME` creates a named author assertion, not a proof of
  mathematical truth or runtime availability.
- `relation NAME KIND FROM TO` binds typed endpoints as below.
- `convert NAME OPERATION POSITIVE_U32_COST` binds an explicitly declared
  unary operation to its exact catalog endpoints. One conversion per
  operation; costs are additive author-provided weights, not measured
  latency. No conversion is inferred from equivalence or compatibility.

The maximum profile size is 1 MiB and 4,096 entity/relationship declarations.
Names and relation names are case-sensitive; relation-local entity IDs and
relationship IDs belong to one algebra. Declaration byte spans are retained
in the single profile source.

## Relation semantics

| Fact | Admitted endpoints | Query interpretation |
|---|---|---|
| equivalent | type/type or cap/cap | symmetric, reflexive, transitive |
| refines | type/type or cap/cap | directed, strict asserted edge; query includes equivalence and reflexivity |
| satisfies | cap/cap | directed implication, composing equivalence/refines/satisfies |
| depends | operation/cap or cap/cap | explicit directed dependencies, transitive query; no automatic equivalence substitution in this query |
| compatible | type/type or cap/cap | symmetric, one compatibility fact plus equivalence paths, not transitive |
| incompatible | type/type or cap/cap | symmetric explicit incompatibility plus equivalence paths |
| implements | operation/cap | one implementation fact then capability implication |

A query returns a shortest deterministic breadth-first chain of directed
`ProofStep` records. A reversed symmetric fact still identifies the original
declaration. Each step can be resolved to a relationship's name and source span.
`NoProof` is not a negative fact; `BudgetExceeded` is not a proof of absence.
Work budgets count incident edge examinations (including rejected edges),
1–1,000,000 per query. Reflexive proofs use zero edges.

Consistency checking collapses equivalence classes for validation only:
contradictory compatible/incompatible facts, incompatibility within an
equivalence class, cycles in the strict refinement/implication graph, and
cycles in the dependency graph are rejected with related declaration spans.
Use equivalence rather than mutually asserted strict refinement or
implication. Redundant equivalence cycles remain legal. This is a conservative
structural policy, not complete domain consistency checking.

## Composition

```rust
use nitride::relations::{Algebra, CompositionRequest};

let algebra = Algebra::parse(profile_source, &[&CAD, &GRAVITY])?;
let result = algebra.compose(CompositionRequest {
    from: algebra.id("ParametricCad.ClockwiseRadians").unwrap(),
    to: algebra.id("GravityController.Angle").unwrap(),
    goal: Some(algebra.id("AngleParameter").unwrap()),
    available: &[algebra.id("UnitConvention").unwrap()],
    budget: 2000,
})?;
```

The planner uses positive-cost Dijkstra over exact unary type transitions.
If a goal capability is given, the final conversion must implement it
directly or through an implication proof. Without a goal, equal start and
end types admit an empty plan. Equal total costs choose a deterministic
path using declaration state IDs and edge order, not a global lexicographic
or secondary cost objective.

Explicitly supplied context capabilities imply equivalent/refined/satisfied
capabilities. Every selected unary operation must meet its declared
prerequisites and inherited prerequisites of its promised capabilities:
the planner follows operation implementations, capability implication and
dependencies to collect the required capabilities. A promised capability
does not make itself or a prerequisite available. A requirement witness
names the source dependency and the supplied capability that satisfies it;
one may query the implication proof separately. All prerequisites are
checked against the static supplied context; no runtime or new context
capabilities are manufactured by earlier operations.

The single global budget counts incident edge examinations in context
closure, gate checks, implication searches and Dijkstra. A budget-exhausted
search returns no plan rather than an unproven optimum. Results distinguish
`Found`, `NoPath` and `BudgetExceeded`, plus first missing prerequisite per
blocked conversion encountered. `NoPath` is only relative to the declarations,
static context and unary planner, not a proof of physical impossibility.
The context list is bounded to 4,096 entries.

## Link to the checked program graph

`Algebra::operation_for_term(graph, term)` resolves the original operation
by its qualified catalog ID (including local aliases) and rechecks ordered
nominal inputs, result and handler. An undeclared operation or non-operation
returns None. A mismatch is a program-span-specific error, not a guessed
capability. Query the resulting operation for `Implements` to explain its
domain meaning, even after numeric optimization. This linkage neither
modifies the original graph nor replaces the independently checked .nsem
contract.

## Reproduce the domain proof

```sh
cargo test --locked -p nitride -p nitride-gravity-controller
cargo run --release --offline --locked -p nitride-gravity-controller
```

The [fixture profile](../../examples/gravity-controller/cad/Composition.nrel)
uses the Gravity and composed parametric CAD language catalogs. The CAD
fixture owns an explicit surface-syntax mapping for each chosen operation,
compiles the resulting typed expression and evaluates using independent
host bindings (negation and identity). Gravity then consumes that checked
numeric angle and compares its torque against the handwritten reference.

| Context | Selected steps | Declared cost | Angle rad | Torque N·m |
|---|---|---:|---:|---:|
| UnitConvention | reverse winding, bridge | 4 | -1.570796327 | -1.132741229 |
| CalibratedBridge | direct sign conversion | 1 | -1.570796327 | -1.132741229 |
| None | no path; missing prerequisites | — | — | — |

The source sketch uses positive clockwise radians; Gravity uses the
opposite sign. The 1,250 mm length parameter remains a length, and the
planner and typed checker reject a length-to-angle bridge. The original
Gravity Spring term has a two-edge proof of ForceComputation through
ActuatorEffort. This is a standalone parametric angle/length fixture, not a
CAD geometry kernel or production Gravity integration. Costs 4 and 1 are
declared weights, not a performance benchmark.

The syntax is embedding-only: no .nproj integration, native IDE tooling,
arbitrary author inference rules, n-ary operation synthesis, automatic
semantic proof, or generic execution of composed chains. Catalog handler
vocabulary remains unchanged. The author still owns the domain facts,
conversion implementations, units and costs; the engine checks typed
connectivity, structural consistency and bounded composition.
