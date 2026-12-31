# Certified execution schedule synthesis

The execution-plan experiment now has a bounded architecture selector for
an existing CompiledTransitions executable. It chooses sequential or
incremental execution **per region** from a representative ordered workload,
under one shared mutable-buffer payload cap. It ranks real implemented
engines, not hypothetical parallel or batched modes.

## Compile and execute

```rust
use nitride::semantic_optimizer::IntrinsicCosts;
use nitride::semantic_pipeline::{ScheduleCosts, ScheduleOptions};

let options = ScheduleOptions {
    costs: ScheduleCosts {
        intrinsics: IntrinsicCosts::uniform(10),
        scan: 1,
        input_compare: 0,
        buffer_byte: 0,
    },
    max_value_buffer_bytes: 4096,
    profile_work_budget: 1_000_000,
    search_work_budget: 1000,
};
// compiled: CompiledTransitions; trace: &[&[f64]]
let report = compiled.synthesize_schedule(trace, options)?;
if let Some(schedule) = report.selected {
    println!("{:?} {:?}", schedule.modes(), schedule.objective());
    let mut runner = schedule.runner();
    let (selection, step, output) = runner.evaluate(&input)?;
}
```

The cost prices are illustrative model units, not machine latency.
The target can price each intrinsic separately. The selected schedule
borrows the original certified transition executable and cannot change its
partition, selected rule DAGs, preferred variants or guards. A runner
constructed from it preallocates each selected region's ordinary or
incremental machinery (including general fallback if relevant).

## Workload profiling and costs

The supplied trace is a nonempty ordered sequence of at most 16,384 rows
in the compiled ABI. Replay cold ordinary and incremental runners on the
same rows. Every row must be accepted by the ordinary guarded executable.
Check output bits, variant/region selection and transition state equality
against the incremental replay. Failure gives TraceRejected (original
guard error and row) or TraceMismatch (replay disagreement). Do not prune
infeasible rows or reset the state between them.

Incremental RecomputeStats now records the actual intrinsic kinds
evaluated; the sequential counts are cached per active candidate.
This allows operation-specific target prices instead of assuming every
reused operation has the same value.

Each region/mode estimate records visits, evaluated operations, reused
operations, intrinsic costs, incremental scan costs and retained payload:

- Intrinsic cost = sum of actual evaluations of each intrinsic multiplied
  by its supplied price.
- Incremental scan cost = price per visited operation multiplied by all
  operations of the selected variant, plus price per input multiplied by
  input count, on every accepted visit. Sequential scan charge is zero.
- Buffer cost = one-time price per modeled mutable-buffer payload byte.

The schedule score is the sum of those regional components plus the
shared transition output payload price. The model omits common dispatch,
policy and transition costs, other check costs, actual memory traffic,
timing/counter overhead, and graph-metadata allocations. A zero price means
that a component is unpriced. The objective uses nonnegative integers
and u128 scores; no floating-point estimate or timing noise affects
deterministic selection.

## Mutable buffer constraint

Let N be the candidate's operation count, I its input count, O its staged
output count, and S its ordinary scratch slots.

| Mode | Modeled mutable payload bytes per candidate |
|---|---:|
| Sequential | 8 × (S + O) |
| Incremental | 8 × (I + 2N + 2O) + I + N |

Incremental payload includes current/staged f64 values and outputs,
cached inputs and one-byte change flags. Sum the general and selected
preferred variant buffers (one candidate if General is the preference)
for every region, plus 8 bytes per public output for the shared accepted
transition result. This matches the explicitly allocated numeric/flag
buffer lengths, **not total process memory or allocator-reserved bytes**;
it excludes metadata, collection headers, stack, capacity slack and
control state. The buffer constraint applies to the selected runner, not
temporary profiling or search memory. It is separate from semantic
CoreLimits.

## Global search and budgets

After complete replay, the two regional estimates are additive because
the original transition contract and results agree and the incremental
caches are independent per region. Enumerate mode assignments in
left-first region order (sequential first). Minimize lexicographically
(total score, total modeled payload bytes); exact ties keep the first
deterministic assignment. Suffix sums of minimum per-region cost and
payload are valid independent lower bounds; branches that cannot fit
the cap or cannot improve the incumbent are pruned. These bounds do
not assume that local optimum choices jointly satisfy the cap.

