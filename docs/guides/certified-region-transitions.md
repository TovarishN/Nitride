# Certified region transitions and guarded accepted sequences

Experimental Rust embedding API in `nitride::semantic_pipeline`.
This extends [adaptive certified domains](adaptive-certified-domains.md):
an individually certified strategy in each region does not establish that
switching between regions is compatible. Transition contracts add
cross-region proof obligations and optional stateful sequence guards.

## Compile

```rust
use nitride::semantic_pipeline::{
    compile_transitioned, OutputLimit, PartitionOptions, TransitionOptions,
};
use nitride::synthesis::{Request, constrained::Policy};

fn example(policy: &Policy<'_, '_>, request: Request<'_>,
           partition: PartitionOptions<'_>, row: &[f64]) {
    let report = compile_transitioned(policy, request, partition, TransitionOptions {
        boundary_limits: &[OutputLimit { output: 0, max_delta: 1e-12 }],
        step_limits: &[OutputLimit { output: 0, max_delta: 0.25 }],
        adjacent_only: true,
        min_dwell: 2,
        boundary_work_budget: 1000,
    }).unwrap();
    println!("{:?}", report.status);
    if let Some(compiled) = report.compiled {
        let mut runner = compiled.runner();
        println!("{:?}", runner.evaluate(row));
        println!("{}", compiled.emit_csharp());
    }
}
```

Output limits use public goal indices, not hidden stage indices, and
inclusive finite nonnegative tolerances in the goal's nominal units.
Duplicate or out-of-range indices, nonfinite/negative tolerances and
invalid work budgets are rejected. An empty limit list does not constrain
that class of differences. No new DSL syntax is necessary.

`analyze_boundaries(&partition, limits, budget)` can inspect a previously
compiled partition without changing it. `certify_transitions(partition,
options)` consumes such a partition and creates a transition wrapper only
when every requested boundary obligation holds. The integrated
`compile_transitioned` first runs proof-only regional synthesis, then
certifies the result. It never publishes the bare partition executable in
its report, including on failure. It does not backtrack to alternate
regional strategies or split trees if the selected result is unproven.

## Boundary proof

Two leaves share a face if exactly one axis is disjoint with consecutive
finite binary64 endpoints, and all other axes have a nonempty overlap.
Diagonal-only contact or greater gaps are not face-adjacent. Each face
uses the maximum of the lower region and minimum of the upper region on
its split axis; the tangential axes use their common intersection.
The proof compares both sides at the *same* tangential input row, not
arbitrarily different points in two boxes. Both signs of numerical zero
are included when the bound contains zero.

The original selected typed DAGs are analyzed in one bounded fact arena.
Shared input values get common symbolic atoms; the split coordinates
have distinct identities. Identical ordered intrinsic applications on
identical expression identities share a fact, even for opaque nonlinear
operations whose arbitrary arithmetic correlations cannot be represented.
The [bounded affine calculus](correlation-aware-proofs.md) retains
conservative binary64 roundoff. No reassociation or approximate algebra
is used. The output evidence encloses the original rounded upper-side
output minus the lower-side output. A symmetric tolerance proves both
transition directions. Numeric equality does not imply equality of
signed-zero bit patterns.

This is a proof over **adjacent representable rows** with equal other
coordinates, not real-number continuity or a bound on arbitrary
multi-dimensional input jumps. Unknown or an enclosure too wide for a
requirement remains unproven, not a counterexample. No obligations exist
for a single leaf or for an empty boundary limit list.

The partition's at-most-64 leaves bound the enumeration to 2,016 unordered
pairs. Work budget 1–1,000,000 uses abstract units: 1 + input count per pair;
1 + both lowered term counts + limit count per analyzed face with
nonempty limits. Lowering the bounded regional DAGs and fixed-size
bookkeeping are not measured CPU work. Each admitted face has proof
evidence per requested output and first unknown term/span if any.

| Status | Meaning |
|---|---|
| Compiled | Complete root partition and all requested boundary proofs |
| PartitionFailed | Underlying partition was unproved, incomplete or interrupted |
| BoundaryUnproven | Selected partition did not certify every boundary limit |
| BoundaryBudgetExceeded | Work capacity interrupted boundary enumeration/proof |

A report retains partial diagnostic evidence, but no transition executable
on any failure. Regional search and boundary budgets are separate.
No global optimality over possible alternative strategies or trees is
claimed.

## Accepted sequence semantics

Each transition runner is an independent sequence object. It stores only
the last accepted region, a saturating u32 accepted-call dwell count, and
last published public outputs. Numeric strategies themselves remain
immutable and stateless.

