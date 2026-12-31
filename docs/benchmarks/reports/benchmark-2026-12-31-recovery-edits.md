# Interactive recovery edit sequence — December 31, 2026

The [raw report](benchmark-2026-12-31-recovery-edits.json) uses the matched
candidate `ea6edbe` release binary and a short Portable program. Each edit is
sent with a fresh completion request, without first settling analysis. The
observed diagnostics, completion items, definition target and checked quick
fixes match a fresh separately opened server for every sample. Completion of
`later` is present and the definition points to the surviving later declaration
in every case. Ten alternating damage/restore cycles per scenario yield sixty
measured requests. All restored observations match the original.

| Edit | Diagnostic count | Offered quick fixes | Median completion (ms) | Max (ms) |
|---|---:|---:|---:|---:|
| Remove delimiter | 1 | 1 | 0.187 | 0.258 |
| Truncate call | 1 | 0 | 0.334 | 0.408 |
| Paste malformed text | 1 | 0 | 0.173 | 0.194 |
| Restore original | 0 | 0 | 0.150 | 0.210 |

The raw JSON includes exact diagnostic ranges, quick-fix replacement spans,
completion results and definition locations. The Rust fresh/incremental oracle
also compares internal repair spans. The truncated-call case is the largest
observed latency on this small fixture, but still sub-millisecond. The
existing fresh Engine recovery matrix and task-interning report are retained;
there is no evidence here requiring a recovery search change, so no search
profiling or changes were introduced. These timings are transport-level and
exclude physical editor rendering and user typing.

```sh
python3 scripts/benchmark_recovery_edits.py --binary target/nitride-final-candidate \
  --output target/reports/program-recovery-edits.json
```