Profile work is bounded by the caller's 1–10,000,000 abstract units:
one plus the admitted active candidate operation counts for each region
during count setup, then 1 + 2 × (maximum active candidate operations +
input count) per replayed row. Work units cover the modeled scans rather
than exact machine instructions, guard work, metadata or allocation.
Search work allows 1–1,000,000 entered branch nodes, including pruned
nodes. The finite trace and existing bounded semantic plan constrain
profile memory.

| Outcome | Meaning |
|---|---|
| Compiled | An exhaustive/soundly pruned optimum for the provided trace, model, and existing certified partition |
| NoFeasibleSchedule | No admitted assignment fits the payload cap |
| ProfileBudgetExceeded | Replay incomplete; neither selected schedule nor regional estimates are published |
| SearchBudgetExceeded | Complete regional estimates retained, but no selected schedule, even if an incumbent was found |

No cached optimum is fabricated when either phase is interrupted. Unvisited
regions still require a mode and consume its buffer payload, although
there is no observed execution cost for them. The resulting runner can
accept other valid traces, but the modeled optimality is limited to the
supplied cold-start observation trace.

## Runtime semantics

A mixed runner reuses the same partition routing, policy predicates,
general fallback and sequence guard checks as the existing ordinary and
incremental runners. Each incremental region owns its own accepted
cache. Commit staged cache changes only after adjacency, dwell and step
guards accept. A sequential region has no persistent arithmetic cache.
Rejected calls publish neither output nor state. Reset discards accepted
transition state and invalidates all incremental caches. The return
includes the selected region/variant and actual mode, evaluated and reused
counts. Existing runner APIs and emitted C# are unchanged.

## Acceptance

A search regression compares all assignments under 22 buffer caps to
exhaustive masks and demonstrates a non-greedy winner: two smaller
regional savings are better than the single largest saving under the cap.
A second regression verifies deterministic ties and the secondary memory
objective. An interrupted search with an incumbent withholds the winner.

In Gravity, the existing 8,192-row sequence (128 switches) is replayed
and then independently executed with the chosen mixed schedule. With
uniform intrinsic cost 10, scan cost 1, input compare and payload prices
zero:

| Architecture | Modeled score | Mutable payload bytes |
|---|---:|---:|
| Both sequential | 284,800 | 176 |
| Both incremental | 269,170 | 739 |
| Sequential left, incremental right (selected) | 262,130 | 496 |

The left region's 128 avoided evaluations do not offset its scan cost,
but the right region's 4,283 avoided evaluations do. The chosen execution
performs 24,197 intrinsic evaluations, reuses 4,283 and matches the
ordinary, checked DSL and handwritten outputs bitwise. Transition states
match across the full sequence. A tighter 176-byte payload cap forces
sequential-only; 175 bytes is infeasible. Increasing the scan price
selects sequential-only, while making scan free selects incremental-only.
The test exercises profile/search exhaustion, invalid trace, dwell
rejection (no warming of the right cache), step rejection (previous cache
preserved) and reset. The Gravity example exports execution-schedule.txt
with the selected modes, objective, regional evidence and work counters.

```sh
cargo test --locked -p nitride --lib
cargo test --locked -p nitride-gravity-controller joint_synthesis_finds_compatible_reflected_alternative -- --nocapture
cargo run --locked --release -p nitride-gravity-controller -- target/execution-schedule-verification
```

No actual speedup, WCET guarantee or total memory budget is claimed.
The two-mode API described here remains unchanged. The optional [native parallel execution](parallel-execution.md) API admits a third architecture with explicit worker and barrier prices. Re-allocated memory-constrained kernels are future candidate types. Independent-instance [batch and SIMD execution](batched-execution.md) has a distinct API, not a transition schedule mode. No mixed-mode C# emission is implemented.

Final workspace verification: 1,074 tests passed, zero failed, three
ignored; formatting and all-target/all-feature Clippy passed (with the
existing collapsible_if allowance). The release Gravity export recorded
221,205 profile work units and five search nodes for the mixed schedule.
