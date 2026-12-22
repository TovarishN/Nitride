# LSP analysis and diagnostic scheduling

With positive debounce (150 ms by default), document analysis runs on one
background worker. The message loop owns documents, registry changes, RPC output
and request bookkeeping, and continues handling input while analysis runs. Zero
debounce retains synchronous analysis after every message for scripted sessions.

## Quiet time and fairness

Each document has its own quiet deadline. An accepted edit resets only that
document and removes its old ready placement; edits in B do not postpone A.
Unrelated requests, ignored notifications, stale versions and invalid transactions
reset no deadline. Ready work runs oldest-ready first, with URI as a deterministic
tie break. New requests and hot files cannot jump older ready work. There is still
only one outstanding diagnostic job; pending URIs coalesce newer versions.

Language inputs share a reload deadline because preparation affects the registry.
Relevant grammar, catalog, binding, project and workspace changes invalidate the
current generation and gate affected documents through that shared quiet period.
A later ordinary edit extends only its own deadline. Ordinary `.json` data files
are not treated as metadata by suffix: declared manifests/grammars/catalogs/
bindings remain inputs, including missing files and aliased paths. Declared paths
are retained independently of successful language loading and through malformed
project text, then dropped when a project is removed. Path classification is
cached on open/reload, avoiding filesystem identity checks per keystroke.

Completed results use a bounded slot and a wake event. Each loop turn checks at
most one completion and handles one input message, so queued unrelated traffic
cannot trap diagnostics and a ready document batch cannot monopolize input.
Unsupported URIs are drained without waiting for a worker wake that cannot occur.

Relevant file-watch and workspace-folder notifications schedule language reloads
even when no document is pending. With positive debounce, initial loading is
scheduled after `initialized`. Zero mode keeps its existing immediate scripted
flush behavior, including initialization.

## Fresh requests and cancellation

Supported document requests wait asynchronously when their analysis is pending
or running, expediting only their target without jumping older ready work. Other
documents retain their deadlines. Workspace-symbol requests and shutdown
intentionally expedite all pending documents.
Unserved languages and unsupported URIs settle with the established empty/null
results. Unknown methods still fail immediately.

- A document edit or relevant language change invalidates affected waiting
  requests with ContentModified (`-32801`); workspace-symbol waits are invalidated
  by any accepted document/workspace change.
- `$/cancelRequest` cancels the matching waiting request with RequestCancelled
  (`-32800`), exactly once. Numeric and string IDs remain distinct. It does not
  cancel unrelated requests or required diagnostic work.
- At most 256 requests wait for analysis; overflow receives ServerCancelled
  (`-32802`). This bounds the deferred queue, not all client transport buffers.
- Jobs carry document-incarnation/update and workspace generations. An obsolete
  result cannot replace cached analysis or publish diagnostics, including after
  close/reopen with the same client version. Document diagnostics include the
  current client version.

Jobs own their text, registry routing snapshot and open-buffer snapshot. Loaded
languages and previous analyses are shared with `Arc`; flat trees are not copied
for a job. Existing canonical-path lookup preserves open-buffer precedence.
Only the main thread commits a result or writes JSON-RPC.

## Syntax projection

`nitride/syntaxTokens` accepts full source text and returns rewrite spans in
UTF-8 bytes. With positive debounce, a separate worker handles projection.
Diagnostics and unrelated requests can proceed while projection runs. If a
diagnostic snapshot has the same source and loaded language, projection can
materialize and reuse it. Request-only buffers and text that differs from the
snapshot use the recovering parser with the submitted text.

The worker accepts at most 16 active and queued requests and 32 MiB of
combined source text. An overflow receives ServerCancelled. Client cancellation
returns RequestCancelled. An edit, close or reopen of the URI, or a relevant
language-input change, invalidates the request with ContentModified. The main
loop suppresses late replies. Zero-debounce sessions retain synchronous
projection. The queue limit applies after message decoding.

## Lifecycle and remaining boundaries

Shutdown drains accepted analyses, projections and waiting requests before acknowledging.
Pipelined exit/EOF after an accepted shutdown preserves that barrier; bare
exit/EOF terminates without joining in-flight analysis. Late results are dropped.

Obsolete jobs now signal a scoped core cancellation token. Strict, shared,
generated and recovering parsers poll in batches of logical work; spill threads
inherit the scope. Snapshot parsing/editing returns a distinct `cancelled`
outcome, without restarting full parsing or committing a partial snapshot.
Projection/export boundaries also check the signal. The worker discards cancelled
analysis, and generation checks remain the final publication barrier. Waiting
request cancellation alone still leaves diagnostic analysis running.

