# Gravity-style runtime controller

This standalone experiment consumes checked Nitride HIR across two ordered
source files. It implements a proportional-derivative joint controller with
six explicitly supplied runtime slots in order: target angle, position angle,
angular velocity, stiffness, damping and torque limit. The host chooses a
consistent unit system (for example radians, radians/s, N·m/rad and N·m·s/rad).
The nominal types prevent mixing angle, duration, torque and gains. They do
not perform general dimensional algebra or unit conversions. The embedding
must validate physical ranges such as nonnegative gains and limit.

The catalog declares each runtime value using `= host input;` and the
embedding supplies its value. Default fixture execution cannot invent inputs.
The example declares supported operations by exact catalog signature and
handler in [Gravity.nsem](language/Gravity.nsem), explicitly certifying the
corresponding pure arithmetic intrinsic. The profile also supports author
capability tags, derivative eligibility and named guarded transformations.
See [declarative semantics](../../docs/guides/declarative-semantics.md) for
the separate rewrite parity fixture and its emitted C# verification.

## Run and verify

```sh
cargo test --locked -p nitride-gravity-controller
cargo run --locked -p nitride-cli --no-default-features --bin nitride -- test examples/gravity-controller/language/tests.ntest
python3 scripts/benchmark_gravity_controller.py --sdk-version 8.0.410
```

Choose an installed .NET SDK that supports net8.0. The Python driver builds
offline against local SDK references with no package sources. It generates
`target/gravity-controller-benchmark/NitrideNumericPlan.cs`, `provenance.tsv`,
benchmark logs and a JSON report. C# has a cached/traceable instance method
and a stateless checked `EvaluateDirect` method. Both use caller-owned input
spans; the latter also takes a caller-owned output span. Do not retain borrowed
trace or output spans across mutation. The cached Rust and C# runners are
single-owner scratch objects; make one per concurrent execution.

Each backend rejects nonfinite inputs and arithmetic results. Errors name HIR
node indices; the provenance TSV maps each node to original file-local byte
spans (and rewrite-template spans if present). The direct backend publishes
outputs only after every operation succeeds. Cached failure invalidates the
entire cache; subsequent successful execution recomputes all slots.

The reusable numeric plan is experimental. It supports at most 64 numbered
finite f64 inputs, constant folding and common-subexpression reuse for a
closed set of pure arithmetic operations, and exact bitwise change detection.
The embedding decides when to supply configuration, frame and substep updates.
No host effects, contract dispatch, arbitrary records or lists, automatic
parallelization or scheduling of simulation steps are admitted.

## Evidence

[Benchmark report](../../docs/benchmarks/reports/benchmark-2026-12-31-gravity-controller.md)
records the local Rust and .NET observations and limitations. The experiment
is independent of the actual Gravity checkout and has not been integrated into
its simulation loop.

The [typed relation algebra guide](../../docs/guides/typed-relations.md) explains the
separate parametric CAD-to-Gravity angle composition fixture in `cad/`.
The same run prints its selected static-context paths and independently
checked controller torque; no actual CAD kernel or simulator modifications.

The [multi-input synthesis guide](../../docs/guides/multi-input-synthesis.md) explains the separate `synthesis/` fixture: six named inputs, two outputs, seven selected operations and bitwise Rust/checked DSL/emitted C# differential verification.

The [constraint-aware synthesis guide](../../docs/guides/constraint-aware-synthesis.md) describes the separate `constraints/` fixture, which selects full PD or an explicitly approximate spring-only strategy under illustrative resource and numeric constraints. These are not measured runtime budgets or real robot controller validation.

The [semantic optimizer guide](../../docs/guides/semantic-optimizer.md) describes the separate `optimizer/` fixture: interval-certified pruning and clamp elimination derive a four-operation variant, while guarded fallback preserves the original checked program outside the domain.

The [unified semantic pipeline guide](../../docs/guides/unified-semantic-pipeline.md) explains the separate `pipeline/` fixture: select a policy strategy, derive optimized variants directly from the typed DAG, certify domain constraints, and emit guarded code that keeps constraint-only roles private.

The [proof-driven strategy search guide](../../docs/guides/proof-driven-search.md) describes the separate proof-search fixture: reject a sample-feasible but unproven strategy, search for a certified alternative, and jointly rank certified strategies by optimized core metrics. Both guarded Rust and emitted C# are checked against independent formulas; the approximate rule and its repricing are illustrative, not live controller validation.

The [correlation-aware proof guide](../../docs/guides/correlation-aware-proofs.md) describes the separate correlation fixture: preserve a shared spring-torque dependency, certify a narrow desired-torque difference and eliminate a redundant relative upper bound only inside the proof domain. Rust/DSL/C# parity includes negative-velocity fallback where the relative clamp changes the result. This is standalone and not a change to the live simulator.

The [adaptive certified domains guide](../../docs/guides/adaptive-certified-domains.md) describes the separate partition fixture: a spring-only approximation and full PD each certify one representable target region, together covering a root where neither is globally certified. The intentionally discontinuous switch is a proof/dispatch fixture, not a validated controller for Gravity.

The [certified region transitions guide](../../docs/guides/certified-region-transitions.md) describes the separate transitions fixture: reject the earlier discontinuous strategy switch, certify an explicitly admitted torque-magnitude example, and enforce accepted-sequence bounds and dwell in Rust and C#. The magnitude strategy is not a real signed PD controller.

The [joint strategy/transition synthesis guide](../../docs/guides/joint-transition-synthesis.md) describes the joint-transitions fixture: local optimal strategies fail a boundary constraint despite an available reflected-spring alternative, and joint synthesis automatically chooses the compatible pair. The reflected approximation is illustrative, not a real signed PD controller. The workload-aware extension aggregates the same 8,192 calls and independently verifies its predicted visit, dispatch and switch costs, in model units rather than measured latency.

The [target-aware synthesis guide](../../docs/guides/target-aware-synthesis.md) describes the nonuniform core cost profile and the additional target-plan C# export in the joint transition example. The example uses illustrative model prices, not measured hardware timings.

The [semantic execution-plan guide](../../docs/guides/semantic-execution-plan.md) describes the incremental guarded Rust runner, its 8,192-call differential fixture, avoided arithmetic counts and transaction-safe cache behavior.

The [execution schedule synthesis guide](../../docs/guides/execution-schedule-synthesis.md) demonstrates selecting a mixed sequential/incremental schedule and changing the selection using memory-payload and scan prices. Comparisons are model units rather than measured latency.

The optional [native parallel mode](../../docs/guides/parallel-execution.md) profiles all three engines on a 128-row Gravity trace; the illustrative launch/barrier prices favor the prior sequential/incremental hybrid.

The [batch/SIMD guide](../../docs/guides/batched-execution.md) describes the independent-instance partition test over 8,192 rows; these are not batched stateful transitions. The [fusion guide](../../docs/guides/computational-fusion.md) demonstrates separate certified torque and telemetry policies on shared inputs: 8,192 bitwise-matched pairs with 32,768 separate intrinsic evaluations reduced to 16,384 fused evaluations. The [global execution planner](../../docs/guides/global-execution-planning.md) profiles these policies plus a second controller with a held target, then selects fused and incremental groups. It verifies 24,576 bitwise results over 8,192 rows; the modeled profile score falls from 76,800 to 27,592.
