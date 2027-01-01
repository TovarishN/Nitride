# Unified semantic synthesis, optimization and emission

Experimental embedding API: `nitride::semantic_pipeline`. This joins
[typed relations](typed-relations.md), [multi-input synthesis](multi-input-synthesis.md),
[constraint policies](constraint-aware-synthesis.md) and
[domain-certified optimization](semantic-optimizer.md) without a generated
DSL or a host-callable round trip.

## Compile

The caller supplies a validated catalog/.nrel/.nsem contract, named-role
.nsynth synthesis declaration, .npolicy resource and numeric constraints,
ordered inputs and goals, static context capability evidence and optional
sample rows, as before. In addition, provide finite input intervals and a
preference over optimizer operation/check/register counts.

```rust
use nitride::semantic_pipeline::{compile, CompileOptions, ProofMode};
use nitride::semantic_optimizer::{Interval, Weights};
use nitride::synthesis::constrained::{Policy, PolicyRequest};

fn example(policy: &Policy<'_, '_>, request: PolicyRequest<'_>,
           domain: &[Interval], row: &[f64]) {
    let report = compile(policy, request, CompileOptions {
        domain,
        weights: Weights { operations: 10, checks: 1, scratch_slots: 1 },
        proof_mode: ProofMode::RequireProven,
    }).unwrap();
    println!("{:?}", report.status);
    if let Some(compiled) = report.compiled {
        let mut runner = compiled.runner();
        println!("{:?}", runner.evaluate(row));
        let csharp = compiled.emit_csharp();
        // Return/save the checked standalone implementation.
        println!("{}", csharp);
    }
}
```

Domain interval order matches the request's available-role order, not
declaration order. Sample feasibility and proof domain are independent: the
search checks the requested samples, while interval proof establishes a
separate whole-domain certificate. Calibration samples must be in-domain.

### Compilation stages

1. Search for the least declared-cost strategy under the original policy,
   retaining context proofs, resource estimates, rejection and exhaustion
   evidence.
2. Lower its validated immutable ordered rules directly to numeric optimizer
   instructions with exact nominal types and .nsynth rule/source identities.
3. Create staged output roots: public outputs first, then each additional
   role referenced by any policy constraint once. All such roles remain live.
4. Prove finite execution and bounds over the supplied domain; certify ranges
   and same-type tolerances. Derive and select equivalent output-only
   implementations using the shared optimizer.
5. Produce reusable guarded Rust and standalone C# execution that checks
   every original policy predicate before publishing the public outputs.

In the original RuntimeGuarded and RequireProven modes, this is a **two-level** optimization: sample-optimal declared strategy first,
then variants of that strategy. It is not a joint global search across
optimized strategies. The newer SearchProven and compile_joint APIs are described in [proof-driven strategy search](proof-driven-search.md). Selected rule costs, static capabilities, dependencies
and .npolicy resource budgets are preserved; the compiler does not grant
resource credits for removed arithmetic, invent a new strategy, or replan
for new runtime inputs. Optimizer metrics, including register counts, are
separate from declared estimates and total runtime memory.

## Proof and outcomes

A policy range is certified if the inferred value interval lies completely
inside the requested range and all numeric operations are finite. A tolerance
is certified using a correctly rounded subtraction interval contained in
[-tolerance, tolerance]; a role compared with itself has exact zero
difference if its value is finite. [Correlation-aware proofs](correlation-aware-proofs.md) now preserve bounded affine dependencies and rounded difference enclosures.
Unknown bounds, potential overflow or zero division, or an enclosure too
wide for the policy are **unproven**, not necessarily false.

| Status | Meaning |
|---|---|
| Compiled | A strategy was selected and compiled under the requested proof mode. |
| NoPlan | The policy search completed with no feasible strategy for supplied samples and estimates. |
| BudgetExceeded | Work or state limit interrupted the search; no candidate is published. |
| SelectedPlanUnproven | The selected strategy passed sample search but required whole-domain proof could not be established. No compiled output; other strategies are not exhaustively disproven. |

In `RuntimeGuarded` mode, a finite-domain optimization may still be selected
even when policy predicates are not proven. The original runtime predicates
remain enforced. If finite proof is missing, only the checked General
variant is available. In `RequireProven` mode, all numeric instructions
and all policy predicates must be certified for the selected strategy over
the domain. This is a compilation admission condition; outside the domain
the same original strategy is executed with guarded General fallback,
not rejected merely for falling outside the certificate.

A report includes the original search result and optional
`DomainCertificate` containing domain intervals, per-role bounds, finite
unknown evidence, and predicate index/span, relevant bound, and status.
A compiled plan exposes origin mapping, selected policy/strategy evidence,
staged role identities, variant metrics, Pareto frontier, and transformation
evidence. The raw selected PolicyPlan remains available for inspection;
its raw numeric plan is not the unified execution entry point.