This is cooperative interruption, not a wall-clock deadline. Individual primitive
scans, bulk index/arena maintenance, grammar-table preparation, mutex waits,
allocation/destruction and semantic/host/component calls may delay return.
Existing engine limits still apply. Unwinding worker panics produce an internal
error and complete affected waiters; release builds retain `panic=abort`, so no
release panic-isolation guarantee is added.

Registry preparation/reload, grammar-index construction, request response
formatting and RPC writes remain synchronous on the message loop. Continuous
edits can keep their own document waiting for quiet. After a reload, settled
ordinary documents are reanalyzed only when their selected workspace language,
its availability or its preparation errors change. Disk diagnostics also retain work and results
for unchanged languages. The server still refreshes authoring and signed
documents conservatively after registry changes. During a pending reload it
retains a workspace-wide barrier for in-flight work and deferred requests.
Registry preparation and discovery remain shared. No GUI latency claim is made
here.

## Evidence and reproduction

The [milestone 3 benchmarks](../benchmarks/reports/editor-milestone-3.md)
measure native LSP responsiveness during syntax projection and the work
avoided after a language reload.

The original framed regressions reproduced diagnostic starvation under unrelated
traffic and unscheduled idle file-watch reloads. Background integration briefly
reintroduced starvation by placing completions behind queued input; the bounded
completion slot repairs that and retains the original passing tests.

Seventeen controlled protocol tests use channels and explicit worker gates, not
large-file timing guesses. While analysis is blocked, they prove unrelated
responses and cancellation proceed. They cover stale edits, invalid transactions,
close/reopen, language invalidation, workspace barriers, unserved/unsupported
URIs, waiting-request limits, EOF, shutdown and failure recovery. Five worker
boundary tests cover execution, logical cancellation, retained analysis release
and recovery from unwinding panics. Tests compare results with the established
analysis path; existing navigation/hints/formatting/incremental suites remain gates.

Independent whole-change review found one liveness issue: skipping an unsupported
URI could strand a due batch. A directed mixed-URI regression failed before the
pump was changed to drain skipped entries and settle their waiters. It passes
with the fix. The reviewer ran no tests/builds and did not judge GUI performance.

Fresh per-document scheduling verification passed:

- Full workspace: 744 passed test executions, three ignored.
- Native-only LSP: 222 tests; native-only real-binary stdio: one test.
- Typed protocol parity remains included in both feature configurations.
- Strict workspace all-target/all-feature clippy, formatting and patch checks.
- Python release/benchmark tooling: 22 tests, including staged VSIX packaging.

```sh
cargo test --locked -p nitride-lsp --lib background
cargo test --locked -p nitride-lsp --lib async_tests
cargo test --locked -p nitride-lsp --test debounce
cargo test --locked -p nitride-lsp --no-default-features
cargo test --locked -p nitride-cli --no-default-features --test lsp_binary
```

Packaged VS Code extension-host acceptance is now recorded in the
[November 9 baseline](../benchmarks/reports/benchmark-2026-11-09-editor-responsiveness.md); manual visual
acceptance remains unverified. Hosted background and independent scheduling
checks passed in [PR #44](https://github.com/TovarishN/Nitride/pull/44) and
[PR #45](https://github.com/TovarishN/Nitride/pull/45). PR #43's preceding synchronous milestones passed
Linux, macOS, Windows, quality and release-tooling CI after the package-safe
README link fix. See the [design](../superpowers/specs/2026-11-08-background-analysis-design.md)
and [plan](../superpowers/plans/2026-11-08-background-analysis.md) for the follow-up scope.

The per-document follow-up adds framed RED→GREEN regressions for cross-file
starvation, target-only request expediting, and JSON data edit/watch isolation.
Seven fake-clock tests cover quiet periods, shared reload gating, oldest-ready
ordering, resetting ready work, close cleanup and expediting. Metadata tests cover
missing/aliased declared inputs and cold-start recovery before a language resolves.
Independent review found the cold-start gap; it was reproduced, fixed and verified
through creation, malformed project/workspace text and project removal.

The [cooperative cancellation report](../benchmarks/reports/benchmark-2026-11-09-cancellation.md) records
the opt-in API, deterministic regressions, measured latency and overhead.
