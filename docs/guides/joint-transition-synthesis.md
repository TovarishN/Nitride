# Joint synthesis of partition trees, regional strategies and transitions

Experimental Rust embedding API: `nitride::semantic_pipeline::compile_joint_transitions`.
The original [adaptive partitioner](adaptive-certified-domains.md) and
[transition compiler](certified-region-transitions.md) independently select
a best regional strategy and then check the selected partition. A valid
alternative can be hidden behind a locally cheaper incompatible strategy.
Joint synthesis searches the partition and strategy choices together,
requiring adjacent-face compatibility as part of admission.

## Compile

```rust
use nitride::semantic_pipeline::{
    compile_joint_transitions, JointTransitionOptions, PartitionOptions,
    TransitionOptions,
};
use nitride::synthesis::{Request, constrained::Policy};

fn example(policy: &Policy<'_, '_>, request: Request<'_>,
           partition: PartitionOptions<'_>, transitions: TransitionOptions<'_>) {
    let report = compile_joint_transitions(policy, request, JointTransitionOptions {
        partition,
        transitions,
        max_cells: 32,
        max_candidates: 512,
        combination_work_budget: 200_000,
        split_penalty: 5,
    }).unwrap();
    println!("{:?} {:?}", report.status, report.objective);
    if let Some(compiled) = report.compiled {
        println!("{}", compiled.emit_csharp());
    }
}
```

All regional requests are proof-only. The ordinary typed rule library,
static capabilities, resource estimates, numeric policy predicates and
preferred direct-core limits remain mandatory. No invented algorithms
or unadmitted approximation is introduced.

## Finite search space and objective

For each visited cell, collect every eligible certified **ordered
goal-prefix DAG** using the same joint proof/core calculus. For each
strategy retain its least weighted eligible derived equivalent core.
Different rule orders are retained because their register metrics can
differ. The region cache uses exact interval endpoint bits; cached
candidate sets are exhaustive, not top-K heuristics.

Explore a terminal choice for every eligible strategy. Also explore an
overflow-safe, representable midpoint split on **every** caller-specified
non-singleton axis, in caller order, even when the cell itself has a
certified strategy. Each split creates two disjoint binary64 child boxes,
following the same exact partition rule as the ordinary partitioner.
Depth and leaf bounds define the finite geometry space. This does not
enumerate arbitrary cut positions or different continuous geometries.

Traverse each possible tree in left-first preorder. As soon as a leaf
strategy is chosen, discover adjacent faces against already selected
leaves and use the shared paired-face calculus to check requested output
differences. An incompatible pair prunes that assignment, not all
strategies in the region. All surviving full assignments cover the root
and satisfy the requested adjacent-face obligations. The final chosen
partition is independently re-certified using the existing transition
compiler, before the stateful executable is published.

The objective is lexicographic:

1. Minimize the sum of preferred direct-core weighted scores over all
   leaves plus the caller's split_penalty for each internal split.
2. Minimize the sum of declared strategy costs over all leaves.
3. Minimize leaf count.
4. Keep first deterministic discovery on exact ties.

Only strictly worse partial scores are pruned: the remaining leaf scores
and split penalties are nonnegative. Leaf scores are structural counts
(weighted operations, checks and scratch slots), not expected execution
latency under a workload. The split penalty is abstract, not a measured
dispatch cost. There is no global optimality over arbitrary programs,
other partition geometries or real-world controller behavior.

Regression fixtures verify that an alternate axis rescues a failed greedy
split, that a higher-declared-cost compatible strategy replaces an
incompatible local winner, and that a successful three-operation root
can be refined into two one-operation cores with a lower summed score.
Raising the split penalty then favors the unsplit root. This is a joint
tree objective rather than only strategy backtracking on a fixed partition.

## Budgets and evidence

The original partition options constrain root, axes, depth (0–32),
leaves (1–64), and aggregate regional search work (1–10,000,000).
Each regional compiler still has the request's per-cell work (at most
1,000,000) and candidate state (at most 4,096) limit. Regional work is
charged one unit per newly entered cached cell plus its ranked search
units, capped by remaining aggregate regional work.

Additional limits:

| Limit | Range | Meaning |
|---|---:|---|
| max_cells | 1–128 | Distinct cached rectangular domains |
| max_candidates | 1–2,048 | Total stored eligible ordered strategies across cells |
| combination_work_budget | 1–10,000,000 | Tree/assignment search work |
| boundary_work_budget | 1–1,000,000 | Independent final certification work |

