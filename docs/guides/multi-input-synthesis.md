# Multi-input typed program synthesis

Experimental embedding API: `nitride::synthesis`. It connects the
[typed relation algebra](typed-relations.md) and [finite semantic profiles](declarative-semantics.md)
to executable, multi-output numeric plans.

A versioned declaration describes named immutable roles and admissible rules:

```text
synthesis 1
slot target GravityController.Angle
slot position GravityController.Angle
slot difference GravityController.Angle
rule error GravityController.AngleError target position -> difference cost 1
```

Roles are distinct even when their nominal types match. Order matters.
Append `capability NAME` to a slot to require an implements proof for every
producing operation. The caller certifies any externally supplied role
(including its capability). Rule declarations must match existing .nrel
operations and exact .nsem finite intrinsic signatures and handlers.
The rule author certifies the meaning of the mapping from ordered input roles
to output role; the engine does not infer that meaning from the types.
Costs are positive author-supplied integers, not measured latencies.

## Search

Construct `Synthesis::parse(source, &algebra, &[&profile])` and resolve names
with `slot_id`. Call `plan(Request { available, goals, context, budget,
max_states })` with supplied roles, desired roles and explicitly supplied
static context capabilities. The request input and goal order is the plan ABI.

The algorithm runs Dijkstra on immutable sets of available roles. Each rule
adds exactly one role, never overwriting any value. Shared intermediates are
paid for once; it finds the minimum total declared cost for the entire goal
set when search completes. Equal costs retain the first predecessor, using
state bitmask order and declaration order. Context requirements, including
inherited dependencies, must be satisfied by the static available capability
closure. Producing a numeric slot does not dynamically add context.

Results distinguish Found, NoPlan, and BudgetExceeded (work or unique-state
limit). Search exhaustion never publishes an unproven candidate. Evidence
includes blocked rule IDs and missing prerequisites, work and states visited,
and the selected steps with source spans, exact catalog IDs, output capability
proofs and context witnesses. Source size is limited to 1 MiB, 64 roles and
1024 rules; request limits are 1–1,000,000 work units, 1–100,000 unique states
and 4096 supplied context entries. State space can be exponential; this is
a bounded small-domain planner, not a guarantee of tractable general synthesis.

## Execute and emit

The owned plan exposes its slots, ordered inputs and outputs, selected steps
and total cost. `plan.runner().evaluate(&input)` uses reusable scratch buffers,
validates every supplied input and computed value is finite, and returns
outputs in request order. Failures identify the rule ID and source span.
`plan.emit_csharp()` emits standalone .NET code with the same finite checks
and output order, with no arbitrary source identifiers injected. Its
`Evaluate(ReadOnlySpan<double>, Span<double>)` publishes only after all steps
succeed and supports overlapping input and output buffers.

## Gravity demonstration

`examples/gravity-controller/synthesis/Controller.nrel` and
`Controller.nsynth` declare seven operations over six input roles. The goal
is both clamped torque and unclamped desired torque. The plan selects seven
steps, total cost nine, and visits 17 states. The bounded-torque capability
requires a supplied ValidTorqueLimit context; removing it blocks the plan.
The embedding owns validation of that physical condition, not the planner.

The fixture translates selected catalog IDs into DSL spellings, independently
checks and executes that DSL, compares both outputs to handwritten formulas,
and exports the synthesized DSL, C# and rule provenance TSV. On this local
checkpoint, 4,096 Rust/checked DSL/handwritten cases and 4,096 emitted .NET 8
cases matched bit-for-bit, including signed zero; the C# test also checks
overlap and unchanged outputs on arithmetic and invalid-input failures.

```sh
cargo test --locked -p nitride-gravity-controller synthesis_demo
cargo run --locked --release -p nitride-gravity-controller -- target/synthesis-verification
cp examples/gravity-controller/synthesis/{Program.cs,SynthesisParity.csproj} target/synthesis-verification/synthesis/
cd target/synthesis-verification/synthesis
dotnet run -c Release --project SynthesisParity.csproj
```

This does not invent algorithms outside the rule library, prove role
equivalence, perform dynamic numeric constraint solving during search, manage
effects or invoke arbitrary host actions. Only admitted unary/binary finite
intrinsics are executable, though complete plans accept many inputs and
outputs. No IDE integration, automatic DSL spelling generator, or actual
Gravity simulator integration is claimed.
