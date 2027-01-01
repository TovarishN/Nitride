# Current project status

Updated December 31, 2026. The last independently verified published checkpoint is
[**0.4.0**](https://github.com/TovarishN/Nitride/releases/tag/v0.4.0).
[Release notes and verification](../releases/0.4.0.md) cover the three native platforms.
Engine milestones, background analysis, independent document scheduling and the
release-training fix were merged through [PR #43](https://github.com/TovarishN/Nitride/pull/43),
[PR #44](https://github.com/TovarishN/Nitride/pull/44),
[PR #45](https://github.com/TovarishN/Nitride/pull/45) and
[PR #46](https://github.com/TovarishN/Nitride/pull/46), all with passing hosted CI.
The [November 9 editor baseline](../benchmarks/reports/benchmark-2026-11-09-editor-responsiveness.md)
adds packaged VS Code extension-host acceptance and checked syntax/typed phase
measurements, merged in [PR #47](https://github.com/TovarishN/Nitride/pull/47)
with all hosted checks passing. Visual acceptance and painted-frame latency remain unverified.

## December 31 development checkpoint

The locally recorded main revision `dc0ea95` contains workspace version 0.5.0
and its [release preparation notes](../releases/0.5.0.md). The published 0.5.0
artifact was not independently verified in this environment. The 0.4.0 claims
above are historical. The following are already present in the recorded main:

- C# ownership moved to CSNitride; the Engine fixture supplies engine tests.
- Manifest composition, explicit workspace selection and inline rewrite provenance
  (`63bd0ad`, `cbb4e88`).
- Background projection and incremental binding/overload decision reuse
  (`9c6b214`, `74ce09c`).
- Ordered CLI execution/debugging, workbench support and FIFO recovery
  (`f258441`, `706c7cc`); macOS native hosted CI was removed in `c4489ef`.

The local `codex/nitride-improvements` branch starts from this checkpoint and was reconciled with `7bcbcb8`, which includes recovery task interning (PR #103) and guarded-token completion (PR #104).
It adds the shared program source map (`e42ecd1`), optional ordered editor
program configuration (`4e568a4`), fresh closed-configuration lifecycle checks
(`354386f`), and a [joint-limit HIR emission experiment](../../examples/joint-limits/README.md)
(`c8dd18c`). Shared joined-graph analysis and indexed symbol lookups (`ea6edbe`)
reduce eight-member typed edit p95 by 69.5–89.2% on the matched 64 KiB, 256 KiB
and 1 MiB fixtures. Exact signatures matched. The documented median-per-process
peak memory rule passes; the original strict maximum criterion has smaller
control outliers. [Performance evidence](../benchmarks/reports/benchmark-2026-12-31-typed-program.md)
and [interactive recovery](../benchmarks/reports/benchmark-2026-12-31-recovery-edits.md)
retain the raw observations. The final Rust workspace at `354386f` recorded
992 passing tests, zero failures, and three ignored. See the [December plan](../superpowers/plans/2026-12-31-nitride-improvements.md)
and [editor acceptance record](../testing/multi-file-editor.md) for precise
verification and open items. PR #105 was merged at `d9a5795` with all five hosted checks passing; publication and installed-editor acceptance remain unverified.

The local `codex/gravity-runtime-plans` branch adds explicit runtime input providers, a bounded numeric execution plan, dependency-aware cached Rust/C# execution and a direct checked C# emitter. See the [Gravity controller](../../examples/gravity-controller/README.md) and its [benchmark](../benchmarks/reports/benchmark-2026-12-31-gravity-controller.md).

The local `codex/semantic-graph` branch adds a checked numeric semantic graph, typed constraints and bounded grid search, automatic differentiation, and guarded sparse execution scheduling. See the [milestone plan](../superpowers/plans/2026-12-31-semantic-graph.md), [guide](../guides/semantic-graph.md), and [schedule benchmark](../benchmarks/reports/benchmark-2026-12-31-semantic-scheduling.md). The Gravity MotorIntent fixture passes; full simulator integration remains unverified.

The local `codex/declarative-semantics` branch adds author-certified .nsem profiles, direct capability tags, derivative eligibility and named guarded finite numeric rewrites. All seven templates have differential Rust and emitted C# evidence. See [the guide](../guides/declarative-semantics.md) and [milestones](../superpowers/plans/2026-12-31-declarative-semantics.md). The syntax is currently embedding-only, with no arbitrary equation prover or IDE support.

The runtime, semantic graph and declarative semantics branches were merged in [PR #106](https://github.com/TovarishN/Nitride/pull/106) at `2f55bbc` with all five hosted checks passing. The `codex/typed-relation-algebra` development milestone adds typed .nrel declarations, bounded relationship inference, conflict evidence and costed unary composition with static prerequisites. A generated parametric CAD fixture selects a checked angle conversion and feeds the Gravity controller; it is not a CAD kernel or full simulator integration. See the [guide](../guides/typed-relations.md) and [milestones](../superpowers/plans/2026-12-31-typed-relations.md).

The `codex/multi-input-synthesis` development milestone adds .nsynth named roles, exact finite operation admission, bounded least-cost multi-output planning, static capability prerequisites, reusable numeric evaluation and checked C# emission. The standalone Gravity fixture produces two outputs from six inputs and matches checked DSL and handwritten formulas across 4,096 Rust and 4,096 C# cases. See the [guide](../guides/multi-input-synthesis.md). Real simulator integration remains unverified.

The `codex/constraint-aware-synthesis` development milestone adds versioned .npolicy resource budgets, finite ranges and same-type tolerance constraints, uniform-cost search retaining distinct producers, sampled feasibility and guarded Rust/C# execution. The standalone Gravity fixture selects full PD or an explicitly approximate spring-only strategy under differing policies. See the [guide](../guides/constraint-aware-synthesis.md); resource estimates are not measurements and no real simulator integration or continuous-domain proof is claimed.

The `codex/semantic-optimizer` development milestone adds conservative finite interval proofs, automatic domain-pruned and range-specialized output-only plans, liveness-based scratch registers, static Pareto selection, workload-local timing calibration and guarded Rust/C# fallback. The standalone Gravity fixture derives a 4-operation variant from an 8-operation checked plan and preserves fallback failures. See the [guide](../guides/semantic-optimizer.md). This is not a live simulator or portable performance guarantee.

The `codex/unified-semantic-pipeline` development milestone directly lowers selected policy-certified typed DAGs into the semantic optimizer, reports finite/range/tolerance domain certificates, selects equivalent variants and emits guarded Rust/C# execution with private constraint roots and original failure provenance. The standalone Gravity strict/fast/wide fixtures verify end-to-end parity and both in-domain and fallback guard enforcement. See the [guide](../guides/unified-semantic-pipeline.md). Strategy search and optimization remain staged, not a joint global optimized search.

The `codex/proof-driven-search` development milestone adds incremental whole-domain proof admission and joint bounded optimized-core ranking, including hard direct-core metric limits and distinct no-certified-plan, no-optimized-plan and exhaustion evidence. Standalone Gravity selects a certified alternative missed by sample-only selection and separately ranks by optimized core rather than declared cost. See the [guide](../guides/proof-driven-search.md). Real simulator integration remains unverified.

The `codex/correlation-aware-proofs` development milestone augments interval proofs with bounded sparse affine enclosures, enabling correlation-aware tolerances in certified search and exact min/max operand selection in the optimizer. The standalone Gravity fixture certifies an otherwise unproven torque difference and derives a four-operation direct core from eight operations. See the [guide](../guides/correlation-aware-proofs.md). Measured simulator speedup and real controller validation remain unverified.

The `codex/adaptive-certified-domains` development milestone adds bounded deterministic domain partitioning, proof-only regional joint compilation and complete-coverage Rust/C# dispatch. The standalone Gravity fixture certifies two different strategies over disjoint target ranges where no single strategy covers the root. See the [guide](../guides/adaptive-certified-domains.md); strategy continuity and real controller validation are not claimed.

The `codex/certified-region-transitions` development milestone adds paired adjacent-face proofs and opt-in stateful accepted-sequence guards for certified partitions. The standalone Gravity fixture rejects the earlier discontinuous switch and certifies a deliberately constructed torque-magnitude alternative; Rust and emitted C# verify switched sequences and rejection atomicity. See the [guide](../guides/certified-region-transitions.md). Real controller stability and hysteresis are not claimed.

The `codex/joint-transition-synthesis` development milestone adds bounded joint optimization of midpoint partition trees, regional strategies and adjacent-face compatibility with a structural objective and independent final transition certification. Standalone Gravity selects a compatible reflected alternative where independently optimal choices fail; Rust and C# verify the switched sequence. See the [guide](../guides/joint-transition-synthesis.md). An optional workload objective additionally ranks weighted core visits, dispatch depth, observed switches and worst-case structural cost without relaxing any proofs. Caller-supplied [target cost profiles](../guides/target-aware-synthesis.md) distinguish intrinsics, logical traffic, checks and scratch slots in the same certified search. The [semantic execution-plan layer](../guides/semantic-execution-plan.md) adds explicit versioned dependencies and an opt-in guarded incremental Rust runtime with rejection rollback. The [execution schedule selector](../guides/execution-schedule-synthesis.md) now chooses mixed sequential/incremental regional runtimes using guarded workload replay and bounded optimization under a modeled value-buffer payload cap. The opt-in [native parallel backend](../guides/parallel-execution.md) executes dependency layers with bounded scoped threads and deterministic original-order error identity; the schedule selector can rank it as a third mode. The separate [guarded independent-instance batch backend](../guides/batched-execution.md) groups regions/candidates and chooses scalar SoA or native two-lane SIMD by caller prices. It does not batch stateful transition sequences. The opt-in [computational fusion layer](../guides/computational-fusion.md) shares exactly identical operations between independently certified policies on an explicit shared input ABI and preserves separate guards, fallback and failure identity. Gravity demonstrates 50% fewer intrinsic evaluations for a paired torque/telemetry workload without fallback. The [global execution planner](../guides/global-execution-planning.md) profiles singleton sequential/incremental/parallel/scalar-batch/SIMD candidates and fused policy subsets, then chooses a disjoint schedule under a shared modeled value-buffer cap. Gravity selects a fused + incremental hybrid with 64.1% lower modeled score and 24,576 bitwise-matched results. Batch/incremental/parallel/fused C# emission is not implemented. Arbitrary cut positions, measured latency, physical controller validity are not claimed.

The remaining sections describe historical milestones; their publication and
local-branch statements apply to their original dated checkpoints.

## Language-author workflow

[PR #53](https://github.com/TovarishN/Nitride/pull/53) merged the versioned lexical
library, standalone starter projects and bounded project fixes, with all platform
checks passing. [Authoring documentation](../guides/authoring.md) and
[packaged acceptance](../testing/authoring-acceptance.md) describe the delivered scope.
[PR #54](https://github.com/TovarishN/Nitride/pull/54) merged native [`.ntest` suites](../guides/language-testing.md),
phase/diagnostic/value assertions, generated starter tests and VS Code Testing
using frozen inputs and separate cancellable native workers. The published
engine release remains 0.4.0. [Packaged API acceptance](../testing/language-testing-acceptance.md)
records the tested workflow and its focus/visual limitations.

## Hosted macOS CI investigation

The two reported macOS cancellations after PRs #52 and #53 were hosted-runner
acquisition failures before checkout, confirmed by GitHub annotations. The later
`f240c666` main checkpoint passed all jobs, including macOS. [Retained evidence](../testing/macos-runner-capacity.md)
records timings, annotations and the distinction from subsequent local branch work.
No runner, timeout or concurrency settings were changed for that finding.

## Unreleased Rust embedding

The development tree adds a [`nitride` facade](../guides/embedding.md), optional Cargo
build-script support, and a [standalone calculator](../../examples/embedded-calculator/)
that owns its grammar and catalog. Default runtime dependencies are limited to
`nitride-core`; preparation and code generation stay in build dependencies.
Parse/check/preflight/execute errors retain diagnostics and invocation traces,
and whole-program preflight precedes host effects. The guide documents the
`0.x` source compatibility contract and generated-code version boundaries.
The facade is not part of the published 0.4.0 checkpoint and has not been
published to crates.io. Local macOS checks and an external copied-consumer
acceptance exercise the recipe; hosted cross-platform validation remains pending.

## Local robustness and maintenance checkpoint

The [improvement tracker](improvement-tracker.md) records the original eight
suggestions, their implementation commits, retained verification and remaining
scope. This work is committed locally on `codex/parser-structure-and-docs` and
has not been merged or released.

The shared parser is split into responsibility-based modules. A differential
[incremental fuzz target](../../fuzz/README.md) checks edits against full parsing
and retained readers; ordinary CI replays its sixteen seeds. A bounded local
ASan campaign passed, with longer campaigns and other platforms still open.
The [panic audit](../testing/panic-audit.md) fixed unbounded interface-example
traversals, and [direct host-crate tests](../testing/host-bindings.md) exposed and
fixed protocol, value-shape, component-type and binding-name failures. This is
focused hardening; internal invariant panics and other audit scope remain.

Documentation now has a [topic index](../README.md), architecture guide,
changelog and [historical archive](../archive/README.md). Raw reports retain their
original bytes and CI checks their manifests. Fresh benchmark output defaults
to target/reports/. Evidence remains in the repository, so clone size is
unchanged. The tracker distinguishes historical test results from later
documentation-only validation.

## Implemented in merged development

- Owned runtime syntax snapshots retain language tables safely through edits,
  concurrent readers and reloads. The final reader releases its snapshot slot.
  The core remains dependency-free; codegen uses `self_cell` for the owner/session.
- The LSP accepts ordered UTF-16 ranged edits transactionally, rejects stale
  versions and reuses recovering syntax snapshots for workspace programs.
  Typed editor snapshots can retain stable declaration and scope identities,
  reuse unchanged name resolutions and recheck only overload decisions whose
  inputs differ. Structural checks, HIR construction, navigation indexes and
  hints still run across the document. Frontend authoring files retain full
  analysis. See [incremental editor semantics](architecture.md#incremental-editor-semantics).
  [Background analysis and scheduling](../editor/lsp-scheduling.md) use one worker in
  positive-debounce mode, retain fresh request barriers, support cancellation
  of waiting requests and reject obsolete results by document/workspace
  generation. Independent quiet periods keep edits in one ordinary document
  from postponing another; target requests expedite only their file. Shared
  language reloads and global freshness barriers remain explicit.
- Projects can select [trivia policies](../guides/trivia.md). Strict JSON accepts only its
  four whitespace characters and no comments outside tokens. Generated and
  runtime parsers pass the pinned JSONTestSuite acceptance/rejection corpus.
- [Calendar](../../languages/calendar/README.md) provides a complete planning
  workflow, duration scaling/negation, weeks and fortnights, with Rust, process
  and component execution. Existing host interface contracts are unchanged.
- A retained dependency-index storage change uses smaller records with a
  lossless wide fallback. Paired benchmarks document the savings and costs.
- Snapshot materialization avoids per-node temporary child vectors and repeated
  chunk-directory searches through a local borrowed reader. Follow-up matched
  editor benchmarks record the allocation and update-time improvements.

## Measured projection improvements

[PR #48](https://github.com/TovarishN/Nitride/pull/48) merged with all hosted checks
passing. Its direct snapshot-to-editor projection avoids temporary full-tree
export for eligible syntax-only workspace languages while preserving the dense
editor tree. [Matched measurements](../benchmarks/reports/benchmark-2026-11-09-editor-projection.md)
reduced cached valid 4 MiB C# analysis from 38.5 to 31.4 ms (18.6%, five pairs).

[PR #49](https://github.com/TovarishN/Nitride/pull/49) merged with all hosted
checks passing. Its [record-reuse follow-up](../benchmarks/reports/benchmark-2026-11-09-projection-walk.md) retains
node records within each walk and completes leaves inline while preserving
logical budgets. Large-valid medians improve by 5.2% and 9.4% in two rounds;
nine of ten pairs improve, with all samples retained. Smaller-case evidence is
exploratory. The final editor tree is still dense.

## Merged cancellation milestone

[PR #50](https://github.com/TovarishN/Nitride/pull/50) merged with all hosted checks
passing. [Cooperative cancellation](../benchmarks/reports/benchmark-2026-11-09-cancellation.md) adds opt-in
batched polling through parsing, recovery and spill threads. Obsolete LSP jobs
stop at checkpoints without publishing partial snapshots or cancellation
problems; cancelling a waiting request still preserves diagnostic work.
Semantic/host calls and bulk maintenance remain explicit interruption limits.
The [polling follow-up](../benchmarks/reports/benchmark-2026-11-09-polling.md) specializes traversal
by scope. The subsequent [active-polling layout change](../benchmarks/reports/benchmark-2026-11-09-active-polling.md)
improves active cached analysis by 2.5% and fresh analysis by 5.9% against that
build. Unscoped fresh analysis also improves 4.2%, with a 5.2% unscoped cached
regression in the measured round. Final local cancellation trials return in
0.07–0.64 ms; a direct pre-cancellation comparison shows 5.1% cached / 0.3% fresh
active-scope overhead. Further work should address cached-analysis cost while
preserving cancellation responsiveness. This milestone ships in 0.4.0.

## Packaged release acceptance

The [0.4.0 acceptance checkpoint](../releases/0.4.0-editor-acceptance.md) passes actual editor
typing, recovery, multi-document fairness, rapid-edit freshness and grammar reload
in disposable VS Code sessions. Full-language coverage includes a 4 MiB C# source.
Ordinary diagnostic observations are around 44–48 ms; large-file edit/feature
checks are 235–465 ms. Native PGO packaging and extracted Calendar process smoke
checks pass locally. The three-platform PGO rehearsal and release promotion both
passed; all 13 published files match the verified artifacts. The exact CI-built
macOS package also passes both desktop sessions and Calendar process checks.
Manual visual and Windows/Linux GUI acceptance remain unverified.

## Evidence

The [November 7 measurement report](../benchmarks/reports/benchmark-2026-11-07.md) separates the initial
44-case checkpoint, paired storage experiments and end-to-end editor analysis.
The [November 8 materialization follow-up](../benchmarks/reports/benchmark-2026-11-08-materialization.md)
records the next editor optimization and its fresh verification.
The [local arena-reader follow-up](../benchmarks/reports/benchmark-2026-11-08-arena-reader.md) measures
the subsequent reduction in chunk lookup costs against that optimized baseline.
Historical [C#](../benchmarks/compiler/compiler-assessment-2026-10-30.md) and
[JSON](../benchmarks/json/json-comparison.md) comparisons retain their original dates and limits.

The approved [design](../superpowers/specs/2026-11-07-engine-next-milestones-design.md)
and [implementation plan](../superpowers/plans/2026-11-07-engine-next-milestones.md)
record scope, compatibility constraints and acceptance gates. The old
[progress ledger](../archive/initial/progress.md) describes the initial stages, rather than the
current feature set.

## Boundaries and subsequent directions

Nitride's goal is to advance as an independent language engine. Nitrogen is a
source of ideas and optional comparisons; compatibility is a nice-to-have, not
a roadmap goal or completeness requirement. Existing reference fixtures remain
useful regression evidence without defining which features Nitride must adopt.

The C# parser, its tests and its benchmarks live in [CSNitride](https://github.com/TovarishN/CSNitride),
which supplies C#'s scans and preprocessing to this engine. C# results recorded
here were measured before that move. Reproducing DateCalc or arbitrary C# semantic
helpers is not a target; embedded targets and no_std are outside the current scope. Distributed native binaries omit the component runtime;
process-only Calendar is the native deployment example.

Direct snapshot projection is the first measured step for syntax-only workspace
documents; fully snapshot-native feature queries and retained projections remain
possible follow-ups because dense editor arrays still rebuild after each edit. Typed indexing,
cold multi-language preparation and narrower reload invalidation remain separate follow-ups. Larger language
coverage and automatic bindings from non-component metadata are separate
projects. Packaged extension-host checks, manual visual acceptance and hosted cross-platform
validation remain distinct evidence.
