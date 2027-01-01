# Correlation-aware semantic proof

Nitride's checked numeric analysis now augments rectangular interval bounds
with bounded sparse affine enclosures. The same calculus is used by
[certified strategy search](proof-driven-search.md), final policy
certification and [semantic optimization](semantic-optimizer.md).
No declaration changes or opt-in flag are needed; sample-only search is
unchanged. Stronger proofs can admit additional strategies and variants.

## Why preserve correlations?

Given independently bounded values x in [-100, 100] and y = x + 0.25,
rectangular subtraction yields an enclosure roughly [-199.75, 200.25]
for y - x. It loses the fact that both expressions share x. The new
analysis retains a common symbolic atom for x and a residual enclosing the
offset and the original operation's rounding error. Subtracting x cancels
the common coefficient, establishing a much narrower tolerance.

Equal intervals are not evidence of shared identity: two unrelated inputs
with the same bounds remain independent. Domain inputs still form a
rectangular product; the analysis does not assume correlated input rows
or narrow the domain using constraints that have not yet been proved.

## Representations and guarantees

Each immutable finite role or checked term carries its rounded-value
interval and a sparse real affine enclosure:

- Up to four symbolic atoms representing immutable finite values, with
  exact signed 32-bit integer coefficients.
- A finite interval residual, enclosing all discarded correlations and
  roundoff represented by that form.
- Common atoms can cancel or combine exactly. Addition, subtraction,
  negation and multiplication by a singleton exact i32 support affine
  propagation. Identity preserves the same fact. Min/max may preserve an
  operand fact when the comparison is proven.
- Non-affine operations (including general multiplication and division),
  capacity overflow, coefficient overflow or an unavailable finite
  enclosure fall back to a fresh opaque atom if rounded interval transfer
  certifies the result. Subsequent reuse of that value can still correlate.
  A singleton numerical interval can be represented as a constant.
- Real-form endpoint arithmetic rounds outward to adjacent representable
  floats. For each non-exact admitted operation, its residual includes a
  conservative full adjacent spacing at the largest magnitude of the
  rounded-result enclosure, accounting for subnormals and round-to-nearest
  binary64. At the maximum finite magnitude, an unrepresentable spacing
  drops the affine form rather than assuming a finite error.
- A finite real enclosure with finite representable endpoints also encloses
  the correctly rounded result by monotonicity of rounding. It can therefore
  prove finite execution even when spurious independent corners overflow,
  for example x + (-x) with one shared finite x. Ordinary interval transfer
  remains available and intersects the affine enclosure when both succeed.
  A zero-containing divisor remains unknown; an unknown operand never
  becomes certified merely because a later expression cancels it.

The affine part is an abstract enclosure of the **original rounded program**,
not permission to reassociate or substitute mathematically equal real
expressions. Coefficients and storage are bounded; nonlinear relationships,
some cancellation cases and correlated input assumptions remain beyond this
calculus. A proof failure is not a counterexample or a physical
infeasibility statement. Existing search work units remain abstract budget
units; per-fact propagation and storage are bounded by the fixed atom cap,
but neither budgets nor structural metrics measure proof latency/memory.

## API and specialization

`RangeProof::difference_bound(left_term, right_term)` and
`output_difference_bound(left_index, right_index)` provide an enclosure
of the correctly rounded difference when both finite terms can be proven.
Like `output_bound`, these are local evidence: use `all_finite()` when
asserting successful execution of the entire graph. Invalid indices return
None. Policy Within uses this same difference calculus both during
incremental search and in final certificate construction.

Specialization can select a min/max operand using its independently
bounded or correlated comparison. `Elimination::CorrelatedBranch`
records the original term/span, chosen operand and signed difference
interval. The first operand still requires strict ordering; equality
selects the second, preserving signed-zero bit patterns. A finite rounded
difference cannot be zero for two different finite binary64 values, whose
separation is at least one subnormal. The existing nominal-type check
remains mandatory. The proof never rewrites an arithmetic expression by
real algebra. Outside the proof domain, General executes the original
checked strategy, and policy guards still run before output publication.

## Gravity acceptance

The standalone controller adds an explicitly declared relative upper bound
min(springTorque, desiredTorque) before the ordinary torque clamp; it is
redundant when damping contributes positively, but can change the fallback
strategy for negative angular velocity. This is a deliberately constructed
proof fixture, not a change to the actual Gravity simulator or an assertion
that this controller should be used in a real robot.

Domain: target [-1, 1], position 0, velocity [0.25, 0.5], stiffness 4,
damping 2, limit [5, 8]. The independently bounded spring torque is [-4, 4]
and desired torque is [-5, 3.5]. Policy requires desired torque within
1.00000000001 of spring torque and final torque within that same tolerance
of desired torque.

| Property | Rectangular estimate | Correlation-aware proof |
|---|---|---|
| Desired minus spring | [-9, 7.5] | [-1.0000000000000033, -0.499999999999997] |
| Policy tolerance | Unproven | Proven |
| Relative upper branch | Overlapping operands | Desired selected |
| Final torque minus desired | Not established by rectangular bounds | [0, 0] |

Proof-only SearchProven and joint search certify the same policy. The joint
direct-core cap of four operations is satisfied: eight original operations,
four specialized operations, two scratch slots. A tighter 0.49 tolerance
returns NoCertifiedPlan. Outside the domain the original relative clamp
runs and can actually change the returned torque for negative velocity.

8,192 bitwise Rust cases (4,096 in-domain, 4,096 fallback) were compared with
the original checked policy, independent checked DSL and handwritten
formulas. Emitted C# independently passed the same 8,192 rows with .NET SDK
8.0.410, including signed zeros, output overlap, all four predicate failures,
nonfinite-input/rule provenance, private stages and unchanged output on
failure. Core reductions are structural, not measured speedup.

```sh
cargo test --locked -p nitride-gravity-controller correlation_demo
cargo run --locked --release -p nitride-gravity-controller -- target/correlation-verification
cp examples/gravity-controller/correlation/{Program.cs,CorrelationParity.csproj} \
  target/correlation-verification/correlation/
(cd target/correlation-verification/correlation &&
  dotnet run -c Release --project CorrelationParity.csproj)
```

Use a locally installed SDK with the net8.0 reference pack (verified on
8.0.410). The emitted directory contains generated guarded C#, checked DSL,
provenance TSV and certificate/branch evidence. No hosted CI or real
simulator validation is claimed.
