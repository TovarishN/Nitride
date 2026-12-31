# Declarative numeric semantics (experimental)

A semantic profile (`.nsem`) is an explicit author-certified contract
between a generated Nitride catalog and the finite numeric graph backend.
It is separate from the catalog and grammar: no core grammar/catalog
syntax, manifest schema or IDE integration has been changed. Version 1
uses a small line-oriented parser (one declaration per line, whitespace
separated, `#` comments, declarations before use).

## Authoring

This excerpt from [Gravity.nsem](../../examples/gravity-controller/language/Gravity.nsem)
illustrates nominal types, certified intrinsic mapping, domain vocabulary
and a guarded rewrite:

```text
semantic 1
finite Core.Scalar
finite GravityController.Angle
operation GravityController.DivideAngle GravityController.Angle Core.Scalar -> GravityController.Angle = div smooth
capability angle-transform
has GravityController.DivideAngle angle-transform
rewrite unit-angle-divisor GravityController.DivideAngle divide-one
```

- `finite TYPE` admits an existing exact catalog type to the f64 backend.
- `operation ID ARG ... -> RESULT = INTRINSIC DIFFERENTIATION` requires the
  full nominal signature and matching host handler/arity. Intrinsics are
  identity, neg, add, sub, mul, div, min, max. The author certifies that the
  host behavior agrees; the engine does not inspect arbitrary host code.
- Differentiation may be `smooth` for smooth-in-domain arithmetic,
  `piecewise` for min/max, or `disabled` for any admitted operation.
  Active dependent disabled terms raise a source-specific derivative error;
  they may still be evaluated normally.
- `capability NAME` and `has OPERATION NAME` create arbitrary domain tags
  and direct membership. Tags are author assertions, not inferred proofs
  or transitive properties. They cannot authorize unsafe transforms.
- `rewrite NAME OPERATION TEMPLATE` binds a unique rule name to an exact
  declared operation. Unknown, duplicated and incompatible declarations
  fail with a byte span in the profile. Full declared signatures and
  handlers are revalidated against the program catalog (including unused
  declarations).

## Supported proof templates

| Template | Matched shape | Condition |
|---|---|---|
| identity | identity(x) | result type equals x type |
| double-negation | neg(neg(x)) | same operation ID, unary same type |
| min-self | min(x,x) | same canonical operand and result type |
| max-self | max(x,x) | same canonical operand and result type |
| divide-one | div(x,1) | right operand is exact finite 1, same result type as x |
| multiply-one | mul(x,1) | right operand is exact finite 1, same result type as x |
| subtract-positive-zero | sub(x,+0) | right operand has positive-zero bits, same result type as x |

Every replacement additionally has an identical dependency mask and an
earlier term ID. The optimizer replaces a computation with an alias
in one postorder pass; intermediate terms and all trace slots remain.
Rules do not reassociate, eliminate arbitrary subexpressions, infer
purity, or permit an author to assert an arbitrary equation. In
particular, addition by positive zero is not bit-preserving for negative
zero. These templates apply to finite f64 under ordinary IEEE arithmetic;
numerical validity of all original operands is still checked. Already
folded/CSE'd computations produce no new rewrite evidence.

## Embedding

```rust
let profile = nitride::semantic_profile::SemanticProfile::parse(
    include_str!("Gravity.nsem"), &LANGUAGE,
)?;
let graph = nitride::semantic_graph::Graph::compile_profile(
    &program, &inputs, &profile,
)?;
let effort: Vec<_> = graph.with_tag("actuator-effort").collect();
let evidence = graph.rewrites();
let output = graph.plan().emit_csharp();
```

The graph remains an owned representation of original checked terms;
profile tag membership, effective differentiation policy and rewrite
evidence are inspectable independently of the optimized plan. The
existing explicit Rust registration APIs retain their defaults.
`Graph::compile_profile` opts into the declared rules. Constraints and
automatic differentiation consume original graph semantics; both Rust
execution and generated C# consume the optimized plan. No runtime host
effects are admitted.

## Reproduce the proof fixture

From the repository root:

```sh
cargo test --locked -p nitride-gravity-controller
cargo run --release --offline --locked -p nitride-gravity-controller -- "$PWD/target/declarative-semantics"
cp examples/gravity-controller/rewrites/{Program.cs,RewriteParity.csproj} target/declarative-semantics/rewrites/
cd target/declarative-semantics/rewrites
printf '%s\n' '{"sdk":{"version":"8.0.410","rollForward":"disable"}}' > global.json
printf '%s\n' '<configuration><packageSources><clear /></packageSources></configuration>' > NuGet.Config
dotnet build RewriteParity.csproj -c Release --disable-build-servers --configfile NuGet.Config -p:NuGetAudit=false
dotnet bin/Release/net8.0/RewriteParity.dll
```

Use a locally installed .NET 8 SDK. The fixture writes the baseline and
optimized C# classes and `rewrite-evidence.tsv`, whose separate profile
and program byte coordinates map to Gravity.nsem and rewrite.control.

Local arm64 release evidence: seven applied rules reduced the plan from
12 to 5 computation slots (58.3% fewer computations, not a measured
latency improvement); all HIR slots remain. 4,096 deterministic finite
input cases including signed zeros, subnormals and extreme values matched
the original graph bit-for-bit in Rust. 4,096 generated C# baseline and
optimized cached/direct cases also matched, including trace values/flags.
Overflow in two operations returned the same first failing node (30).
The generated C# build had zero warnings/errors; the existing Gravity
MotorIntent fixture still passed 4,800 substeps with zero allocations.
This fixture exercises typed angle transforms and torque, not an actual
CAD geometry kernel or full Gravity simulator.
