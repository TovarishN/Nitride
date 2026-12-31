# Computational fusion of independent policies

Experimental local Rust API. Fusion combines pure finite-binary64
execution plans over one caller-defined input ABI, sharing exact
intermediate computations while preserving each member's independent
result contract.

## Use

Construct a reusable `semantic_pipeline::FusedPolicyRunner` from compiled
policies. Each mapping lists global input indices in the corresponding
policy's original input order. Repeated indices explicitly denote the same
input; equal names, types, domains or observed values are not sufficient.

```rust,ignore
use nitride::semantic_pipeline::{FusedPolicyRunner, PolicyFusionMember};

let mapping = [0, 1, 2, 3, 4, 5];
let mut fused = FusedPolicyRunner::new(6, &[
    PolicyFusionMember { policy: &torque_policy, inputs: &mapping },
    PolicyFusionMember { policy: &telemetry_policy, inputs: &mapping },
])?;
let result = fused.evaluate(&input)?;
let (variant, torque) = result.member(0).expect("member")?;
let (_, telemetry) = result.member(1).expect("member")?;
```

For trusted non-policy execution plans, use
`semantic_optimizer::{FusedRunner, FusionMember}` with the same mapping
contract. An invalid mapping, global input length or construction limit is
an outer error. Each member keeps its own output ordering, local input error
indices, original operation failure order and, for policies, source identity.
No failed member's output is published. There is no all-member transaction
and no stateful sequencing.

## Algorithm and boundaries

- Decode each plan's registers into immutable value versions. Intern
  operations by intrinsic, ordered operand IDs and exact binary64 constant
  bits. Unary operations have one meaningful operand. Recursive identity
  permits sharing across distinct DAGs; signed zeros are never conflated.
- A member's domain and original operation sequence are retained separately.
  Evaluate the union of operations needed by members passing their
  input/domain checks, then inspect intermediate results in each member's
  original order. Pure arithmetic can be evaluated speculatively after a
  numeric failure, but cannot hide that failure or publish a rejected result.
- Each compiled policy retains its preferred core variant and all staged
  constraint roots. Outside its preferred domain it uses its own ordinary
  dispatcher and general fallback. Policy predicates are checked separately;
  only the original public output ABI is exposed.
- Construction rejects more than 64 members, 65,536 original operations,
  4,096 global inputs, 4,096 total mapped inputs, or 4,096 staged outputs.
  Storage is reused across calls; one value is kept per unique operation
  instead of register lifetime reuse. No memory or latency improvement is
  implied.

`FusionStats` reports original and unique operation counts, actual union
evaluations, and number of independent fallback members. The operation
counts describe the preferred graphs; actual union evaluations exclude
fallback work, guard checks and lookup overhead. Do not compare the counts
as whole-workload runtime costs when fallback occurs.

## Gravity demonstration

`cargo run --release --locked -p nitride-gravity-controller -- <export-dir>`
writes `joint-transitions/fusion.txt`. A separately certified desired-torque
telemetry policy and torque-command policy use the same physical input tuple
in the left certified region. They are **not** alternative regional strategies
or consecutive stateful transitions.

Across 8,192 in-domain pairs (16,384 policy results), both outputs and selected
variants match the independent runners bit-for-bit. Separate cores evaluate
32,768 intrinsics; fusion evaluates 16,384 (50% fewer), with no fallback.
This is a work-count experiment, not a measured latency speedup or a validated
physical controller.

No algebraic reassociation, inferred semantic equivalence, cross-policy
strategy re-ranking, incremental/parallel/SIMD fusion, or fused C# emission
is implemented. Those require independent cost and safety evaluation.
