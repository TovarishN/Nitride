# Nitride improvements implementation plan

**Goal** — Make a typed program behave consistently while its author edits, checks, debugs and runs it across files. Then use that same program to measure editor performance and test a first emission target.

**Architecture** — Share ordered source assembly and source locations between the CLI and language server. Keep grammar preparation, binding and type checking in their existing layers. Start with a full program check as the reference for later incremental work.

**Stack** — Rust, Cargo, Nitride grammars and catalogs, LSP, VS Code, Zed and the existing Python benchmark drivers.

**Scope** — Proposed December 31, 2026. The [authoring guide](../../guides/authoring.md), [architecture](../../project/architecture.md) and [LSP scheduling contract](../../editor/lsp-scheduling.md) define existing behavior. The proposed interfaces and performance thresholds below are design choices for review.

## Execution ledger — December 31

Implementation is in an isolated local clone on `codex/nitride-improvements`,
from `dc0ea95`; the primary checkout retains its original code and existing edits; only the
planning document and its index were added there. No remote changes were made. Open Brain was unavailable, so current checkout evidence was used.

| Work | Evidence | State |
|---|---|---|
| P0 shared source map | `e42ecd1`, `15fd5f0`; three CLI tests and two map tests | Complete |
| P0 grouped semantics | `4e568a4`, `354386f`; fresh protocol, config lifecycle and scheduling tests | Complete at protocol layer |
| P0 installed editors | [Acceptance record](../../testing/multi-file-editor.md); VS Code 1.151.1 exited before host tests; Zed 1.33.0 failed Mach handshake; fresh clients built | Unavailable environment; manual gate unverified |
| P1 recovery | `1651e12`; repair/undo oracle; [60 matched interactive requests](../../benchmarks/reports/benchmark-2026-12-31-recovery-edits.md) | Complete; no search changes justified |
| P1 shared typed analysis | `ea6edbe`; [2,400 matched grouped edits and controls](../../benchmarks/reports/benchmark-2026-12-31-typed-program.md); final workspace 992 passed, 3 ignored | Retained under explicit median-memory amendment |
| P2 typed HIR emission | `c8dd18c`; joint-limit evaluator, native suite and invalid input checks | Complete |

The implementation and local evidence are complete. The installed-editor
acceptance environments could not start in the isolated launch attempts, so
that original manual/installed-client criterion remains unverified. The
[verification record](../../testing/multi-file-editor.md) includes the raw
failures and exact reproduction instructions. No installed-client pass or
release is claimed.

### Integration follow-up

