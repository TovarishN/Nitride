# Adaptive certified execution by domain partitioning

Experimental API: `nitride::semantic_pipeline::compile_partitioned`.
Build a finite tree of certified numerical strategies for a rectangular
input domain, including domains that no single admitted strategy can prove.
This composes [proof-driven strategy search](proof-driven-search.md),
[correlation-aware proofs](correlation-aware-proofs.md), and the existing
[unified policy runtime](unified-semantic-pipeline.md).

## Compile

```rust
use nitride::semantic_pipeline::{compile_partitioned, CoreLimits, PartitionOptions};
use nitride::semantic_optimizer::{Interval, Weights};
use nitride::synthesis::{Request, constrained::Policy};

fn example(policy: &Policy<'_, '_>, request: Request<'_>,
           domain: &[Interval], row: &[f64]) {
    let report = compile_partitioned(policy, request, PartitionOptions {
        domain,
        axes: &[0], // indices in available-role input order
        weights: Weights { operations: 10, checks: 1, scratch_slots: 1 },
        limits: CoreLimits { operations: Some(4), ..CoreLimits::default() },
        max_depth: 4,
        max_leaves: 16,
        work_budget: 500_000,
    }).unwrap();
    println!("{:?} work={}", report.status, report.work);
    if let Some(compiled) = report.compiled {
        let mut runner = compiled.runner();
        println!("{:?}", runner.evaluate(row));
        println!("{}", compiled.emit_csharp());
    }
}
```

This is a proof-only request: every leaf uses `compile_joint` with no sample
rows. Static context evidence, author-declared typed operations, estimated
resource constraints and all numeric policy predicates are preserved in
every region. There is no inferred equivalence between author-admitted
alternative strategies. Input domain order is the request's available-role
order. Axes must be unique valid indices. An empty axis list admits only a
single successful root; singleton axes are skipped.

## Refinement and coverage

Try joint compilation over the root box. If it succeeds, publish that leaf
without refinement. If an exhaustive regional search reports NoCertifiedPlan
or NoOptimizedPlan, bisect the first eligible axis in the caller's axis order
cycled by tree depth. If the child's proof fails exhaustively, continue
recursively. Search proceeds left-first depth-first; leaf IDs are assigned
in that order. This deterministic greedy algorithm does not explore every
possible split or optimize the tree globally. It does not split a successful
cell just to seek faster strategies, nor search alternative split points
when the chosen refinement fails.

For finite distinct endpoints low and high, compute an overflow-safe
arithmetic midpoint cut; if it rounds to the upper endpoint, use low.
The left box includes values up to cut; the right begins at cut.next_up().
There are no representable binary64 values between these endpoints.
Consequently the child boxes are disjoint and cover all finite
representable parent rows, even at adjacent floats, extremes and
subnormals. Both signed zero values belong to the same numerical region.
Only the chosen axis changes. This is coverage of representable binary64
inputs, not a decomposition of all real numbers into disjoint closed boxes.

## Bounds and outcomes

A request's existing work limit (1–1,000,000) and policy state limit
(1–4,096) apply to each cell. The aggregate work budget is 1–10,000,000
abstract units; charge one per entered cell, then the regional compiler's
examined work. Remaining work caps the next regional search. Depth counts
splits from the root (0–32), and leaf limit is 1–64; each split reserves both
child slots. At most 127 cells can reach regional compilation for a 64-leaf
tree. No hidden retries, unbounded searches or dynamic runtime planning.
A state or work interruption never justifies a split or a provisional
winner.

| PartitionStatus | Meaning |
|---|---|
| Complete | Every root row belongs to exactly one certified leaf |
| Uncovered | An exhausted cell has no eligible further split, or its result could not be independently confirmed |
| PartitionLimitExceeded | An eligible split would exceed depth or leaf capacity |
| BudgetExceeded | Aggregate work, cell work, or cell state capacity interrupted the search |

A report retains visited boxes, depth, regional status, work/states,
first proof-rejection evidence and ranking statistics, selected declared
cost if applicable, and chosen split. Failure includes its box, depth,
regional status (if attempted) and precise reason (global work, cell
work/states, depth/leaves, no further split, or unconfirmed certificate).
There is no partial executable or selected plan for failed coverage, even
if some earlier regional attempts succeeded. Invalid request/options
return PartitionError instead.

