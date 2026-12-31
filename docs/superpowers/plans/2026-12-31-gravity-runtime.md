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

## Execution ledger

| Work | State and evidence |
|---|---|
| Runtime inputs and typed plan | Implemented at `61090e8`: explicit catalog host inputs, exact intrinsic contracts, finite-number checking and dependency masks. |
| Semantic optimization | Constant folding, common-subexpression reuse and exact input-bit invalidation; failure resets cache; no unsupported operation admitted. |
| Rust and C# execution | Cached traceable execution and direct checked C# emission; per-node provenance. Independent interpreter parity on 1,024 varying inputs; bitwise handwritten parity for one million Rust and C# calls. All successful benchmark loops have zero allocations. [Raw measurements](../../benchmarks/reports/benchmark-2026-12-31-gravity-controller.json). |
| Cross-file editor work | Guarded rename and pure lazy hints, with file-local UTF-16 tests and refusal for missing runtime inputs. |
| Joined incremental semantics | Prototype `ae1c153`, 256 matched edits per binary, binding reuse and fresh-oracle parity. p95 gains 6.4–12.9% are below the 15% target; several peak RSS observations rose. Reverted default path in `fc03aac`. [Report](../../benchmarks/reports/benchmark-2026-12-31-joined-snapshots.md). |
| Local acceptance | 445 affected core/facade/preparation/codegen/controller tests (including three original controller tests), final four controller tests, 308 LSP tests, five targeted CLI tests, three native language expectations. Workspace all-feature/all-target Clippy and formatting passed. Version and historical evidence manifests passed. |
| Installed editors | Both fresh disposable launch attempts failed before the host started; protocol checks passed. [Record](../../testing/multi-file-editor.md#gravity-runtime-follow-up). |

The initial broad workspace test command did not produce a verified final
result: automatic review refused collection with a warning about access to
the instance-metadata endpoint. No such access is necessary for this work.
The independent affected-crate and CLI/LSP tests listed above ran offline
and passed; no new full-workspace pass or hosted CI is claimed. The initial
C# build also encountered a sandbox/cache failure. The later offline,
dependency-free SDK build succeeded without accessing external package
sources.

The first useful compiler target is complete in the isolated local branch.
The actual Gravity repository is outside this checkout's writable scope;
no production simulation integration or machine-code/LLVM backend is claimed.
A general semantic catalog, arbitrary effects, dimensional inference and
parallel scheduling still require additional domain evidence. The closed
intrinsic contracts and dependency graph are a concrete foundation for that
work. No external publishing or new PR merge is part of this acceptance.
