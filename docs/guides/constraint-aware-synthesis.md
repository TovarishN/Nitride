# Constraint-aware synthesis

Experimental embedding API: `nitride::synthesis::constrained`. A policy
extends [multi-input synthesis](multi-input-synthesis.md) with resource
budgets and numeric predicates. It selects among author-declared strategies,
not among invented operations.

## Policy syntax

```text
policy 1
budget work 9 scratch 56 steps 7
resource error work 1 scratch 8
resource spring work 2 scratch 8
# Every other rule must also have a resource declaration.
range limit 0 8
range desiredTorque -3 3
within torque desiredTorque 2
```

- `work` is additive estimated work units; `scratch` is additive estimated
  reserved scratch bytes. Neither is measured runtime latency or actual peak
  memory (the runner uses its own scratch storage). Every declared rule
  requires an estimate, including rules with zero estimates. Budgets are
  upper bounds and costs are independent positive objective values.
- `steps` counts selected computations, not evaluation iterations.
- `range SLOT MIN MAX` is an inclusive finite interval in the role's nominal
  type. `within SLOT REFERENCE TOLERANCE` checks absolute f64 difference against
  a nonnegative finite bound; both roles must share an exact nominal type.
  An overflowed difference fails the tolerance. The policy does not infer
  physical units or equivalence. Bounds and estimated resources are author
  assertions.
- All constraint roles must be available, even if not requested as outputs.
  Input roles are checked too. Static context capabilities still require
  explicit evidence from the caller.

## Search and evidence

Parse a policy against a specific `Synthesis` with
`Policy::parse(source, &synthesis)`. Submit
`PolicyRequest { search: Request { ... }, samples: &[&row1, &row2] }`.
Each finite sample row follows the available-role order, not declaration order.
In the sample-only Policy::plan API, numeric predicates require at least one row. Resource-only search may use zero rows; no numeric feasibility is demonstrated in that case. The separate [certified search](proof-driven-search.md) accepts proof-only requests without samples.

The planner uses uniform-cost search over immutable candidate DAGs. It may
deduplicate different topological orders of exactly the same set of rule IDs,
but does not equate alternative producers just because the available role
sets match. This preserves different resource estimates and sample values.
Positive cost and nonnegative additive resource estimates make pruning safe
for the declared policy: no later rule can overwrite a produced role or
decrease resource usage. Each fully available predicate is checked on all
supplied sample rows. The first complete candidate popped is provably
least declared cost within this finite rule library and sample set.

Results include selected plan, summed resource estimates, sample count,
blocked context evidence and counts/first evidence for resource, nonfinite,
and numeric predicate rejections. Rejection counts describe examined
transitions, not unique failing plans. NoPlan means no feasible plan was
found after exhaustive bounded-domain exploration; BudgetExceeded means
work or state capacity interrupted the proof and no plan is published.
Limits: 1 MiB policy source, 256 predicates, up to 16 sample rows and
4,096 admitted candidate states; request work limit 1–1,000,000 includes
rule examinations, relation closure, sample evaluation and predicate checks.
The candidate state limit is smaller than the unconstrained planner because
sample values are retained. The algorithm is exponential in general.

## Execute and emit

Use `PolicyPlan::runner().evaluate(input)` or `PolicyPlan::emit_csharp()`.
Both perform the same finite checks, then evaluate all policy predicates in
declaration order before publishing outputs. Rust policy errors identify the
constraint index and source span; C# errors include the same location.
C# constants preserve exact f64 bits, including signed zero and subnormals.
Overlapping input/output spans are supported, and failures leave C# output
unchanged. The underlying `PolicyPlan::plan()` is exposed for inspection;
its raw runner and emitter are **unguarded**, so use the policy wrappers for
policy-enforced execution.

No sample selection proves a predicate over a continuous domain or arbitrary
future inputs. Runtime validation is therefore mandatory when the policy
must hold on each new evaluation. Resource checks certify only declared
estimates for the selected fixed plan, not actual execution resource use.

## Gravity demonstration

The standalone controller declares a full PD strategy and an explicitly
admitted approximate spring-only strategy that omits damping. The latter is
not semantically equivalent to PD and is not proposed for actual robot use.
Two training samples distinguish the strategies. The stricter policy limits
desired torque to ±3 and the clamp deviation to 2; the relaxed policy allows
±4 and clamp deviation 4. These are illustrative envelope constraints, **not**
a demonstrated error bound relative to the full PD strategy.

| Policy | Selected strategy | Cost | Operations | Estimated work | Estimated scratch |
|---|---|---:|---:|---:|---:|
| Strict | Full PD | 9 | 7 | 9 | 56 B |
| Fast | Spring only | 6 | 5 | 6 | 40 B |
| Strict + fast resource budget | NoPlan | — | — | — | — |

The host supplies ValidTorqueLimit context; the policy also checks the limit
is within [0, 8] at runtime. Both selected plans match independent checked
DSL and handwritten formulas over 4,096 verification rows each, including
signed zero. Both emitted .NET 8 plans independently match all 4,096 rows,
support overlapping spans and reject unseen constraint violations and
nonfinite inputs without writing outputs. This is strategy selection and
backend parity, not a simulator, stability, controller quality or speed test.

```sh
cargo test --locked -p nitride-gravity-controller constraint_demo
cargo run --locked --release -p nitride-gravity-controller -- target/constraint-verification
for mode in strict fast; do
  cp examples/gravity-controller/constraints/{Program.cs,PolicyParity.csproj} \
    target/constraint-verification/constraints/$mode/
  (cd target/constraint-verification/constraints/$mode &&
    dotnet run -c Release --project PolicyParity.csproj -- "$mode")
done
```

Each export contains checked DSL source, generated C#, rule provenance
(`plan.tsv`) and constraint-index/source-span map (`policy.tsv`).