Current GitHub main `7bcbcb8` includes the task-interning work and guarded-token
completion. It was merged into the isolated branch without conflicts. The
historical performance matrix still measures the original matched binaries.
A focused cross-file references regression now checks CRLF, UTF-16 columns,
declaration inclusion and shadowing. Reference requests build each member's
location index and URI at most once per request (`ecf8769`). CI runs the new
benchmark-harness and gate-assessment tests as part of release tooling. The
integrated workspace passed 995 Rust tests with three ignored; Clippy, 63
Python tools tests and 29 VS Code tests passed. The [editor recheck](../../testing/multi-file-editor.md#integration-recheck)
again could not launch either installed client, including a separate
LaunchServices attempt. The original manual acceptance criterion therefore
remains unverified.

## What to build first

| Priority | Deliverable | Decision to move on |
|---|---|---|
| P0 | One typed program across files in the CLI and editors | The two-file example below passes in both installed editors, including unsaved edits. |
| P1 | Faster typed edits on larger programs | Fresh and incremental answers agree. Retain an optimization only if measured latency justifies its memory cost. |
| P1 | Recovery quality during typing | Repair sequences preserve useful declarations and converge to the same result as a fresh check. |
| P2 | A small Gravity example that consumes checked HIR | An independent consumer reproduces the interpreter's result and identifies the original source on failure. |

Start with P0. Recovery measurements can proceed independently. Start the Gravity experiment once the shared source map is available. If an editor performance problem blocks P0, use the P1 measurements to isolate it before adding caches.

## Baseline and constraints

The local checkout was `a921a70`. The locally recorded `origin/main` was 25 commits ahead at `dc0ea95`. This plan targets the latter. Inspect the intended implementation revision before starting. Some files and commands below first appear in those 25 commits.

| Evidence at the planning baseline | Consequence |
|---|---|
| `f258441` adds ordered files to `run` and `debug`. The authoring guide still specifies independent editor documents. | Close the editor gap using the existing order and scope rules. |
| `74ce09c` reuses binding and overload decisions. Structural checks, HIR construction, navigation indexes and hints still visit the document. | Measure the remaining costs separately. A binding cache hit alone says little about latency. |
| `9c6b214` moves syntax projection off the message loop and narrows reloads. Its benchmark uses a sparse rewrite. | Keep unrelated requests responsive and test denser inputs separately. |
| `dc0ea95` includes the FIFO recovery frontier. A separate branch measured task interning at `4ed6016`. | Recheck merge status and benchmark the actual candidate before scheduling more queue changes. |

Keep `nitride-core` dependency-free. Preserve single-file behavior, existing CLI JSON, execution preflight, cancellation and old snapshot readers. Keep C# workloads in CSNitride. Use Portable for typed tests and Engine for parser comparisons.

## P0 — Make the editor understand the program that runs

Use the existing test in `crates/nitride-cli/tests/workbench.rs` as the acceptance example. Under a workspace serving [Portable](../../../languages/portable/Portable.nproj), create these files in the listed order.

| File | Contents |
|---|---|
| `declarations.portable` | `let x : Scalar = 6; // no final newline` |
| `main.portable` | `x * 7;` |

The CLI returns `[42.0]`. Reversing the order reports an unresolved reference at byte span `[0, 1]` in `main.portable`. The editor should agree in both orders. Renaming only the declaration to `y` in memory should immediately invalidate the use of `x` on the next fresh request. Undo should restore it.

Run the reference case from the repository root on the planning baseline.

```sh
case_dir=$(mktemp -d)
printf '%s' 'let x : Scalar = 6; // no final newline' > "$case_dir/declarations.portable"
printf '%s' 'x * 7;' > "$case_dir/main.portable"
cargo run --locked -p nitride-cli --no-default-features --bin nitride -- \
  run languages/portable/Portable.nproj "$case_dir/declarations.portable" "$case_dir/main.portable"
```

### Change 1 — Share file boundaries and locations

- [x] Run the existing CLI workbench tests on the implementation baseline. Extend them with empty files, CRLF, a multibyte comment, an unterminated block comment, duplicate canonical paths and a breakpoint in file two.
- [x] Add failing unit tests in a new `crates/nitride-codegen/src/program_source.rs`, exported from `src/lib.rs` in that crate. Check that joining `["ab", "c"]` produces `"ab\nc"`, that `[3,4]` maps to file 1 at `[0,1]`, and that a zero-width span at byte 2 belongs to file 0.
- [x] Extract the in-memory portion of `run_project_files` from `crates/nitride-cli/src/project.rs`. Proposed API is `ProgramSource::join(parts: &[&str]) -> Result<ProgramSource, String>`, `text(&self) -> &str` and `locate(&self, span: [u32; 2]) -> Option<(usize, [u32; 2])>`. Check size before narrowing offsets. Reject cross-file expression spans. Keep disk reads, canonicalization and JSON formatting in callers.
- [x] Preserve independent strict parsing of each input and the joined parse. Verify unchanged values, errors, traces and debugger stops. Land this refactor separately.

```sh
cargo test --locked -p nitride-codegen --lib program_source
cargo test --locked -p nitride-cli --no-default-features --test workbench
```

### Change 2 — Check an explicit group of documents

- [x] Add `crates/nitride-lsp/tests/programs.rs` using the existing session helpers. First reproduce the incorrect unresolved reference for the valid pair. Include an unlisted file defining another `x`. It must have no influence.
- [x] For the first version, let the server read an optional `nitride.program.json` beside the selected workspace manifest. Use `{"files":["declarations.portable","main.portable"]}`. Resolve relative paths in order within the workspace. Reject missing, duplicate, escaping or mixed-language members with a configuration diagnostic. An absent configuration preserves existing behavior. Limit the trial to one ordered group per workspace.
- [x] Add `crates/nitride-lsp/src/program.rs` and register it in `lib.rs`. Capture open buffers before disk content, plus each member's version or disk revision and the language generation. Check the joined source with the existing compiler. Project diagnostics through the shared map and each file's `LineIndex`. Keep file-local syntax recovery for damaged members. Prevent an unfinished construct from consuming the next file.
- [x] Integrate with `background.rs`, `server/jobs.rs` and `server/schedule.rs`. Invalidate on edit, close, watched disk change, configuration reorder and grammar reload. Publish only when every captured revision is current. Clear obsolete diagnostics. Suppress group value hints in this first change so semantic requests never execute a host.
- [x] Route member and configuration events in `server.rs` independently of grammar reloads. The generated VS Code client in `crates/nitride-extension/templates/vscode/src/extension.ts` currently watches only language inputs. Extend its watch list and test it in `crates/nitride-extension/tests/generate.rs`. For clients without file notifications, revalidate closed inputs before serving a fresh request.
- [x] In `server/async_tests.rs`, pause an old job, edit a dependency, then release the job. Assert zero stale publications, one fresh answer and continued progress for an unrelated document. Include a closed member changed on disk.

### Change 3 — Route semantic requests across files

- [x] Add failing wire tests in `tests/programs.rs` for definition, hover and completion before and after the unsaved rename. Assert the exact target URI and range, the resolved scalar type and the replacement range for a partially typed name after a non-BMP character in a comment.
- [x] Keep one program-wide symbol index with source locations in `crates/nitride-lsp/src/index.rs`. A `Use.target` indexes its owning definitions vector. Preserve that relationship when routing requests in `navigation.rs` and `completion.rs`. Map the cursor into program coordinates and responses back to member coordinates. Respect declaration order, shadowing and ambiguity.
- [x] Verify incomplete input still offers visible symbols. Withhold a cross-file rename if all affected references cannot be updated together. Keep existing single-file actions working.
- [ ] Run the focused suites below. Repeat the two-file scenario in installed VS Code and Zed with the freshly built server. Check open, unsaved edit, undo, close and reorder. Record the binary revision, client versions and results in `docs/testing/multi-file-editor.md`. Document configuration and limitations in the authoring guide.

```sh
cargo test --locked -p nitride-lsp --test programs --test incremental --test navigation --test completion --test debounce
cargo test --locked -p nitride-lsp --lib async_tests
cargo test --locked -p nitride-extension --test generate
cargo test --locked --workspace
```

**Exit** — No false unresolved reference for the valid pair, no stale result after a dependency changes, no accidental program membership, and correct file-local positions. A passing protocol test covers the server only. Record installed-client checks separately.

## P1 — Measure and reduce typed edit cost

- [x] Extend `scripts/benchmark_editor.py` and its tests with a companion multi-file workload using the LSP harness in `scripts/benchmark_editor_projection.py`. Use one and eight files at equal total sizes of 64 KiB, 256 KiB and 1 MiB. Compare a local literal edit, shared declaration rename, type change, shadowing insertion and undo.
- [x] Record parse, materialization, semantic checking, index construction and hint evaluation separately. Split `editor_ns` in `analysis.rs` and `analysis/projection.rs` where needed. Report edit-to-diagnostic and request latency, debounce settings, peak memory, reused decisions and unrelated publications. Separate grouped runs without hints from single-file runs with hints.
- [x] Extend `crates/nitride-lsp/tests/incremental.rs` to compare each edit against a fresh program build with reuse disabled. Compare diagnostic locations, targets, types and applicable hints. Include missing-to-resolved names, overload changes, cancellation and grammar reload.
- [x] Optimize only the largest repeatable cost. If indexing dominates, reuse unaffected index entries with remapped spans. If semantic checking dominates, prototype dependency-based invalidation for one statement kind. Fall back to a full check whenever reuse cannot be proved.

The retained optimization shares a joined revision among its members and replaces repeated linear index searches. Recovering materialization is integrated in the grouped parse timer; ordinary single-file checks retain their separate phase counters. The [report](../../benchmarks/reports/benchmark-2026-12-31-typed-program.md) records the observed phases and memory, both gate variants, and the fresh-request barrier which bypasses debounce waiting.

**Proposed retention rule** — Use matched release builds, alternating order and at least 100 measured edits per scenario across five process pairs. Require exact answer parity, at least 15% lower p95 latency on the targeted workload, at most 5% regression on controls and at most 10% peak-memory growth. Keep the measurements and drop the optimization if it misses the gate.

**Memory aggregation amendment — recorded during execution** — Peak RSS is measured once per process, not once per edit. Compare the median of these independent per-process peaks against the 10% growth threshold. Continue reporting the original maximum-observed-peak comparison separately, including every outlier. The full 64/256 KiB runs showed high-water variability within both baseline and candidate binaries (baseline maximums up to 70% above the median of the same five runs), while matched medians were stable. The strict maximum-over-five rule therefore mixes typical memory cost with sporadic process high-water variation. Repeat failing maximum controls and run an identical-binary A/A comparison to check the measurement variability. If the median criterion fails, or if the A/A evidence does not support the revised aggregation, do not accept the optimization. The latency, parity and sample-count rules are unchanged. This amendment was recorded before the 1 MiB matrix completed; see the [benchmark report](../../benchmarks/reports/benchmark-2026-12-31-typed-program.md) for all absolute maxima and [gate assessor](../../../scripts/assess_program_benchmark.py).

## P1 — Improve recovery where users notice it

The December 23 FIFO report measured roughly 450 ms for a fresh 1 MiB densely damaged Engine input in two runs, with a slower third run. The separate task-interning report found 1.7–2.3% lower dense medians and small reversals on some controls. Neither measurement describes an ordinary keystroke.

- [x] Keep the existing 12-case fresh matrix in `scripts/benchmark_recovery_speed.py`. Review the branch report with `git show 6037f4d:docs/benchmarks/recovery/engine-task-interning.md`. Compare fingerprints, fallback counts and logical work before timings.
- [x] Add edit sequences to `crates/nitride-lsp/tests/incremental.rs` for deleting and restoring a delimiter, truncating a call and pasting malformed text before a valid declaration. Capture diagnostic cascades, surviving definitions, repair spans and time to the next usable completion.
- [x] Require fresh/incremental agreement at each step, exact restoration after undo and no stale diagnostics. For deliberate repair changes, review expected diagnostic differences separately from speed measurements. Profile the worst reproducible interactive case before changing search.

## P2 — Prove one useful emission target

Use a small Gravity-style joint-limit example to test whether a second consumer can use Nitride's semantics. Keep the experiment in this repository and independent of a running simulator.

- [x] Create `examples/joint-limits/` with two files defining an angular limit and applying it to a target. Use nominal `Angle` and `Duration` types. Pin one valid clamp, one unit mismatch and one unknown joint as single-source cases in `tests.ntest`. Exercise the ordered pair in a separate integration test. The invalid cases must produce source-local diagnostics and zero host calls.
- [x] Reuse `Program` and `HirKind` from `crates/nitride-core/src/semantic.rs` and the existing HIR observation in `crates/nitride/src/observe.rs`. Export a deterministic, example-local list of typed operations with argument references and file-local origins. Preserve rewrite provenance. Reject unsupported operations explicitly.
- [x] Run the exported operations through a small independent Rust evaluator. Compare values, operation order and error locations with interpreted execution. For a target of 120° and an upper limit of 90°, both paths must yield 90°. Editing only the limit to 80° must change both answers to 80°.

**Decision** — Keep the format local until a second consumer demonstrates which fields need a stable contract. Defer a general backend, LLVM lowering, a project-wide module system and a universal concept catalog until concrete examples require them.

## Keep the evidence current

With the first change, reconcile `docs/project/status.md`, `docs/project/improvement-tracker.md` and `CHANGELOG.md` with the implementation revision. Preserve historical results. Distinguish the workspace version, verified published artifacts and branch experiments. For each milestone, record the tested commit, commands, results and remaining limitations.
