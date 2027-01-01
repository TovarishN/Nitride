# Global execution planning for independent policies

Experimental Rust API. A bounded planner selects a complete, disjoint
execution architecture for already-certified policies on a caller-defined
global input ABI. It changes how policies execute, not their strategies,
certificates, public ABIs or constraints.

## Usage

```rust,ignore
use nitride::semantic_pipeline::{
    GlobalCosts, GlobalOptions, PolicyFusionMember, synthesize_global_execution,
};

let descriptors = [
    PolicyFusionMember { policy: &torque, inputs: &[0, 1, 2, 3, 4, 5] },
    PolicyFusionMember { policy: &telemetry, inputs: &[0, 1, 2, 3, 4, 5] },
    PolicyFusionMember { policy: &other_torque, inputs: &[6, 1, 2, 3, 4, 5] },
];
let report = synthesize_global_execution(7, &descriptors, &profile_rows,
    GlobalOptions {
        capacity: 16,
        costs: GlobalCosts {
            scalar_operation: 100, batch_scalar_operation: 100, simd_pair: 200,
            dependency_scan: 1, input_compare: 1, fusion_scan: 1,
            batch_setup: 10, worker_launch: 100, barrier: 100, buffer_byte: 0,
        },
        max_value_buffer_bytes: 4096,
        parallel_workers: None, allow_simd: true,
        profile_work_budget: 1_000_000, search_work_budget: 10_000,
    })?;
let plan = report.selected.expect("complete feasible search");
let mut runner = plan.runner();
let output = runner.evaluate(&runtime_rows[..16])?;
let (variant, torque) = output.cell(0, 0).expect("row and member")?;
```

Rows are independent policy instances, not successive stateful transition
commands. The incremental backend may retain pure value caches across chunks,
including rejection rollback, without introducing cross-row policy semantics.
The capacity controls both profile chunks and maximum runtime chunk size.
Use a fresh runner to reset the caches. Members retain their own input
order, variants, failure identity and output width. Invalid global row
length rejects the entire chunk before evaluation; a numeric or policy error
rejects only that cell. Unused output cells are not published.

## Candidate generation and search

1. Replay the accepted profile with existing guarded scalar policy runners.
2. Enumerate each singleton with sequential, incremental, portable
   scalar-batch, optionally native SIMD-batch, and optionally native
   dependency-layer parallel execution. Each subset of two or more members
   is a candidate for exact computational fusion using explicit input maps.
3. Replay each eligible candidate against the reference, checking every
   output bit and selected variant. A rejected reference or mismatch is an
   error, not permission to change semantics or ignore an observation.
4. Solve the exact cover of members by candidates, minimizing total
   modeled cost under the shared mutable numeric/flag buffer cap. Search
   considers alternatives to greedy grouping and breaks ties by lower
   buffer payload, then deterministic candidate order. A budget-exhausted
   search never returns an unproven optimal plan.

The planner mixes engines **across groups**, not within a fused group:
a fused group uses the checked scalar union DAG, while the other groups
retain their original engine contracts. Groups execute serially; no
cross-group concurrency is implied. Explicit unsupported parallel worker
counts fail validation; SIMD is considered only when requested and detected.

## Model

All prices are caller-provided abstract units, not timing measurements.
Scalar work counts evaluated intrinsics; incremental work includes dependency
scans and input comparisons; parallel work is priced by modeled weighted
dependency span, worker launches and barriers. Batch work counts actual
scalar and two-lane SIMD evaluations (with separate scalar-lane and pair prices) and a setup charge per chunk. Fused work
counts actual union evaluations, scans of original and unique graph sizes,
and general-core operation work for accepted out-of-domain fallback members.
Costs do not model hardware contention, guard checks, data movement, or
thread-launch failures. The model uses a uniform scalar intrinsic price
and an optional one-time price per retained buffer byte.

The buffer cap covers mutable numeric/flag value payload: retained native
engine buffers, local input gathers, fused staged/output values and fallback
buffers, and the common chunk output buffer. It excludes allocator and graph
metadata, status/index buffers, thread stacks, temporary reference views
and profile memory. It is not a process RSS limit.

Bounds: 1–6 members, 1–4,096 profile rows, 1–64 rows per runtime
chunk, at most 4,096 global inputs and 4,194,304 profiled public output
values. Profile work reserves deterministic row-weighted units based on
input/output widths, constraints and both admitted core graph sizes; it is
not an exact CPU-instruction or wall-clock budget. Search counts recursive
states. Limits are 10,000,000 profile units and 1,000,000 search states.
Construction may additionally reject candidates under the existing backend
limits. The optimality claim is only over the eligible, profiled candidates
and this additive model, not all possible machine schedules.

## Gravity demonstration

`cargo run --release --locked -p nitride-gravity-controller -- <export-dir>`
writes `joint-transitions/global-execution.txt`. A torque-command and
telemetry policy share the same target; a second controller has an explicitly
distinct, held target. The planner profiles 128 rows and selects fused
members 0 and 1 plus incremental member 2, with 1,813 modeled value-buffer
bytes against a 4,096-byte cap.

The all-sequential score is 76,800; the chosen score is 27,592 (64.1% lower).
On 8,192 subsequent rows, all 24,576 results and their variants match the
independent policy runners bit-for-bit. These are modeled work costs, not
latency or physical-controller validation.

Next extensions include composing incremental/parallel/SIMD kernels inside
a fused DAG, intrinsic-specific and transfer-aware pricing, observed profiling
and optional target selection. Stateful transition constraints remain with
the separate certified transition schedule (not batched here).