1. Validate input and run the selected certified region, staging all
   original guarded outputs.
2. On a region change, if adjacent_only is enabled, require face adjacency
   of the previous and proposed region IDs. Nonadjacent jumps (including
   diagonal jumps) are rejected.
3. On a region change, require previous accepted dwell >= min_dwell.
   The first accepted call in any region counts as one; every accepted
   call in the same region increments the count. Zero disables dwell.
4. For every successive accepted-call candidate, including same-region
   updates, test each requested rounded absolute output difference against
   its step limit. Nonfinite difference (e.g. overflow) fails.
5. Commit region, dwell and last output only after all guards succeed.
   The first call has no prior-state constraints.

Dwell counts successful evaluations, not seconds, physics substeps or
rejected calls. It is not overlapping-domain hysteresis. Boundary proof
alone does not enforce a small actual jump: even adjacent regions can
receive far-apart input rows, which is why step limits are independent.
A rejected switch never runs the previous strategy outside its domain,
returns a held old output as valid, or silently relaxes a policy. The host
must decide recovery. This is a fail-closed sequence contract, not
closed-loop control stability, arbitrary state migration or guaranteed
progress for every input sequence. Explicit reset discards the previous
accepted state and re-enables first-call semantics.

Rust returns (RegionSelection, public output slice) and exposes state()
and last_output() for the last accepted snapshot. Errors distinguish
partition errors, nonadjacent switches, insufficient dwell and output
step delta. The runner allocates reusable buffers at construction; accepted
and rejected evaluations do not need new buffers.

The standalone generated C# sealed NitrideTransitionPlan has a stateful
instance Evaluate(ReadOnlySpan<double>, Span<double>) returning
(int Region, int Variant), PreviousRegion (-1 when reset), AcceptedDwell
(0 when reset) and Reset(). It keeps the original partition class and
per-call staging private. Output and accepted state are unchanged on
rejection, including output/input aliasing. Use one instance per sequence;
no concurrent mutation of an instance is supported.

## Gravity acceptance

The previous adaptive controller's spring-only to full-PD switch at
target 0.5 has a rounded output jump of -1.9999999999999996. A
1e-12 adjacent-face limit rejects that existing partition, even though its
regions independently certify the torque policy.

A second **deliberately constructed torque-magnitude fixture** adds a typed
negative-spring alternative on the negative target region. It is not a
signed PD controller, nor a proposed real robot strategy. Domain: target
[-0.5, 0.5], position 0, velocity 0, stiffness 4, damping 2, limit [4, 8].
Policy requires desired torque [0, 2] and zero final clamp deviation.

| Region | Strategy | Declared cost |
|---|---|---:|
| [-0.5, 0] | Reflected spring magnitude | 7 |
| [next_up(0), 0.5] | Spring only | 6 |

The exact adjacent-face numerical difference is four minimum positive
binary64 subnormals (approximately 2e-323), satisfying the 1e-12
requirement. Partition work is 27,541 units and boundary proof work is
32 units. Adjacency-only switching, minimum accepted dwell of two and
maximum per-step torque delta 0.25 are enforced.

8,192 successive accepted Rust rows (128 switches) matched original
regional checked policies, independently checked DSL and handwritten
formulas bit-for-bit. C# independently passed the same 8,192 rows,
with overlapping input and output buffers also exercised on a separate
sequence. Rejected dwell, step, nonfinite and outside-domain calls
leave state/output unchanged, and reset and signed-zero/adjacent-subnormal
switch behavior are checked. Nonadjacent switches are additionally
covered by a four-region Rust fixture. The emitted .NET 8.0.410 build
has zero warnings/errors. There is no live Gravity integration,
measured simulator speedup or physical switching stability claim.

```sh
cargo test --locked -p nitride-gravity-controller transitions_demo
cargo run --locked --release -p nitride-gravity-controller -- target/transitions-verification
cp examples/gravity-controller/transitions/{Program.cs,TransitionParity.csproj} \
  target/transitions-verification/transitions/
(cd target/transitions-verification/transitions &&
  dotnet run -c Release --project TransitionParity.csproj)
```

Use a locally installed net8.0 reference pack (verified on SDK 8.0.410).
Exports include emitted C#, the two original checked DSL strategies with
rule maps, rejected/accepted boundary evidence and partition search
diagnostics.

The separate [joint transition synthesis](joint-transition-synthesis.md) API explores alternative midpoint-axis trees and regional strategy combinations with compatibility integrated into its bounded objective. The certification-only APIs in this guide retain their original behavior.
