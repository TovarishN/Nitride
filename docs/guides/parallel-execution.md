# Bounded native parallel execution

Nitride's versioned scalar execution IR now has a third executable
architecture: native parallel evaluation of true dependency layers.
This is opt-in. The original sequential and incremental paths are
unchanged.

## API

```rust
use nitride::semantic_pipeline::ParallelScheduleOptions;

let parallel = ParallelScheduleOptions {
    workers: 2,
    worker_launch: 100,
    barrier: 100,
};
// compiled: CompiledTransitions, trace: &[&[f64]], options: ScheduleOptions
let report = compiled.synthesize_parallel_schedule(trace, options, parallel)?;
if let Some(schedule) = report.selected {
    println!("{:?}", schedule.modes());
    let mut runner = schedule.runner();
    let (selection, step, output) = runner.evaluate(&input)?;
}
```

The example prices are illustrative model units, not timing measurements.
synthesize_schedule remains the previous two-mode API.
synthesize_parallel_schedule admits a third mode per region, with the
same deterministic bounded search and payload limit. An existing
CompiledPolicy also exposes parallel_runner(workers), with the ordinary
policy guards. A direct trusted Candidate can derive an ExecutionPlan
and call parallel_runner(workers). Worker counts 2–8 include the caller;
unsupported counts or wasm targets reject parallel construction. The
runtime does not attempt to automatically detect the available CPU
quota or select the number of workers.

## Native execution

The lowered scalar candidate already has immutable result IDs and
dependency layers. For each nonempty layer:

1. Split operation IDs into contiguous chunks of size ceil(width/workers).
2. Let the caller compute one chunk; launch at most workers - 1 scoped
   native threads for the other chunks. Each reads only earlier result
   values and writes a disjoint slice of a temporary wave buffer.
3. Join the layer and copy results into the versioned value array.
   Singleton layers need no worker launch.
4. Proceed to the next layer. Outputs are assembled only after all layers
   finish without numeric errors.

No worker writes the original reused scratch registers. No reordering
of operands, reassociation, FMA, precision change or alternative
intrinsic is introduced. Data is immutable across worker reads. Rust's
safe slice splitting and scoped threads ensure disjoint writes and
lifetimes. Threads are created per parallel layer; there is no persistent
worker pool or work stealing. If a thread cannot be created, the scope
joins the already launched workers and recomputes that wave serially.
This can cost extra work, but does not change semantics. Direct
ParallelRunner::last_stats reports actual successful launches, parallel
layers and serial fallback layers for the last accepted evaluation.

### Deterministic errors

Input ABI, finite checks, and direct domain guards execute in ordinary
order before the layer schedule. Since a late original-order operation
can fail in an earlier dependency layer, fail-fast by layer would
change observable error identity. Instead, execute the pure admitted
numeric DAG and identify the nonfinite result with the smallest original
operation index. All predecessors of that index are finite and have
identical values to the original sequential runner. Consequently its
failure is exactly the first sequential nonfinite operation, even when
other later operations fail at an earlier level. A DAG with an error
does not publish output. This executes additional pure operations
when an earlier operation fails; it is not appropriate for arbitrary
effectful intrinsics or hardware floating-point traps.

The guarded policy wrapper checks all original private staged constraints
before returning public outputs. A parallel regional schedule uses the
same dispatch, adjacency, dwell and step guards; failure leaves the
previous accepted transition state and output unchanged. Parallel mode
does not retain an incremental arithmetic cache.

## Cost model and payload

For each candidate, compute the existing intrinsic-work count plus the
parallel span estimate: in each layer sum prices in each assigned chunk,
then take the maximum lane sum. Sum these maxima over layers. For
each multi-lane layer charge worker_launch × (lanes - 1) and one barrier
price. Unobserved regions still have a selected mode and resident buffers.

Parallel regional score = observed sum of modeled span costs +
scheduling prices + one-time payload price. The ordinary intrinsic-work
cost is retained in the report for comparison but not added twice.
Sequential and incremental scores retain their previous definitions.
Model pricing assumes the intended chunk launches; a serial fallback
or host scheduling can increase actual time. These are structural model
units and not measured latency or WCET.

For a candidate with N operations, maximum layer width W and O staged
outputs, the parallel numeric-buffer payload is 8 × (N + W + O) bytes.
Sum general and preferred candidate payloads for all regions, plus the
shared public output payload as before. This excludes thread stacks,
OS resources, scheduler and plan metadata, collection headers, and
allocator overhead; it is not a total memory constraint. Workers are
bounded per active layer, not across unrelated concurrent runners.

The optional parallel profile actually replays the all-parallel schedule
and compares outputs, selection and accepted transition state against
the ordinary and incremental paths. It charges doubled candidate setup
work for the extra layer model, and adds a third engine to the abstract
per-row replay work charge. The existing caps and no-partial-optimum
semantics remain. Global search enumerates sequential, incremental,
parallel in that order, using per-region minimum cost and payload
lower bounds for sound pruning.

## Acceptance

- A direct failure-order regression makes a shallow later division fail
  before a deeper earlier division; parallel and sequential report the
  same original earlier term. It compares 128 accepted rows and records
  actual worker launches and serial fallbacks.
- All three derived variants, worker counts 2/3/8 and 64 rows per
  combination (576 evaluations) match bitwise, including aliased outputs
  and signed zeros.
- A three-mode regression compares bounded search against exhaustive
  ternary assignments across 22 payload caps.
- A certified two-operation independent DAG, 64 rows, two workers,
  100 intrinsic units per operation and one unit per worker launch and
  barrier, chooses parallel: score 6,528 versus ordinary 12,800.
  Output bits, transition state and step rejection rollback match.
  A higher launch price or tight payload cap selects ordinary sequential
  execution; search exhaustion withholds a schedule.

Gravity's 128-row optional three-engine profile compares all engines.
For two workers and launch/barrier prices 100 each, it keeps the
sequential/incremental hybrid: the left chain has no parallel layers,
and the right region's extra launch/barrier price outweighs the
smaller span. The report exports parallel-schedule.txt. The existing
8,192-row two-mode sequence regression remains verified.
No physical controller validity or wall-clock speedup is implied.

```sh
cargo test --locked -p nitride --lib
cargo test --locked -p nitride-gravity-controller joint_synthesis_finds_compatible_reflected_alternative -- --nocapture
cargo run --locked --release -p nitride-gravity-controller -- target/parallel-execution-verification
```

Persistent worker pools, GPU execution, scheduling across
independent controller instances, more optimized storage allocation
and C# parallel/incremental emission remain future work.

Final workspace verification: 1,078 passed, zero failed, three ignored;
formatting and all-target/all-feature Clippy passed (with the existing
collapsible_if allowance). The direct native probe recorded 128
successful launches and zero serial fallback layers. The release-mode
Gravity run produced its parallel-schedule.txt export with selected
hybrid objective 4,145 model units on the 128-row trace.

The separate [independent-instance batch backend](batched-execution.md)
adds SoA and native two-lane SIMD without batching stateful transition
sequences.
