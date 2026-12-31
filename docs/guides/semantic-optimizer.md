# Domain-certified semantic optimization

Experimental embedding API: `nitride::semantic_optimizer`. This is a new,
output-only lowering of the [checked semantic graph](semantic-graph.md) and
its already-certified [numeric rewrites](declarative-semantics.md). It derives
equivalent implementations rather than requiring authors to declare each
alternative in [synthesis](multi-input-synthesis.md). The existing HIR trace,
numeric cache, differentiation and constrained-policy APIs are unchanged.

## Finite proof

Construct an `Interval::new(min, max)` for each input in the graph ABI order.
Bounds are finite inclusive f64 endpoints; no automatic unit conversion is
performed. A zero-containing interval includes both signed zeros. Call
`prove_ranges(&graph, &domain)` to propagate bounds through the checked
numeric instructions. The same binary64 operations are applied at interval
corners. For division, a denominator interval containing zero is unknown.
The shared [correlation-aware proof](correlation-aware-proofs.md) augments
rectangular transfers with bounded sparse affine enclosures, including
roundoff; it can certify some spurious corner overflows as finite. Unproved
nonfinite operations or unknown operands yield explicit source-provenanced
unknown evidence. The proof does not assume reassociation, exact real
arithmetic in the runtime, or finite execution outside the domain. Unknown
is not unsafe execution or a counterexample.

`proof.proves_output(index, required_interval)` certifies **all** instructions
are finite and the selected output is contained for every representable input
row inside the domain, under the admitted IEEE binary64 semantics and catalog
contract. It is not a sample test. The separate `output_bound` accessor may
report an independent term's enclosure even if some other operation is unknown;
it does not assert successful execution on its own.

## Derive implementations

```rust
use nitride::semantic_optimizer::{Interval, Optimizer, Weights};

fn example(graph: &nitride::semantic_graph::Graph) {
    let domain = [Interval::new(-1.0, 1.0).unwrap()];
    let optimizer = Optimizer::derive(graph, &domain).unwrap();
    let preference = optimizer.choose(Weights {
        operations: 10, checks: 1, scratch_slots: 1,
    });
    let mut dispatcher = optimizer.dispatcher(preference).unwrap();
    let (variant, result) = dispatcher.evaluate(&[0.5]).unwrap();
    println!("{variant:?}: {result:?}");
}
```

The example assumes a one-input checked graph. A general variant is always
available for a valid graph and matching domain; domain variants are generated
only when the entire checked plan is certified finite. The graph and output
limits are 4,096 terms/outputs, with the original 64-input limit.

| Variant | Semantics |
|---|---|
| General | Execute every checked arithmetic instruction in original order; no domain restriction. |
| DomainPruned | Remove computations with no output dependency, only under the whole-plan finite proof. |
| DomainSpecialized | Additionally eliminate a min/max when its choice is fixed by independent or correlated bounds and replacement has identical nominal type. |

All variants share bit-preserving existing folds/aliases, and allocate only
live scratch registers. Finite constants and input/reference aliases need no
registers. Recycle a register only after its final operand read; output
registers survive to publication. The original source identities are visible
in operations and elimination evidence. The optimizer skips an unused
operation only when the domain proves it cannot fail. For min/max the first
operand must be strictly selected; equality chooses the second, preserving
signed-zero ties. There is no reassociation, approximate algorithm substitution
or arbitrary equation invention.

`optimizer.pareto()` lists non-dominated variants by direct intrinsic count,
finite-check plus range-comparison count, and scratch register count. Equal
metrics retain the earlier variant. `choose(weights)` minimizes an integer
weighted sum on that frontier. Counts are structural estimates, not actual
runtime cycles or total memory: scratch excludes input and output buffers,
and dispatcher domain-membership checks are additional to direct-candidate
metrics.

## Execute, dispatch and measure

Each candidate has a reusable runner and checked C# emitter. A direct domain
candidate rejects out-of-domain values. `optimizer.dispatcher(preference)`
checks membership, invokes the preferred domain implementation only for
certified values and otherwise calls the General variant. The general
operation order and original nonfinite node identity are retained, including
an overflow in an unused declaration; invalid input is rejected before
execution. All candidates check finite results and publish outputs after
success. No HIR trace identity or sparse-cache behavior is claimed for this
output-only ABI.

`optimizer.emit_csharp(preference)` emits the same guarded dispatch as
`NitrideOptimizedPlan.Evaluate(ReadOnlySpan<double>, Span<double>)` returning
0 (General), 1 (DomainPruned), or 2 (DomainSpecialized). It snapshots inputs
before output writes, so overlap is supported and errors leave outputs
unchanged. Bounds and constants use exact binary64 bit literals. The original
full graph and trace remain available independently.

Optional `calibrate(samples, rounds)` accepts 1–256 in-domain rows and odd
3–9 rounds. It warms all variants, bit-compares results against General,
rotates timing order, and reports median whole-batch elapsed nanoseconds.
`fastest()` is a workload-local empirical preference the caller can pass to
dispatch. Calibration measures direct candidates, not C# or dispatch.
There is no timing threshold in correctness tests. Measurements depend on
hardware, workload, compiler and run noise; they do not prove actual resource
constraints or future speedups.

## Gravity demonstration and local evidence

The fixture derives variants from a single PD source. For target/position
in ±0.25, velocity ±0.125, stiffness [1,4], damping [0,2] and limit [3,8],
both outputs are statically enclosed in ±2.25. Therefore clamp branches
cannot alter the result in that domain. An unused scale calculation is
also proven finite there. Outside the certificate, general fallback
retains these calculations and checks.

| Variant | Intrinsics | Checks | Scratch slots | Local median/256 rows |
|---|---:|---:|---:|---:|
| General | 8 | 14 | 3 | 5,708 ns |
| DomainPruned | 7 | 25 | 3 | 5,625 ns |
| DomainSpecialized | 4 | 22 | 2 | 3,792 ns |

One local release run (arm64, Rust 1.99.1, five rotated batches per variant).
These short direct-candidate timings are illustrative, not a simulator
benchmark, a CI performance gate or a claim about dispatch latency.
The static Pareto frontier contains General (fewer checks) and
DomainSpecialized (fewer operations/registers).

Rust matched the original checked graph over 4,096 in-domain rows
(all three variants) and 4,096 out-of-domain fallback rows, including signed
zeros and error identity. Emitted .NET 8 dispatch matched 8,192 corresponding
rows with overlapping spans and unchanged outputs on errors. A very wide
domain and a zero divisor both withhold specialized candidates; a deliberately
overflowing unused operation falls back to the original failure. A synthetic
test also compares register reuse over 64 DAGs × 32 rows × three variants.

```sh
cargo test --locked -p nitride-gravity-controller optimizer_demo
cargo run --locked --release -p nitride-gravity-controller -- target/optimizer-verification
cp examples/gravity-controller/optimizer/{Program.cs,OptimizerParity.csproj} target/optimizer-verification/optimizer/
cd target/optimizer-verification/optimizer
dotnet run -c Release --project OptimizerParity.csproj
```

The export includes code, bounds, metrics, and transformation provenance TSVs
plus the expected original failure node ID. Actual Gravity simulator
integration, continuous dynamic constraint solving beyond the bounded proof calculus, and
portable performance prediction remain future work. The variants are now
integrated into [policy compilation](unified-semantic-pipeline.md).