## Runtime and code generation

`CompiledPartition::tree()` exposes the immutable dispatch tree;
`regions()` exposes each leaf's original plan, certificate, origins,
preferred core and metrics for inspection. Use `runner()` at the
partition level, not a region's own dispatcher for arbitrary inputs.

The Rust runner returns (RegionSelection, public output slice);
RegionSelection contains the selected region index and optimizer variant.
It checks exact input length and all finite inputs before checking root
domain membership, then traverses one branch per split using <= cut.
Reusable region runners are allocated once, with no allocation in
successful evaluation. All original numeric and policy guards remain
in the checked leaf wrapper. There is no arbitrary fallback outside the
root: the caller gets an explicit OutsideDomain error with the original
input slot. Numeric/policy errors from a leaf retain regional identity
and original rule/policy provenance.

The emitted standalone C# class is NitridePartitionedPlan with
`Evaluate(ReadOnlySpan<double>, Span<double>)` returning
(int Region, int Variant). It guards both span lengths, finite inputs and
root membership before dispatch, and all region classes are private.
Exact-bit literals preserve split points and domain endpoints. Each leaf
stages checked outputs, so overlapping input/output spans are supported
and rejected input leaves the output unchanged. Outside-root errors
throw ArgumentOutOfRangeException rather than silently selecting a
strategy. No physical safety claim is implied by numeric proofs.

Core limits apply to preferred direct execution cores within each leaf.
The root and branch checks, leaf dispatch checks, predicate guards and
total resident memory of all region runners are additional overhead.
Structural counts do not measure end-to-end execution latency.

## Gravity acceptance

The standalone example admits full PD and explicitly approximate
spring-only strategies from the existing typed rule library. Domain:
target [0, 1], position 0, velocity 1, stiffness 4, damping 2, limit [4, 8].
The illustrative policy requires desired torque [0, 2] and zero
deviation of final torque from desired torque.

For the root, spring-only yields [0, 4], full PD [-2, 2]; neither can
certify the range. One split at target 0.5 yields two certified regions:

| Target region | Strategy | Declared cost | Operations before / after | Scratch slots |
|---|---|---:|---:|---:|
| [0, 0.5] | Spring only | 6 | 5 / 2 | 1 |
| [next_up(0.5), 1] | Full PD | 9 | 7 / 4 | 2 |

Joint compilation attempts three cells (root rejected, two accepted),
using 18,130 abstract work units in total. A one-unit-smaller aggregate
budget exhausts after a completed leaf and publishes no executable.
Both region cores meet the four-operation limit. The strategy switch is
deliberately discontinuous: target 0.5 yields 2, and the next
representable angle yields 4.440892098500626e-16. The policy admits
both outputs, but no continuity, switching stability, PD-equivalence or
physical controller suitability has been established. This is a
deliberately constructed fixture, not a live Gravity integration.

Each region passes 4,096 bitwise Rust cases checked against its original
policy runner, independently checked DSL and handwritten formulas.
Emitted .NET 8.0.410 C# matches the same 8,192 total rows, including exact
split endpoints/adjacent values, signed zeros, overlapping buffers,
nonfinite-before-domain error ordering, wrong lengths and unchanged output
on rejection. The C# build reports zero warnings/errors.

```sh
cargo test --locked -p nitride-gravity-controller partition_demo
cargo run --locked --release -p nitride-gravity-controller -- target/partition-verification
cp examples/gravity-controller/partition/{Program.cs,PartitionParity.csproj} \
  target/partition-verification/partition/
(cd target/partition-verification/partition &&
  dotnet run -c Release --project PartitionParity.csproj)
```

Use a locally installed net8.0 SDK/reference pack (verified on 8.0.410).
Exports include generated guarded C#, per-region checked DSL and provenance
TSVs, certificate reports and partition tree/attempt evidence. Verification
is local; no hosted CI or real simulator measurements are claimed.

The opt-in [certified region transitions](certified-region-transitions.md) API checks adjacent-face compatibility, and can impose runtime step bounds, adjacency and accepted-call dwell on the selected partition. Its standalone Gravity fixture rejects the discontinuity demonstrated here.

For objective-driven refinement of successful cells and alternate split-axis exploration, see the bounded [joint transition synthesis](joint-transition-synthesis.md) API. The greedy partitioner above is unchanged.