Combination work charges a unit per entered search node, candidate option
and explored split axis. Each previous/new leaf comparison costs one plus
input count, and a face proof has the same node/output work charge as the
ordinary boundary analyzer. If boundary limits are empty, incremental
pair proof is vacuous and skipped; final analysis still enumerates
adjacency. Fixed-size bookkeeping, allocation, lowering and actual
execution effort are not measured by these abstract work charges.
The caps limit retained cells/plans, but are not memory-byte bounds.

If any necessary exploration hits a work/state/storage cap, the entire
search is interrupted. Candidate capacity is **not** truncation that
silently removes a possibly optimal alternative. A branch discarded by
a sound score lower bound needs no further compilation. An independent
final boundary budget failure also withholds the executable.

| Status | Meaning |
|---|---|
| Compiled | Exhaustive/soundly pruned search and independently certified optimum |
| NoCompatiblePlan | No conservatively certified compatible full assignment within the declared finite space |
| BudgetExceeded | Regional work, cell work/states, cache cells/candidates, combination work or final boundary work interrupted |
| Unconfirmed | Final independent certification did not confirm the search winner |

Input/configuration errors produce JointTransitionError rather than a
search outcome. Cell evidence retains domain, search status, work/states,
proof-rejection and local ranking statistics, and candidate count
encountered. Reports retain first incompatible pair proof evidence
(search cell/candidate IDs, not final region IDs) and aggregate counters.
They never publish a global objective or executable after interruption,
even when some complete compatible assignments have already been found.
NoCompatiblePlan is not a physical infeasibility proof or a counterexample.

## Runtime semantics

The result is the existing CompiledTransitions executable. Leaf IDs
are left-first preorder, with exact finite root/leaf guards and original
policy checks. Optional adjacency-only transitions, accepted-call dwell
and per-output step limits retain their original semantics. These runtime
guards are not optimized away and are not static guarantees that any
trajectory will always succeed. Adjacent-face proofs assume identical
tangential inputs and adjacent representable split coordinates. Actual
arbitrary input jumps are checked by step guards when enabled. No
overlapping-domain hysteresis, stateful strategy migration or physical
stability proof is implied.

## Gravity acceptance

The previous standalone example's locally optimal strategy combination
is spring-only on target [0, 0.5], full PD on
[next_up(0.5), 1]. Its adjacent transition jumps by
-1.9999999999999996 and violates a 1e-12 tolerance.

For this fixture, supplement the original library with an explicitly
admitted reflected-spring alternative using
negativeSpring - negativeLimit (numerically limit - spring).
Domain: target [0, 1], position 0, velocity 1, stiffness 4, damping 2,
limit 4. Policy requires desired torque [0, 2] and zero clamp deviation.
Independently optimized right region still prefers full PD (declared cost
9, four-operation core); the reflected strategy costs 10 with five core
operations, so the local combination remains incompatible.

| Target region | Joint-selected strategy | Declared cost | Specialized operations |
|---|---|---:|---:|
| [0, 0.5] | Spring only | 6 | 2 |
| [next_up(0.5), 1] | Reflected spring | 10 | 5 |

Joint search chooses the more expensive right strategy without being told
which strategy to use. It proves an exact rounded adjacent output
difference of -4.440892098500626e-16, within 1e-12.
The joint objective is 121 (including split penalty 5), declared cost sum
16, two leaves; 3 cached cells, 97 eligible ordered candidates, 36,789
regional work units, 58,907 combination units, 1,650 face checks,
1,350 rejected incompatible pairs and 300 complete compatible
assignments. These are ordered candidate combinations, not 300 distinct
physical controller algorithms.

The reflected strategy is deliberately constructed for illustration. It
is not equivalent to PD and not validated as a real robot torque strategy.
The boundary tolerance and runtime guards implement the stated contract,
not safety or stability certification.

8,192 bitwise Rust rows (128 switches) matched original regional guarded
execution, independently checked DSL and handwritten formulas.
Emitted .NET 8.0.410 C# independently passed the same 8,192 rows, overlap
on a separate sequence, split endpoint/adjacent value, dwell and step
rejection, state rollback and reset. The build had zero warnings/errors.
There is no actual Gravity integration or measured simulator speedup.

```sh
cargo test --locked -p nitride-gravity-controller joint_transitions_demo
cargo run --locked --release -p nitride-gravity-controller -- target/joint-transitions-verification
cp examples/gravity-controller/joint-transitions/{Program.cs,JointTransitionParity.csproj} \
  target/joint-transitions-verification/joint-transitions/
(cd target/joint-transitions-verification/joint-transitions &&
  dotnet run -c Release --project JointTransitionParity.csproj)
```

