# Proof-driven strategy search and joint optimization

Experimental Rust embedding APIs build on the [unified semantic pipeline](unified-semantic-pipeline.md).
No new declaration syntax is required.

| API / mode | Selection |
|---|---|
| Policy::plan | Least declared cost under samples, estimated resources and static capabilities |
| compile / RuntimeGuarded | Sample-selected strategy, checked runtime with domain optimization when possible |
| compile / RequireProven | Sample-selected strategy, rejected if domain proof fails |
| Policy::plan_certified or compile / SearchProven | Least declared cost among strategies admitted by whole-domain proof |
| compile_joint | Least weighted optimized-core score among certified ordered goal-prefix DAGs |

```rust
use nitride::semantic_pipeline::{compile, compile_joint, CompileOptions,
    CoreLimits, JointOptions, ProofMode};
use nitride::semantic_optimizer::{Interval, Weights};
use nitride::synthesis::constrained::{Policy, PolicyRequest};

fn example(policy: &Policy<'_, '_>, request: PolicyRequest<'_>,
           domain: &[Interval]) {
    let weights = Weights { operations: 10, checks: 1, scratch_slots: 1 };
    let certified = compile(policy, request, CompileOptions {
        domain, weights, proof_mode: ProofMode::SearchProven,
    }).unwrap();
    println!("{:?}", certified.status);

    let joint = compile_joint(policy, request, JointOptions {
        domain, weights,
        limits: CoreLimits { operations: Some(2), checks: None,
                             scratch_slots: Some(1) },
    }).unwrap();
    println!("{:?} {:?}", joint.status, joint.ranking);
    if let Some(compiled) = joint.compiled {
        println!("{}", compiled.emit_csharp());
    }
}
```

Domain intervals must be finite and ordered by the request's available roles.
Certified search accepts zero sample rows (proof-only requests); supplied
samples must still satisfy the original policy, independently of whether
they lie within the domain. The older sample-only mode requires rows for
numeric predicates.

## Proof admission

Each candidate keeps bounds and bounded affine facts for its immutable roles. The shared optimizer
proof transfer checks the next admitted pure operation for finite
execution. As soon as all roles of a predicate exist, its bounds must
certify the range or tolerance. A finite role compared with itself has zero
difference. If proof is missing, that producer prefix is pruned: later rules
cannot overwrite a role. Alternative producers remain eligible. The final
compiler independently reconstructs the whole-domain certificate with the
same arithmetic and predicate calculus.

Rejected proof prefixes have separate counts and first numeric/predicate
evidence. Numeric failures identify the rule and source span and an unknown
reason; predicate failures identify the constraint index/span, relevant
bound (possibly unknown), required interval, and triggering rule if any.
These are proof failures, not automatically counterexamples. The newer
[correlation-aware calculus](correlation-aware-proofs.md) preserves bounded
affine dependencies; no arbitrary relational proof or continuous constraint
narrowing is performed.

## Joint objective and bounds

For every completed certified ordered goal-prefix DAG, the shared optimizer
derives equivalent output-only implementations with private constraint
roots retained. Joint ranking chooses the eligible Pareto variant minimizing
weighted operation, check, and scratch-slot counts. Complete plans are
compared by score, then declared cost, then deterministic discovery order;
within a plan variant identity breaks a score tie. Different execution
orders of the same selected rules are retained because register reuse can
differ. Search stops extending a prefix when all goal and constraint roles
are available.

The original estimated resource budgets, capability checks, samples and
proof admission still apply. The new optional CoreLimits are additional
hard limits on the *preferred direct in-domain core*. Explicit variant
selection, weighted preference and calibration cannot select an over-limit
preferred core. The general checked fallback outside the domain may
exceed these limits. Counts exclude dispatch and policy guards; they are
neither elapsed time nor total allocation/stack memory.

