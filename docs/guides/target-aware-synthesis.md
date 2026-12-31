# Target-aware certified synthesis

The scalar finite-f64 backend now accepts caller-supplied target cost
profiles. Instead of assuming that all intrinsic operations have the same
cost, rank the same admitted strategies and core variants using individual
operation costs, logical operand/output traffic, checks and peak scratch
slots. No new instructions, precision changes, transformations or machine
backends are introduced.

## APIs

```rust
use nitride::semantic_optimizer::{IntrinsicCosts, TargetCosts};
use nitride::semantic_pipeline::{compile_joint_for_target, compile_target_transitions};

let target = TargetCosts {
    intrinsics: IntrinsicCosts {
        div: 20,
        mul: 3,
        ..IntrinsicCosts::uniform(1)
    },
    input_read: 2,
    scratch_read: 1,
    scratch_write: 1,
    check: 1,
    scratch_slot: 4,
    ..TargetCosts::default()
};
```

The example values are illustrative model units, not a measured processor
profile.

- `compile_joint_for_target(policy, request, options, target)` exhaustively
  ranks certified ordered strategy DAGs and derived variants on one domain.
- `compile_target_transitions(policy, request, options, target, None)`
  jointly ranks midpoint trees and regional strategies by summed target
  scores plus split penalties.
- Pass `Some(workload)` for the
  [workload-aware objective](joint-transition-synthesis.md#workload-aware-objective)
  using target costs for each leaf. Dispatch and switch prices must use
  consistent model units.
- `CompiledPolicy::target_cost(variant, target)` inspects any admitted
  variant's cost decomposition. `choose_for_target(target)` selects the best
  eligible equivalent core of that one compiled strategy; it does not search
  different strategies. Use the compilation API to synthesize again.

The target APIs replace `options.weights` for ranking; existing APIs
and generic weights are unchanged. `CoreLimits`, authored resource estimates,
numeric policy predicates, domain proof and independently checked boundary
obligations still apply. The selected preferred variant is retained in
ordinary Rust and emitted C# execution. No structural Pareto filtering is
used for target selection: every eligible derived variant is scored because
generic metric dominance is not the target objective. Ties use variant
order, then for strategy/tree ranking the existing declared-cost and
deterministic discovery rules.

`TargetCosts::from_weights(weights)` exactly reproduces the generic
per-candidate score, with no logical traffic charges. It need not reproduce
the generic Pareto-filtered tie winner when some weights are zero.

## Score definition

All prices are nonnegative u32 values (zero means unpriced). Each direct
candidate is scored in u64, bounded by the finite numeric-plan size.

| Component | Charged units |
|---|---|
| Instructions | One price per lowered Identity, Neg, Add, Sub, Mul, Div, Min or Max |
| Reads | Each logical intrinsic operand (one for unary, two for binary), plus each output source; priced by input, constant or scratch register |
| Writes | Each logical scratch destination and staged or public output |
| Checks | Existing direct-core finite/domain check count |
| Scratch | Peak allocated scratch slots, not a sum over instructions |

Scratch registers may be reused. Aliased outputs still incur logical
output traffic. Costs are based on the lowered scalar operation stream;
the host compiler might fold, inline, eliminate or duplicate work. Checks
exclude wrapper-level policy and dispatch guards; the workload model can
price dispatch comparisons separately. Logical traffic is not a count of
actual cache or DRAM accesses. The objective is neither measured latency
nor a WCET bound. All search and storage budgets retain their previous
fail-closed semantics; no target optimum or executable is returned after
interruption.

## Native calibration proxy

```sh
cargo run --locked --release -p nitride --example target_cost_calibration
```

The standalone harness measures the admitted Rust scalar intrinsic loops
using 256 deterministic finite pairs with nonzero denominators, 4,096
passes per round, seven rounds and rotated measurement order. Each
intrinsic has an untimed warmup. It reports min/median/max picoseconds per
call and a candidate `TargetCosts` value using rounded positive median
loop times. Input and output barriers limit optimizer elimination, but the
identity, unary and binary timings include loop and barrier overhead;
timings may overlap or reverse expected hardware-operation costs. No
overhead subtraction or instruction latency inference is attempted.
The unmeasured checks/traffic/scratch terms are deliberately zero in the
candidate profile. It is advisory and not installed as a built-in hardware
profile. Repeat on the intended target with stable build settings and
validate the chosen whole strategies with representative workloads before
using a measured profile for selection.

One release-mode aarch64 macOS run (1,048,576 calls per round) produced
these raw medians in ps/call: identity 1027, neg 594, add 745, sub 742,
mul 745, div 751, min 737, max 738. Across the seven rounds the min/max
values overlapped substantially; these values are not portable hardware
costs nor evidence of a speedup.

## Acceptance

The regression fixture admits negation and subtraction-from-zero as two
strategies with identical output on the declared nonzero positive input
domain. Reversing the illustrative neg/sub prices (1/8 versus 8/1)
selects different rule DAGs even though both have one operation. Both
certificates pass and 1,025 evaluations, alternating signs of the zero
input, match bitwise. The target model also operates with the joint
partition/workload search; forced exhaustion or impossible core limits
withhold the result. A separate lowering test checks unary operand arity,
constant/register reads, scratch reuse, writes, checks, large weights and
uniform-cost parity.

The Gravity joint-transition example uses an illustrative nonuniform
profile, with per-leaf costs of 65 and 99 (instruction, read, write,
check and scratch components). Its 8,192-call workload has:

| Component | Score |
|---|---:|
| Weighted core | 669,568 |
| Dispatch | 16,384 |
| Switches | 640 |
| Split | 5 |
| Worst-case core + dispatch (unweighted) | 101 |
| Total (worst-case weight 3) | 686,900 |

The target-selected plan independently matches the checked workload bitwise
and preserves the previous compatibility proof. The hypothetical profile
is not the measured calibration profile; no hardware speedup or physical
controller validation is claimed. The standalone example exports the
target-specific C# plan and decomposition to
`joint-transitions/target/`.

```sh
cargo run --locked --release -p nitride-gravity-controller -- target/target-cost-verification
cp examples/gravity-controller/joint-transitions/{Program.cs,JointTransitionParity.csproj} \
  target/target-cost-verification/joint-transitions/target/
(cd target/target-cost-verification/joint-transitions/target && \
  dotnet run -c Release --project JointTransitionParity.csproj)
```

This reuses the existing independent C# parity harness, including overlap,
adjacent boundary, dwell/step guards and rollback checks.

Verified locally with the .NET SDK 8.0.410 (an exact SDK selection and
offline NuGet audit override were used for the package-free test harness):
the build reported zero warnings/errors; 8,192 cases and 128 switches
passed, including guards and rollback. Workspace: 1,069 passed, zero
failed, three ignored; formatting clean and all-target, all-feature Clippy
passed with the existing collapsible_if allowance.