Use a locally installed net8.0 reference pack (verified on SDK 8.0.410).
Exports include generated guarded C#, per-region checked DSL and rule
maps, rejected local and accepted joint face evidence, objective,
search counters and first pair rejection.

## Workload-aware objective

Use `compile_workload_transitions(policy, request, options, workload)`
instead of `compile_joint_transitions` to rank the same certified search
space by a finite observation profile. The original structural API and
objective are unchanged.

```rust
use nitride::semantic_pipeline::{JointWorkload, WorkloadPoint, WorkloadEdge};

let points = [
    WorkloadPoint { inputs: &[0.25, 0.0, 1.0, 4.0, 2.0, 4.0], visits: 100 },
    WorkloadPoint { inputs: &[0.75, 0.0, 1.0, 4.0, 2.0, 4.0], visits: 20 },
];
let edges = [
    WorkloadEdge { from: 0, to: 1, count: 10 },
    WorkloadEdge { from: 1, to: 0, count: 10 },
];
let workload = JointWorkload {
    points: &points,
    edges: &edges,
    dispatch_cost: 2,
    switch_cost: 5,
    worst_case_weight: 3,
};
```

Rows use the request input ABI, must be finite and inside the root domain.
At most 4,096 rows and 4,096 directed edges are admitted. At least one row
must have nonzero visits. Edges refer to valid row indices. Zero counts,
duplicate rows and duplicate edges are allowed and additive. Counts are
independently supplied observations; the API does not require that they
form a realizable sequence or validate guard acceptance of each edge.
Malformed observations return InvalidWorkload.

For each leaf let C be its preferred weighted direct-core score, D its
depth, and V the sum of visits in its box. The first objective component is:

- sum of V times C (weighted core execution);
- sum of V times D times dispatch_cost (tree comparisons);
- sum of counts of edges whose endpoints land in different leaves times
  switch_cost (region switches, not distinct rule identities);
- split_penalty times internal node count;
- worst_case_weight times max over **every** leaf of C + D times dispatch_cost.

Declared cost and leaf count still break ties. All objective arithmetic
uses integer units and u128 accumulation; no floating-point probability
roundoff enters ranking. The points' visits and transitions' counts should
use consistent observation windows for meaningful comparisons. Scaling
counts relative to split and worst-case weights changes the objective.

Each observed edge is charged once at the lowest common ancestor of its
endpoint leaves; within-leaf edges cost zero. Cell visit counts are cached.
Profile scans charge combination work proportional to row/edge count and
input dimension. Every partial score term is nonnegative and the partial
maximum cannot decrease, so strictly-worse score pruning remains sound.
An exhausted search still withholds the executable, objective and
WorkloadCost decomposition.

The preferred core variant remains the lowest eligible weighted structural
score for its strategy: changing it to a more expensive equivalent core
cannot improve this nonnegative objective. Unvisited boxes still need
full certificates and participate in worst-case accounting. Proofs,
boundary rules, runtime guards and final independent certification are
unchanged. This is profile-guided **structural** optimization, not measured
latency or WCET, and does not model guard/fallback overhead, cache behavior,
instruction-specific timings or transition-state migration. The model
predicts costs of the supplied visits and region switches, not arbitrary
future accepted trajectories.

A regression fixture demonstrates that a split with two one-operation
strategies costs 31 versus 39 for the certified three-operation root
under a low switch cost. Increasing the switch cost to 4 makes the root
optimal (split score 46). Higher dispatch cost also selects the root.

The Gravity fixture aggregates its 8,192-call sequence into 128 points
and 128 directed edges, accounting for the missing final wraparound.
It independently executes the workload-selected plan and checks costs
against observed region IDs and switches:

| Component | Score |
|---|---:|
| Weighted core | 472,960 |
| Dispatch | 16,384 |
| Switches (128 × 5) | 640 |
| Split | 5 |
| Worst-case core + dispatch (unweighted) | 77 |
| Total (worst-case weight 3) | 490,220 |

Both compatible leaves remain necessary, and the selected workload plan
matches the structural plan bitwise across the same sequence. The example
exports workload.txt with the model's objective, decomposition and stats.
These values are model units, not timing measurements.

For per-intrinsic and logical traffic costs rather than generic structural
weights, see [target-aware certified synthesis](target-aware-synthesis.md).