Joint search exhausts the admitted finite ordered-prefix space to certify
optimality within the existing derived variants. It does not invent rules,
add redundant operations after goal completion, or guarantee an optimum
over arbitrary programs or all possible compiler transformations. It is
exponential in general. Rank evaluation additionally charges
`1 + 16 * (available inputs + steps) + 2 * constraints` abstract work units
per completed goal. This is a deterministic bounded-search accounting
heuristic, not a measured runtime bound.

| Outcome | Interpretation |
|---|---|
| Compiled (Found at planner level) | Certified selected plan, or joint optimum for the admitted space |
| NoCertifiedPlan | Search exhausted without a conservatively certifiable plan; not a physical infeasibility proof |
| NoOptimizedPlan | Certified goals exist, but no eligible ranked optimized core was found |
| BudgetExceeded | Work/state capacity interrupted search; no provisional winner or score |
| SelectedPlanUnproven | Legacy RequireProven selected one sample winner that could not be certified |
| NoPlan | Legacy sample search exhausted without a feasible strategy |

Ranking statistics count completed ordered goals and rejected goals, not
unique rule sets. A best score is published only on successful exhaustive
joint ranking. The returned compiled plan retains its domain certificate,
selection evidence, metrics, and guarded execution and emission contract.

## Gravity acceptance

The six-input domain is target [0.625, 1], position 0, velocity [0.75, 1],
stiffness 4, damping 2, limit [4, 8]. Under strict policy, the spring-only
approximation passes the small sample but its desired-torque bound [2.5, 4]
exceeds the policy upper bound 3. Full PD has bound [0.5, 2.5] and is
certified. Under a relaxed policy, both strategies are certifiable. For the
joint experiment deliberately increase the spring-only rule cost from 2 to
8 and relax the resource budget to admit both.

| Experiment | Selection | Declared cost | Operations before / after |
|---|---|---:|---:|
| Strict RequireProven | Spring only, unproven | 6 | Not compiled |
| Strict SearchProven | Full PD | 9 | 7 / 4 |
| Relaxed SearchProven, repriced | Full PD | 9 | 7 / 4 |
| Relaxed joint, repriced | Spring only | 12 | 5 / 2 |

Joint ranking visited 57 complete certified ordered prefixes; 18 failed the
core limits (2 operations, 1 scratch slot), with winning score 41, 17,445
work units and 360 states. The unrestricted joint search chose the same
winner. A tighter strict policy demonstrates NoCertifiedPlan, a one-op core
limit demonstrates NoOptimizedPlan, and reducing the completed joint search's
work budget by one demonstrates exhaustion after complete goals without a
provisional result. Proof-only strict search selects the same full PD plan.

Each compiled strict and joint instance matched original policy execution,
independently checked DSL, and handwritten formulas for 8,192 bitwise Rust
cases (4,096 in-domain and 4,096 fallback). Emitted standalone C# independently
matched the same 16,384 total rows using .NET SDK 8.0.410; private roots,
signed zeros, overlapping buffers, failure identity and publication
atomicity were checked. The approximate spring-only controller is explicitly
author-admitted, not equivalent to PD and not validated for a physical
robot. The repricing is illustrative and not measured execution cost.

```sh
cargo test --locked -p nitride-gravity-controller proof_search_demo
cargo run --locked --release -p nitride-gravity-controller -- target/proof-search-verification
for mode in certified joint; do
  cp examples/gravity-controller/proof-search/{Program.cs,ProofSearchParity.csproj} \
    target/proof-search-verification/proof-search/$mode/
  (cd target/proof-search-verification/proof-search/$mode &&
    dotnet run -c Release --project ProofSearchParity.csproj -- "$mode")
done
```

Outputs include checked DSL, guarded C#, domain certificate and rule map;
the joint export includes ranking statistics. This is standalone parity
evidence, not hosted CI, installed-editor validation or live Gravity
integration.

For domains where a single strategy cannot be certified, [adaptive certified domains](adaptive-certified-domains.md) now offers bounded regional joint compilation with complete-coverage dispatch.