## Guarded runtime and code emission

`CompiledPolicy::runner().evaluate(input)` returns both selected variant and
exactly the requested outputs in request order. The preferred domain variant
is used only when inputs match the domain; otherwise use General. All
numeric failures map back to original input role or synthesis rule ID and
.nsynth span. All policy predicates are checked in original declaration order
after computing staged roots (even if certified on the domain). Errors
retain original policy index/.npolicy span.

`emit_csharp()` emits `NitrideUnifiedPlan.Evaluate(ReadOnlySpan<double>,
Span<double>)` returning variant 0/1/2 for General/DomainPruned/DomainSpecialized.
A private nested Core stages at most 64 values on the stack. The public
output length is exact, and hidden policy values are not accessible through
it. Policy guards execute before copying the public prefix. Input/output
overlap is safe and failure leaves output unchanged. Rule errors include
original IDs and .nsynth spans. The proof and numeric policies are not a
sandbox for arbitrary host code; only admitted finite pure intrinsics run.

Weighted preference is deterministic. A caller may use `choose(weights)` or
`calibrate(rows, rounds).fastest()` and then call `runner_with_variant` or
`emit_csharp_with_variant`. Calibration validates every row against the
original policy and bit-compares candidate cores before timing. Timings
cover direct core computation with staged outputs, not policy guard or
dispatch overhead, C# or live simulator performance.

## Standalone Gravity proof of capability

Reuse the existing strict and fast .npolicy declarations and the explicit
spring-only approximate rule. Request only torque; limit and desired torque
are private staged roots needed by policy. Training samples select strict
full PD or fast spring-only. The narrow domain is target/velocity [0.875,1],
position 0, stiffness 4, damping 2, limit [4,8]. The strict desired torque
bound is [1.5,2.25]; fast desired torque bound [3.5,4]. The original ranges
and clipping tolerances are certified for both. Clamp operations can be
eliminated without changing any requested or constraint value.

| Policy/domain | Strategy | Declared cost | Arithmetic core | Proof |
|---|---|---:|---|---|
| Strict/narrow | Full PD | 9 | 7 → 4 | All proven |
| Fast/narrow | Spring only | 6 | 5 → 2 | All proven |
| Strict/wide | Full PD | 9 | 7 → 4 | Finite; policy unproven |

The strict wider domain increases target up to 1.5 and limit minimum to 5.
`RequireProven` reports SelectedPlanUnproven, while RuntimeGuarded can
optimize and correctly refuses an **in-domain** row whose hidden desired
torque violates the policy. Outside the proof domain, both narrow and wider
plans use checked fallback; negative limits, excessive desired torque,
excessive clamp deviation, nonfinite rule results and invalid inputs retain
the original failure identity. Strict policy plus the fast resource budget
is NoPlan for the supplied samples.

Across all three compiled instances, 24,576 Rust input cases (12,288
in-domain and 12,288 fallback) matched the original policy runner,
independently checked DSL and handwritten formulas bit-for-bit. The emitted
.NET 8.0.410 C# instances independently matched the same 24,576 rows,
including overlapping spans, signed zeros, invalid public output length,
policy and numeric failure atomicity, and recovery. The DSL spelling
adapter is only an independent test oracle; production compilation uses the
validated typed DAG directly. This proves backend behavior under stated
contracts, not controller equivalence between PD and its approximate strategy,
real simulator safety, or measured resource savings.

```sh
cargo test --locked -p nitride-gravity-controller pipeline_demo
cargo run --locked --release -p nitride-gravity-controller -- target/pipeline-verification
for mode in strict fast wide; do
  cp examples/gravity-controller/pipeline/{Program.cs,PipelineParity.csproj} \
    target/pipeline-verification/pipeline/$mode/
  (cd target/pipeline-verification/pipeline/$mode &&
    dotnet run -c Release --project PipelineParity.csproj -- "$mode")
done
```

Exports include selected checked DSL (for testing), generated C#,
rule-map TSV, certificate/provenance report and expected failing rule.
Certified alternative search and joint structural objectives are now available in [proof-driven strategy search](proof-driven-search.md). Bounded [correlation-aware proofs](correlation-aware-proofs.md) are also available. Future work includes richer nonlinear proofs, dynamic replanning and actual Gravity integration.

The [adaptive certified domains API](adaptive-certified-domains.md) composes certified strategies across disjoint input boxes; its partition-level entry point explicitly rejects outside-root inputs rather than choosing an arbitrary region fallback.
