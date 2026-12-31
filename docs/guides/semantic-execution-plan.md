# Semantic execution plans and incremental evaluation

The certified scalar optimizer now exposes a versioned execution-plan IR
and an optional persistent Rust evaluator. It converts the existing
lowered candidate, including its proof-based eliminations, into immutable
computation results. No new semantic rules or arithmetic rewrites are
introduced.

## Dependency and lifetime information

Each PlannedOperation retains its original numeric term, source span,
intrinsic and logical operands. A PlanValue refers to an input, literal,
or a prior *operation result* instead of a reusable register. Operation IDs
are indices in original checked execution order. Register writes create
new value versions even when the allocator reuses a physical slot; operands
resolve against the previous register versions before the write.

For each operation the plan records:

- Zero-based dependency level, based on the longest chain of true operand
  dependencies. Equal-level operations have no result dependencies on
  each other.
- Last use in the original sequential order (operation count for an output,
  own index for an unused result).
- Original scratch slot and peak scratch slot count for comparison with
  the persistent cache.
- Results used by outputs, including aliases to inputs/constants and
  private staged predicate roots.

The unary intrinsic uses only its first operand for dependency tracking.
Levels describe possible independent work, **not an executed parallel
schedule**. Parallel evaluation would require a distinct storage
allocation or independent result slots and deterministic failure handling;
running equal-level operations concurrently with the original scratch
allocation is not promised safe. Lifetimes are for original order, not
arbitrary reordered schedules.

Construct a direct executable plan from a trusted optimizer Candidate
with candidate.execution_plan(). For a CompiledPolicy,
execution_plan(variant) returns a non-executable ExecutionPlanInfo
description; it cannot bypass policy predicates and expose staged root
values. Use the guarded incremental runner for runtime execution.

## Rust runtime

Instead of the existing runner(), construct an incremental_runner() on
a CompiledPolicy, CompiledPartition or CompiledTransitions. The evaluate
method also returns RecomputeStats:

```rust
let mut runner = compiled.incremental_runner();
let (selection, stats, output) = runner.evaluate(&input)?;
println!("evaluated={} reused={}", stats.evaluated, stats.reused);
```

Here compiled is a certified policy, partition or transition executable.
The selection is the usual variant or region selection. The last accepted
output of a transition runner is inspectable with last_output(); reset()
clears accepted transition state and invalidates every cache. A direct
ExecutionPlan also has runner(), returning an IncrementalRunner that
enforces the original candidate's numeric and domain checks.

The cold first accepted evaluation computes every admitted operation.
Subsequent rows compare input values **by their binary64 bit patterns**,
including signs of zero. In checked original order:

1. Reuse an operation's accepted result if none of its actual operands
   changed. Constants never change.
2. Otherwise compute the intrinsic and subject it to the same finite
   result check. If its result bits match its accepted value, downstream
   operations need not be recomputed.
3. Stage outputs using cached or freshly computed result versions.
4. Commit new input bits and changed values only after the numeric,
   policy, and (where applicable) transition guards all succeed.

Validation of input length, finiteness, domain membership and policy
predicates is performed on every call, even if the operation cache is
fully reusable. Separate preferred/general caches preserve fallback
semantics. Each selected partition leaf has its own caches; revisiting
a region compares against its own last accepted input rather than the
previous global input. Non-adjacency, dwell and step guards use the same
shared checks as the ordinary transition runner. A rejected call leaves
the previously accepted output, region, dwell and cache intact.

RecomputeStats counts evaluated, reused and changed_results; the cold
first pass counts all computed results as changed. Stats are provided only
for accepted calls. A failed numeric scan may have written temporary
staging memory, but it does not publish those values. The next prepare
overwrites its change flags and reads only committed values or earlier
staged results. Unchanged results keep the previously accepted bit pattern.

## Complexity and limitations

The current runtime scans every operation in original order on every
call. It uses preallocated buffers for the previous input, committed
per-operation values, staged values, change flags and outputs. Its
persistent and staging memory is O(operations + inputs + outputs) per
retained candidate, rather than O(peak scratch slots). Cache memory is
not bounded by the existing structural scratch-slot criterion.
Partition runners instantiate all region caches, including a general
fallback when needed. The ordinary scratch-reusing execution remains
available when memory or scan overhead is more important than avoiding
arithmetic.

The incremental implementation does not execute threads, GPU kernels or SIMD, perform
global common-subexpression elimination, change scheduling, alter the
search objective, or emit incremental C#. The existing C# executable
still performs the certified ordinary computation. Avoided intrinsic
evaluations are deterministic workload counts, not a measured latency
or allocation improvement.

## Acceptance

- Dependency versions, levels, lifetime and register reuse regression.
- Unchanged downstream values stop recomputation even when an upstream
  input changes; repeated inputs reuse all operations.
- 3,072 differential rows across all three variants exercise aliases,
  min/max range specialization, bit patterns and signed zeros.
- Numeric failure, hidden-policy rejection, general fallback, invalid
  input, non-adjacent switch, dwell and step rejection, cache rollback
  and reset.
- The standalone Gravity joint-transition example compares all 8,192
  accepted calls against the existing guarded runner, checked DSL and
  handwritten formulas, with equal region/variant selection, output
  bits and accepted transition state.

| Gravity workload | Intrinsic evaluations |
|---|---:|
| Ordinary sequential | 28,480 |
| Incremental sequential | 24,069 |
| Avoided | 4,411 (15.49%) |

The 128 region switches retain their original semantics. Explicit tests
verify that a rejected first visit does not warm a region and a rejected
later visit cannot invalidate the previous accepted cache. The example
exports execution-plan.txt with graph descriptions and recomputation
counts. No physical controller validity or wall-clock speedup is implied.

```sh
cargo test --locked -p nitride --lib
cargo test --locked -p nitride-gravity-controller joint_synthesis_finds_compatible_reflected_alternative -- --nocapture
```

Final workspace verification: 1,072 tests passed, zero failed, three
ignored; formatting and all-target, all-feature Clippy passed (with the
existing collapsible_if allowance). The release-mode Gravity example
produced a nonempty execution-plan.txt export.

The [execution schedule synthesis guide](execution-schedule-synthesis.md)
describes choosing sequential or incremental execution per certified region
under a shared modeled mutable-buffer budget.

The separate [bounded native parallel backend](parallel-execution.md) uses disjoint versioned result storage to execute dependency layers, with deterministic original-order errors.
