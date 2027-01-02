# Changelog

Release dates use Europe/Tallinn. Entries summarize the linked published release
notes; the **Unreleased** section distinguishes merged development from local
feature-branch changes. Performance and acceptance claims retain the scope of
their linked reports.

## Unreleased

- `nitride --help` lists every command; unreadable sources name their path.
- Add the MIT license text at the repository root.
- Generate typed views of syntax trees: a Rust type for each syntax rule and a
  method for each field, so a grammar change is a compile error in the code that
  reads it. Off by default. [Guide](docs/guides/embedding.md#typed-syntax-views).

### Global execution planning experiment

- Profile guarded singleton sequential, incremental, parallel, scalar-batch and SIMD engines plus fused policy subsets, choosing a disjoint architecture with bounded exact-cover search under a shared value-buffer budget. Gravity selects fusion plus incremental execution with a 64.1% lower modeled score and verifies 24,576 bitwise results. [Guide](docs/guides/global-execution-planning.md).

### Guarded computational fusion experiment

- Intern exact pure numeric operations across independently certified policy graphs on explicitly mapped inputs. Preserve each member’s output ABI, domain fallback, constraint checks and original failure identity. Gravity verifies 8,192 bitwise output pairs with 50% fewer intrinsic evaluations. [Guide](docs/guides/computational-fusion.md).

### Guarded independent-instance batch execution experiment

- Pack same-candidate computations into structure-of-arrays groups, compare ordered lowered structures by exact constants, and execute portable scalar or runtime-detected native two-lane SIMD kernels with one error/result per row. Policy and partition wrappers preserve original guard checks; Gravity verifies 8,192 independent rows. [Guide](docs/guides/batched-execution.md).

### Bounded native parallel execution experiment

- Execute true dependency layers with bounded scoped workers and disjoint result storage, preserving binary64 output bits and original numeric error identity. Opt in to a third per-region execution mode with span, launch and barrier costs and explicit mutable-buffer payload accounting. [Guide](docs/guides/parallel-execution.md).

### Certified execution schedule synthesis experiment

- Replay accepted workloads with ordinary and incremental guarded engines and select mixed per-region schedules under an explicit mutable-buffer payload constraint. Rank intrinsic-specific costs, change scans and payload prices with bounded global search. Gravity selects a sequential/incremental hybrid and verifies bitwise parity and rollback. [Guide](docs/guides/execution-schedule-synthesis.md).

### Semantic execution plans experiment

- Decode lowered register reuse into immutable result dependencies, levels and lifetimes. Add guarded incremental Rust evaluation with bitwise change propagation and transactional per-region caches. Gravity avoids 4,411 intrinsic evaluations across 8,192 bitwise-matched calls. [Guide](docs/guides/semantic-execution-plan.md).

### Target-aware certified synthesis experiment

- Rank all eligible scalar core variants and certified strategy DAGs by caller-priced intrinsic, logical read/write, check and peak scratch costs, optionally combined with workload-aware joint partition and transition search. Add native advisory calibration and Gravity target-plan parity. [Guide](docs/guides/target-aware-synthesis.md).

### Workload-aware joint synthesis experiment

- Rank certified partition/strategy assignments by integer visit-weighted core and dispatch cost, observed region switches, structural worst-case cost and split penalty. Full certification and fail-closed budgets remain unchanged. Gravity independently accounts for the workload-selected sequence. [Guide](docs/guides/joint-transition-synthesis.md#workload-aware-objective).

### Joint strategy and transition synthesis experiment

- Enumerate bounded midpoint-axis trees and all eligible ordered regional strategies, pruning incompatible adjacent-face assignments and strictly worse structural scores. Independently certify the selected optimum and withhold the executable on interrupted search. Gravity selects a compatible higher-cost alternative missed by independent optimization. [Guide](docs/guides/joint-transition-synthesis.md).

### Certified region transitions experiment

- Prove adjacent-face rounded output differences across selected regional DAGs with shared symbolic facts. Opt-in stateful Rust/C# wrappers enforce adjacency, minimum accepted-call dwell, and per-output step bounds, with no state or output publication on rejection. Gravity rejects a discontinuous partition and verifies a compatible torque-magnitude fixture through 128 switches. [Guide](docs/guides/certified-region-transitions.md).

### Adaptive certified domains experiment

- Bounded proof-only regional joint compilation subdivides a failed domain into disjoint binary64 boxes, retains per-cell proof/ranking evidence, and emits guarded Rust and C# dispatch only when the complete root is certified. Outside-root inputs are explicitly rejected. Gravity verifies two distinct region strategies where no single strategy is certifiable. [Guide](docs/guides/adaptive-certified-domains.md).

### Correlation-aware semantic proof experiment

- Bounded sparse affine facts preserve shared finite value dependencies with conservative binary64 roundoff. Shared strategy admission and certificates prove more tolerances, while correlated min/max specialization retains exact signed-zero tie behavior. Gravity validates a correlated torque tolerance and relative clamp with Rust/checked DSL/emitted C# parity. [Guide](docs/guides/correlation-aware-proofs.md).

### Proof-driven strategy search experiment

- Incrementally certify immutable strategy prefixes, continue beyond an unproven sample winner, accept proof-only requests, and distinguish proof rejection from search exhaustion. Joint search ranks certified ordered goal prefixes by optimized structural core counts under optional hard preferred-core limits, with no provisional winner on exhaustion. Gravity passes standalone Rust/DSL/C# differential verification. [Guide](docs/guides/proof-driven-search.md).

### Unified semantic pipeline experiment

- Directly lower selected .nsynth/.npolicy strategies into the shared optimizer, retaining hidden constraint roots, capability witnesses and rule/source identities. A single compile API distinguishes search exhaustion, no plan and unproven selected strategies; guarded Rust and C# dispatch enforce the same policy before publishing public outputs. Gravity verifies strict/fast/wider-domain behavior end-to-end. [Guide](docs/guides/unified-semantic-pipeline.md).

### Domain-certified semantic optimization experiment

- Conservative finite binary64 interval proofs enable output-only dead computation elimination and exact range-selected min/max branches. Generated alternatives use live scratch registers, Pareto/weighted selection, workload-local empirical calibration and checked domain dispatch with general fallback. Gravity differential fixtures verify output bits and original failure identity. [Guide](docs/guides/semantic-optimizer.md).

### Constraint-aware synthesis experiment

- Versioned .npolicy declarations specify additive resource estimates and budgets, finite role ranges, and same-type absolute tolerances. The planner preserves alternative producer histories, distinguishes bounded exhaustion from infeasibility for supplied samples, and emits guarded Rust/C# execution. Standalone Gravity strategy selection differentiates full PD and explicitly approximate spring-only plans. [Guide](docs/guides/constraint-aware-synthesis.md).

### Multi-input typed synthesis experiment

- Versioned .nsynth declarations specify named typed roles and certified operation mappings. A bounded deterministic search selects joint least-cost multi-output programs with shared intermediates, explicit static prerequisites and distinct exhaustion results. Reusable finite evaluation and checked C# emission pass the standalone Gravity controller differential fixture. [Guide](docs/guides/multi-input-synthesis.md).

### Typed relation algebra experiment

- Catalog-grounded .nrel declarations connect typed concepts and operations with explicit capabilities. Bounded proof queries, conflict diagnostics and costed unary composition preserve typed endpoints, prerequisites and source evidence. A cross-catalog parametric design angle fixture drives the Gravity controller through a selected conversion chain. [Guide](docs/guides/typed-relations.md).

### Declarative semantics experiment

- Versioned .nsem semantic profiles bind exact catalog signatures to admitted numeric intrinsics, domain capability tags and derivative eligibility. Named guarded transformations preserve finite-f64 bits, trace, nominal types and failure order. Seven proof templates reduced the fixture from 12 to 5 computation slots; 4,096 Rust and 4,096 emitted C# differential cases passed. [Guide](docs/guides/declarative-semantics.md).

### Semantic engineering experiment

- Checked numeric semantic graph retains original operations, nominal types, dependencies and provenance. Typed constraint composition, bounded grid optimization and forward-mode differentiation operate over it. Explicit sparse scheduling preserves trace/failure semantics; local synthetic graph benchmark shows a 25.68x sparse-update speedup, not a simulator speedup. [Guide](docs/guides/semantic-graph.md).
- Opt-in generated controller adapter compiles against Gravity MotorIntent and passes a standalone physics fixture; full simulator integration is not yet verified.

### Gravity controller experiment

- Explicit `host input` catalog values require an embedding provider. Pure numeric min/max handlers have defined tie behavior.
- Experimental typed numeric plans support finite inputs, dependency-aware caching, constant folding, common-subexpression reuse, trace origins and checked C# emission. [Gravity controller](examples/gravity-controller/README.md).
- Grouped rename verifies all proposed edits against a fresh program check. Grouped value hints compute on demand for closed pure builtin expressions; missing runtime inputs never produce guessed hints.
- A joined incremental snapshot experiment matched fresh results but missed the latency target; the default flat check remains. [Evidence](docs/benchmarks/reports/benchmark-2026-12-31-joined-snapshots.md).

### December 31 improvements (merged in PR #105, not released)

- Ordered typed programs use optional `nitride.program.json` in editor
  workspaces, with shared CLI source mapping, dependency-aware diagnostics,
  cross-file definition/references, hover and completion. Grouped rename and
  runtime hints were initially withheld. [Editor verification](docs/testing/multi-file-editor.md).
- Typed program members share a checked joined revision, with indexed symbol
  lookup and fresh local syntax. The matched eight-member workloads improve
  edit p95 by 69.5–89.2%; memory aggregation limits and outliers are recorded
  in the [benchmark report](docs/benchmarks/reports/benchmark-2026-12-31-typed-program.md).
- Recovery edit sequences retain later declarations and match a fresh check,
  including completion and repair spans. [Verification](docs/benchmarks/reports/benchmark-2026-12-31-recovery-edits.md).
- A small [joint-limit language](examples/joint-limits/README.md) demonstrates
  checked HIR emission to an independent evaluator; its format is example-local.
- Main baseline is `dc0ea95` (workspace version 0.5.0). See the
  [December plan](docs/superpowers/plans/2026-12-31-nitride-improvements.md) for
  performance work and open acceptance gates.

## [0.5.0](https://github.com/TovarishN/Nitride/releases/tag/v0.5.0) — 2026-12-20

[Release notes](docs/releases/0.5.0.md) ·
[Changes since 0.4.0](https://github.com/TovarishN/Nitride/compare/v0.4.0...v0.5.0).

### Authoring and testing

- Versioned lexical libraries, standalone language starters and bounded authoring
  fixes. [PR #53](https://github.com/TovarishN/Nitride/pull/53), [authoring guide](docs/guides/authoring.md).
- Native `.ntest` suites with phase/diagnostic/value assertions, generated starter
  tests and VS Code Testing backed by cancellable native workers.
  [PR #54](https://github.com/TovarishN/Nitride/pull/54), [testing guide](docs/guides/language-testing.md).

### Engine, editor and embedding

**Breaking: C# moved to [CSNitride](https://github.com/TovarishN/CSNitride).** Nitride no longer
contains a C# parser.

- `languages/csharp`, `languages/csharp4`, the `--parse-csharp4` command and the
  `csharp4` profile of `--recover-batch` and `nitride-profile` are gone. Use
  `csnitride parse <version> <file>`.
- A grammar can name scans, boundaries and preprocessing policies of the program
  that loads it. Nitride has none of its own: the `trivia csharpN;` policies and
  the `CSNitrogen.Syntax.*` finders are CSNitride's. Pass a `Natives` table to the
  new `_in` functions. [Functions from your own program](docs/guides/outside-functions.md).
- Rust API. Gone: `nitride_cli::csharp4`, `preprocess::csharp`,
  `boundary::{finder, names, scan_finder, scan_finder_path, scan_names}` and its
  `csharp_*` functions and `CSHARP_*` names, `nitride_lsp::registry::EMPTY_CATALOG`.
  `TriviaPolicy::CSharp` is now `Preprocessed`, and `TriviaPolicy::{named, NAMES}`
  moved to the table. `Remembered` is a struct, made with `Remembered::new`;
  `Expr::Bounded` holds its function in `find`; `ServeOptions` has the fields
  `natives` and `builtins`.
- A language server can be built with its languages inside it
  (`nitride_lsp::ServeOptions::builtins`). Clients can turn its formatting off
  with the `formatting` initialization option.
- `nitride extension` writes VS Code and Zed extensions for a language.
  [Guide](docs/guides/extensions.md).
- The engine's own tests and benchmarks use a small test language,
  `crates/nitride-engine-fixture`, in place of C#.

The C# entries below describe work done before the move.

The [improvement tracker](docs/project/improvement-tracker.md) maps this work to
the original review suggestions and records remaining scope.

- Scoped parse context is carried by the parsers at parse time instead of being
  specialized into per-context rule copies, which multiplied with independent
  flags past the rule limit (CSharp9+). Rules record the flags they read; memo,
  facts, recovery probes and incremental reuse key on them. Nitrogen's shared
  context choices keep each arm's final operand. [Scoped parse context](docs/guides/scoped-parse-context.md).
- C# profiles re-vendored from CSNitrogen `d6e93ce`, adding CSharp15 and
  CSharp3NoQueries. Each profile project names its preprocessing policy
  (`trivia csharpN;`). With the C# 9 `default` constraint, generic types in
  logical patterns, conditionals after pattern types and single-pass type
  bodies, CSharp15 parses all 3,391 UTF-8 files of Roslyn's `src/Compilers`;
  flat parse time there drops from 212.9 s to 116.0 s.
- Nitrogen's lexical blocks: `lexical { fragment … inline syntax … match … }`
  rule bodies with counted delimiter runs (`capture`, `run`), `text` leaves,
  `spaced` and `parse` elements, and `bounded` groups whose end a built-in
  `boundary` finder decides (CSNitrogen's `InterpolatedStringBoundary.FindHoleEnd`,
  ported). CSharp11–CSharp15 now load, with C# 11 raw and raw interpolated string
  literals. [Lexical blocks](docs/guides/lexical-blocks.md).
- Error recovery repairs through a positive lookahead that checks a whole
  construct ahead, such as CSharp12+ class bodies: when the construct begins,
  recovery may assume the lookahead, provided the rule then repairs something
  inside it. One damaged member no longer closes the enclosing namespace and
  skips every later declaration; on Roslyn's compiler sources, recovery of the
  40 files CSharp15 rejects drops from 115 s to 11 s.
- C# preprocessing, ported from CSNitrogen's `ConditionalPreprocessor`: a
  `trivia csharpN;` project masks directive lines and inactive `#if` sections
  to spaces before parsing, so offsets stay those of the authored text. Callers
  pass conditional symbols per parse (`ParseOptions`/`RecoveryOptions::conditional_symbols`).
  Preprocessing errors fail a strict parse and are diagnostics in recovery;
  snapshot edits re-preprocess the edited text. `#line` mapping and `#pragma`
  warnings are not ported. On Roslyn's compiler sources the masked lines match
  Roslyn's own directive and disabled-text trivia in every UTF-8 file.
- Every CSNitrogen C# profile (CSharp1–CSharp15, CSharp7_1–CSharp7_3, CSharp1Safe,
  CSharp3NoQueries) as a workspace language, vendored with provenance;
  separated lists admit any delimiter, and observed trees keep rules that test parse
  context, as Nitrogen does. [C# profiles](https://github.com/TovarishN/CSNitride/blob/main/languages/csharp/README.md).
- Tied extensible alternatives no longer fail the parse: as in Nitrogen, they are
  kept under an Ambiguous node with one `ambiguity` error diagnostic each, which
  semantics do not admit. C# 6+ `nameof(x)` now parses. [C# profiles](https://github.com/TovarishN/CSNitride/blob/main/languages/csharp/README.md#ambiguous-nameof).
- Standalone `nitride` Rust facade, optional Cargo build helper, owned calculator
  example and documented source compatibility contract. [Embedding guide](docs/guides/embedding.md).
- Shared-parser module split, documentation index/architecture guide and a bounded
  incremental fuzz target with replayable seeds. [Architecture](docs/project/architecture.md), [fuzzing](fuzz/README.md).
- Bounded catalog examples and iterative conformance evaluation, with depth/work
  checks before host effects. [Panic audit](docs/testing/panic-audit.md).
- Direct process/component crate tests, strict JSON-RPC envelopes and outgoing
  value shapes, component type checks and shared WIT-name normalization.
  [Host-binding coverage](docs/testing/host-bindings.md).
- Archived stage 2–45 evidence with byte-preserved raw reports, a path/hash
  manifest, repaired repository links and separate generated-report defaults.
  [Archive guide](docs/archive/stages/README.md).
- Organized the remaining root documentation into topic directories, preserving
  raw report bytes and routing fresh compiler reports to generated output.
  [Documentation index](docs/README.md), [migration map](docs/archive/layout-manifest.json).
- Investigated the reported macOS CI cancellations: GitHub runner-acquisition
  failures, followed by a passing `main` checkpoint. [CI evidence](docs/testing/macos-runner-capacity.md).
- Lower per-rule cost in the shared parser: a boxed child-buffer pool, cold-parse
  fast paths, first-token rejection at rule entry and pass-through rule bodies run
  in place at generated references. Cold CSharp4 parses run 14–15% faster on valid
  input and 3–12% faster in recovery, with identical trees and diagnostics. [Results and limits](docs/benchmarks/parser/kept-path-2026-11-12.md).
- Recognition facts for the outer four list levels only, and memoized Pratt
  results that record their own depth: a valid input could otherwise fail the
  frame limit on replay. 11% less retained memory, a 14% lower parse peak and
  faster large-file edits, with identical trees and diagnostics.
  [Results and limits](docs/benchmarks/parser/fact-levels-2026-11-12.md).
- An opt-in decision census (`census` feature, `nitride-profile --census`) and the
  fast strict path milestone-0 result: most C# decisions run at most one
  alternative under today's lookahead, but a few declaration-level decisions waste
  too much, so milestone 1 waits for a design decision. [Census and verdict](docs/benchmarks/parser/decision-census-2026-11-12.md).
- Every Pratt point is memoized, so declaration alternatives that share modifiers
  and type references replay them: recovery on truncated C# input is about 17%
  faster and valid parses 1–3%, with identical trees. The census also measures
  work wasted in failed attempts. [Results and limits](docs/benchmarks/parser/pratt-memo-2026-11-12.md).

## [0.4.0](https://github.com/TovarishN/Nitride/releases/tag/v0.4.0) — 2026-11-09

- Owned editable runtime syntax snapshots and transactional UTF-16 ranged edits.
- LSP background analysis, independent document scheduling and cooperative
  parser/recovery cancellation.
- Direct snapshot projection and arena reuse with dated editor measurements.
- Configurable trivia, strict JSON admission and Calendar planning/duration workflows.
- Stable-revision LSP PGO training and verified native packaging for Linux x64,
  Windows x64 and macOS arm64. Distributed binaries omit the component runtime.

[Release verification and limitations](docs/releases/0.4.0.md) ·
[Changes since 0.3.0](https://github.com/TovarishN/Nitride/compare/v0.3.0...v0.4.0).

## [0.3.0](https://github.com/TovarishN/Nitride/releases/tag/v0.3.0) — 2026-11-07

- Structural equality for repeated check captures and `NGR0146` diagnostics for
  unsupported token captures.
- Descendant captures over plain syntax categories.

[Changes since 0.2.1](https://github.com/TovarishN/Nitride/compare/v0.2.1...v0.3.0).

## [0.2.1](https://github.com/TovarishN/Nitride/releases/tag/v0.2.1) — 2026-11-07

- Report independent grammar errors together instead of stopping at the first.
- Reduce recovery cache churn, repeated source lookup and small-file setup costs.
- Improve recovery coverage accounting, step accounting and keyword search.

[Changes since 0.2.0](https://github.com/TovarishN/Nitride/compare/v0.2.0...v0.2.1).

## [0.2.0](https://github.com/TovarishN/Nitride/releases/tag/v0.2.0) — 2026-11-03

- Optional ASCII run batching and AVX2 scanning, with CPU-targeting and PGO audits.
- Native release/version synchronization and a component-free VS Code server build.
- `.nproj` highlighting/error repairs and on-demand component-backed inlay hints.
- Named patterns, descendant search, inside/parent context and scoped parse context.
- Full-parse storage/setup improvements with paired measurements.

[Changes since 0.1.0](https://github.com/TovarishN/Nitride/compare/v0.1.0...v0.2.0).

## [0.1.0](https://github.com/TovarishN/Nitride/releases/tag/v0.1.0) — 2026-10-30

- Initial native CLI and VS Code packages with optimized release builds.
- Typed built-in/user-defined operations, declarative templates, quote rewrites,
  syntax helpers, built-in values and checked text literals.
- Native self-hosted grammar preparation, CSharp4 syntax admission and recovery.
- LSP diagnostics, navigation, editing help and palette coloring.
- `.ncatalog` and `.nproj` authoring, rule-local checks, typed interface contracts,
  process/component bindings and explicit effects.

[Initial release history](https://github.com/TovarishN/Nitride/commits/v0.1.0).
