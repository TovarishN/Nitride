# Guarded independent-instance batching and native SIMD

The scalar execution-plan IR now supports independent-row structure-of-arrays
batches. A guarded policy groups rows by the admitted General or preferred
candidate. A guarded partition first routes each row to its certified
region, then groups by candidate. Every group therefore shares the same
verified ordered computation, without conflating different proofs.
Original row order is restored in the returned result.

## API

```rust
use nitride::semantic_optimizer::{BatchCosts, BatchMode, IntrinsicCosts};

let mode = BatchMode::Auto(BatchCosts {
    scalar: IntrinsicCosts::uniform(10),
    simd_pair: IntrinsicCosts::uniform(10),
    simd_setup: 1,
});
// compiled_partition: CompiledPartition; rows: &[&[f64]]
let mut runner = compiled_partition.batch_runner(127, mode)?;
let batch = runner.evaluate(rows)?;
for i in 0..batch.len() {
    match batch.row(i).expect("row index") {
        Ok((selection, values)) => println!("{selection:?}: {values:?}"),
        Err(error) => println!("row {i}: {error:?}"),
    }
}
```

The example prices are illustrative model units, not timing measurements.
CompiledPolicy has the same batch_runner method and returns a Variant
per accepted row rather than RegionSelection. An owned ExecutionPlan
derived from a trusted Candidate also has batch_runner and direct
numeric/domain error results. A CompiledPolicy's execution_plan method
still returns only a non-executable graph description; it cannot
publish private staged policy root values without checking predicates.

The API requires nonempty batches of at most the configured capacity
(1–1,024). Invalid batch size is an outer BatchError; malformed or
rejected rows have independent errors. BatchOutput::row returns None for
an out-of-bounds index. Failed lanes never expose their internal output
storage. Each call processes independent instances, **not successive
steps of one stateful controller**. CompiledTransitions deliberately
does not expose this batch API; use its guarded sequence runners to
enforce dwell, adjacency and step limits.

## Structure and storage

ExecutionPlanInfo::same_structure compares input ABI arity, ordered
intrinsics, actual logical operands and output value references. Constant
values compare by f64 bits, distinguishing +0 and -0. Source spans,
term provenance and domain are not part of this structural equality;
it is an inspection aid, not a basis for reusing a proof or fusing
unrelated separately compiled programs automatically.

The batch kernel packs input rows into column-major arrays. It allocates
one result column per immutable operation version, then evaluates each
operation over all rows. Output rows are reassembled in their original
order. It does not reuse physical scratch registers (unlike the
ordinary scalar runner), and it never shares mutable value columns
between distinct candidate groups.

For capacity B, input count I, operation count N and staged output
count O, the direct kernel allocates B × (I + N + O) f64 elements.
Policy runners also retain public output columns and both active variant
kernels, and partition runners retain all regional policy runners and
their own public output storage. An aggregate hard cap of 4,194,304 f64
elements (32 MiB logical numeric payload) is checked before allocation
at each level. Status arrays, metadata, Vec headers, temporary group
index/reference storage and allocator overhead are excluded from this
numeric cap; this is not a total-memory limit. Packing, grouping and
output scatter can dominate very small jobs. No claim of allocation-free
partition evaluation is made.

## Kernels and selection

- Scalar: portable operation-major iteration over each group's rows.
- Simd: native two-lane f64 intrinsics on aarch64 NEON or x86_64 SSE2,
  after runtime feature detection. Unsupported targets reject explicit
  SIMD; a single odd tail is computed with the scalar intrinsic.
- Auto: compare group n × sum of scalar intrinsic prices against
  floor(n/2) × sum of SIMD pair intrinsic prices + odd-tail scalar
  prices + one setup price per group. On a strict modeled improvement,
  choose SIMD if available; ties and unsupported architectures use
  the scalar batch kernel. Packing and output scatter are common to
  the two alternatives and not included in this comparison.

No reassociation, FMA, changed precision, cross-row reduction or
alternative algebra is introduced. SIMD min and max use ordered
comparison and bit selection, not hardware min/max behavior; ties
select the second operand exactly, including its sign of zero.
Unary operations use their true arity. Direct native intrinsics are
confined to two checked architecture-specific routines.

The packed evaluator validates every lane before operation execution
and latches the first original-order nonfinite result per lane. Invalid
lanes are initialized to zeros rather than read from malformed rows;
later speculative pure operations may still run in invalid lanes, but
cannot overwrite the first error or publish output. All constraints are
rechecked using private staged roots before public outputs are copied.
Invalid or outside-preferred-domain policy rows go through the ordinary
general validation path, preserving error identity. Partition root
validation precedes grouping.

BatchStats counts rows, scalar intrinsic evaluations and issued two-lane
SIMD intrinsic pairs, including pure speculative evaluations within
an already invalid candidate lane. The relation
scalar_evaluations + 2 × simd_pairs equals logical lane evaluations.
Counts are not machine-code instruction counts or a measured speedup.

## Acceptance

- 512 pair tests cover all eight intrinsics and the Cartesian product of
  signed zeros, normals, subnormals and finite extremes. Nonfinite
  result identity is checked per row by the batch kernel.
- All available certified variants compare scalar, automatic inexpensive
  and expensive SIMD, and explicit SIMD kernels across odd/even batches,
  malformed inputs, finite/domain failures, aliases and batch reuse.
- Structural equivalence distinguishes signed-zero constants and does
  not depend on proof domains.
- The policy regression verifies hidden predicate rejection, malformed
  input and correct general fallback/variant selection in the batch.
- Gravity reuses its 8,192 input rows as **independent instances** of
  the certified partition. Batches of 127 are grouped by region and
  candidate, and compared bitwise with the ordinary partition runner.
  Mixed invalid and valid rows preserve original row error identity.

On the aarch64 macOS host, the example executes 14,128 NEON pairs
and 224 scalar tail evaluations, totaling 28,480 logical lane
evaluations. The ordinary scalar path uses 28,480 scalar intrinsic
evaluations. The example exports batch.txt. This measures actual
backend operation invocations, not wall-clock throughput. The
x86_64 SSE2 code is present but has not been exercised on an x86_64
host in this task.

```sh
cargo test --locked -p nitride --lib
cargo test --locked -p nitride-gravity-controller joint_synthesis_finds_compatible_reflected_alternative -- --nocapture
cargo run --locked --release -p nitride-gravity-controller -- target/batch-execution-verification
```

The independent-instance batch selector is separate from the
sequential/incremental/parallel transition schedule synthesizer; it
chooses scalar SoA or SIMD SoA per candidate group, not among every
execution architecture. Cross-plan fusion, simultaneous independent
stateful transition instances, wider SIMD or GPU kernels, mixed
task/data parallelism, calibrated batch throughput and batch C#
emission remain future work.

Final workspace verification: 1,081 passed, zero failed, three ignored;
formatting and all-target/all-feature Clippy passed (with the existing
collapsible_if allowance). The wasm32-unknown-unknown no-default-features
check passed for the portable path. The release Gravity export recorded
8,192 rows, 14,128 native SIMD pairs and 224 scalar evaluations.
