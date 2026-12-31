# Gravity-style runtime compiler

Target: merged main d9a5795. Keep the primary checkout untouched.
Open Brain is unavailable in this session; use current repository sources.

1. Add an experimental numeric backend to the Rust facade. Consume checked HIR,
   require explicit typed input declarations and an exact operation allowlist;
   reject host contracts, effectful/unknown operations, text and unsupported
   value layouts. No changes to parser or ordinary interpreter semantics.
2. Build an ordered dependency graph with per-input bitsets (at most 64 numbered
   inputs), finite constant folding and common-subexpression reuse for the
   closed set of pure arithmetic intrinsics. Use exact input bit changes rather
   than approximate equality. Preallocate execution scratch; reset caches after
   any failure. Preserve HIR node identities and origins even for aliases.
3. Generate standalone C# with the same order, input checks, dependency masks,
   caching, error locations and observable results; use numeric slots to avoid
   injecting source identifiers. Export file-local provenance in the example.
4. Implement a typed PD joint controller with explicit Angle, AngularVelocity,
   Stiffness, Damping, Torque and Duration nominal types. Test unit errors,
   clamps, input changes (configuration, target and substep), independent
   interpreted host bindings, and deterministic Rust/C# parity. Measure one
   million steps, allocations, and handwritten C# in release mode.
5. Check editor regressions and report unavailable GUI acceptance explicitly.
   Assess dependency invalidation and cross-file rename/hints as separate
   scoped editor improvements; never enable unsafe rename or invalidation.
   General catalogs, arbitrary effects, parallelism and native machine-code
   emit are outside this first controller backend.

Acceptance: focused regression tests, full workspace tests, quality checks
and reproducible release benchmark. Do not claim real Gravity integration:
consumer production repository is outside this checkout's writable scope.
