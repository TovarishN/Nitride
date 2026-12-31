# Incremental joined snapshots — December 31, 2026

**Decision: do not retain the prototype as the default.**

Baseline `350f457` and prototype `ae1c153` are both in the branch history.
The prototype is additionally preserved at local branch
`codex/gravity-joined-snapshot-spike`. It reuses the established owning
runtime snapshot and semantic facts for consecutive joined revisions with
identical language, ordered membership and configuration. It retains a flat
fallback on snapshot failure. The literal-edit oracle verified positive
binding-decision reuse and exact diagnostic and navigation parity against
fresh snapshot analysis and the independent flat compiler.

[Raw paired evidence](benchmark-2026-12-31-joined-snapshots.json) contains
256 measured edits per binary across 16 size/file/scenario rows (two process
pairs, eight edits each), with exact normalized diagnostic/definition
signatures. The samples are exploratory; with 16 samples per row the
reported p95 is effectively the maximum sample. Relative changes for the
eight-member cases:

| Size | Scenario | p95 reduction | Maximum observed RSS change |
|---|---|---:|---:|
| 64 KiB | Literal | 11.7% | +9.9% |
| 64 KiB | Rename | 7.9% | +22.9% |
| 64 KiB | Type | 7.9% | +35.9% |
| 64 KiB | Shadow | 8.5% | +29.4% |
| 256 KiB | Literal | 6.4% | +3.4% |
| 256 KiB | Rename | 8.7% | +53.6% |
| 256 KiB | Type | 7.7% | −14.4% |
| 256 KiB | Shadow | 12.9% | +9.5% |

Single-file controls retained the established path. The earlier improvement
plan's 15% latency target and 10% typical per-process peak memory limit
motivated this screen. None of the eight-file p95 observations reaches 15%.
Peak memory also increased substantially on several rows; the two-pair
maximum comparison is neither a stable median-peak gate nor proof of a
particular allocation source. There is insufficient evidence to retain the
extra cache. A larger matrix would be appropriate after reducing retained
snapshot/fact storage, not to justify this small measured gain. The
implementation was reverted in `fc03aac` while keeping the new guarded
rename and on-demand hints, which do not add per-edit evaluation.

Reproduce with release CLI binaries built from the two commits:

```sh
python3 scripts/benchmark_programs.py --before /path/to/baseline/nitride \
  --after /path/to/prototype/nitride --sizes 65536 262144 --files 1 8 \
  --pairs 2 --edits 8 --output target/joined-snapshot-comparison.json
```
