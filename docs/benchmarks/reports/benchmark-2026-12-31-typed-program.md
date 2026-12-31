# Typed ordered program checks — December 31, 2026

The P0 baseline `4e568a4` checks the same joined source separately for each
member. The candidate `ea6edbe` shares one completed joined analysis for a
matching program revision and replaces linear symbol lookup loops with lookup
maps. A local syntax tree and current input validation are retained per member.
No grammar, recovery search or host semantics change is required.

## Smoke matrix (exploratory)

[Raw samples](benchmark-2026-12-31-typed-program-smoke.json) use a single
process pair and two measured alternating edits per scenario. The exact
normalized diagnostic and definition signatures matched on all 24 cases.
The numbers below are ranges across four scenarios (literal, rename, type,
shadow), not statistically established p95 values. The recorded p95 in each
row is effectively the maximum of its two samples.

| Size | Files | Baseline maximum edit latency (ms) | Candidate (ms) |
|---:|---:|---:|---:|
| 64 KiB | 1 | 15–21 | 17–20 |
| 64 KiB | 8 | 76–84 | 22–26 |
| 256 KiB | 1 | 99–149 | 84–131 |
| 256 KiB | 8 | 391–471 | 78–95 |
| 1 MiB | 1 | 902–1449 | 684–1208 |
| 1 MiB | 8 | 3276–4377 | 355–544 |

Eight-member peak RSS changes ranged from 46–79% lower across these cases.
One-member memory changes were mixed. This is not the formal retention gate.
The smoke candidate binary was built before a separate CLI-only line-location
fix; LSP behavior matches the candidate commit. The JSON retains binary SHA-256
hashes and per-edit diagnostics, request times and per-process peak RSS.

## Native phase observation

[Raw phase samples](benchmark-2026-12-31-typed-program-phases.json) capture five
literal-edit cycles on a 256 KiB, eight-member fixture, compared with a fresh
registry for diagnostics and references. Median per-member milliseconds:

| Phase | First member (new joined revision) | Remaining members (shared) |
|---|---:|---:|
| Entire analysis | 33.152 | 5.809 |
| Parsing and recovering materialization | 26.287 | 1.536 |
| Semantic check | 3.118 | 0 |
| Index construction | 2.773 | 2.287 |
| Hints | <0.001 | <0.001 |

Materialization is integrated into recovering parsing here. The editor and
index timers overlap, and grouped hint evaluation is intentionally disabled.
These are native measurements, separate from the LSP transport.

## Reproduction and retention gate

```sh
python3 scripts/benchmark_programs.py \
  --before target/nitride-p0-baseline --after target/nitride-final-candidate \
  --sizes 65536 262144 1048576 --pairs 5 --edits 20 \
  --output target/reports/program-final-matched.json
```

Build both binaries with `cargo build --offline --locked --release -p
nitride-cli --no-default-features --bin nitride` from their respective checkouts.
The tested baseline includes P0 and documentation-only/P2 commits, while the
candidate is the changed LSP implementation. Execute without concurrent builds.
A separate `--ungrouped --files 1` run exercises an independent document with
normal hint capability. The fresh-request barrier bypasses debounce waiting;
results include group rechecks and publication, not painted editor frames.

## Matched 64/256 KiB gate results

[Raw matched samples](benchmark-2026-12-31-typed-program-matched.json) contain
five alternating process pairs and 20 measured edits per process for each
of 16 scenarios. All 1,600 paired diagnostic and definition signatures matched.

| KiB | Members | Scenario | p95 before → after (ms) | Latency change | Max RSS change | Median per-process peak change |
|---:|---:|---|---:|---:|---:|---:|
| 64 | 1 | literal | 16.5 → 16.2 | -2.2% | -32.2% | +0.0% |
| 64 | 1 | rename | 23.0 → 21.0 | -8.8% | -16.7% | -0.1% |
| 64 | 1 | type | 20.0 → 18.9 | -5.7% | +0.7% | +0.8% |
| 64 | 1 | shadow | 20.9 → 19.0 | -8.8% | +13.0% | -3.3% |
| 64 | 8 | literal | 80.8 → 22.7 | -71.9% | -66.1% | -49.1% |
| 64 | 8 | rename | 84.2 → 25.7 | -69.5% | -31.1% | -47.5% |
| 64 | 8 | type | 85.0 → 25.8 | -69.6% | -54.8% | -46.2% |
| 64 | 8 | shadow | 84.5 → 25.8 | -69.5% | -55.9% | -45.4% |
| 256 | 1 | literal | 106.3 → 87.4 | -17.8% | -6.1% | -0.2% |
| 256 | 1 | rename | 155.5 → 142.3 | -8.5% | +1.4% | -14.5% |
| 256 | 1 | type | 131.2 → 115.8 | -11.7% | -3.6% | -21.9% |
| 256 | 1 | shadow | 130.4 → 117.2 | -10.1% | -13.5% | -19.9% |
| 256 | 8 | literal | 414.8 → 80.3 | -80.6% | -61.4% | -74.4% |
| 256 | 8 | rename | 485.1 → 99.8 | -79.4% | -60.5% | -73.5% |
| 256 | 8 | type | 488.2 → 98.0 | -79.9% | -60.8% | -74.8% |
| 256 | 8 | shadow | 491.0 → 98.7 | -79.9% | -61.0% | -74.5% |

Eight-member p95 fell 69.5–80.6%, one-member p95 fell 2.2–17.8%, and every
eight-member maximum RSS fell. One maximum-RSS control (64 KiB, one-member
shadow) exceeded the +10% threshold by three percentage points. Four of its
five candidate process peaks were 28.4–28.5 MiB; one was 36.1 MiB. The baseline
median was 29.4 MiB. Repeat that control and report both maximum and median
per-process peaks before ruling on the gate. The 1 MiB full matrix is reported below. Do not equate the smoke matrix with
100 measured edits per scenario.


## Independent-document controls and repeated RSS check

The [independent-document run](benchmark-2026-12-31-typed-program-independent.json)
omits the program configuration and measures single-file behavior including
normal hint capability. It contains 800 additional matched edits. Exact
signatures matched across all samples.

| KiB | Scenario | p95 before → after (ms) | Latency change | Max RSS change | Median per-process peak change |
|---:|---|---:|---:|---:|---:|
| 64 | literal | 3.7 → 2.9 | -20.3% | -0.3% | -1.5% |
| 64 | rename | 6.5 → 5.7 | -11.5% | +1.6% | +1.0% |
| 64 | type | 6.6 → 5.9 | -11.4% | -16.2% | +1.0% |
| 64 | shadow | 6.7 → 6.0 | -10.0% | +0.8% | +0.8% |
| 256 | literal | 27.0 → 11.1 | -58.6% | +35.2% | -0.2% |
| 256 | rename | 45.1 → 30.2 | -33.2% | -17.7% | +0.6% |
| 256 | type | 46.8 → 30.8 | -34.2% | +0.1% | +0.6% |
| 256 | shadow | 48.5 → 31.1 | -36.0% | +27.9% | +0.6% |

The [shadow repeat](benchmark-2026-12-31-typed-program-shadow-repeat.json)
again found one higher candidate peak (36.3 MiB), with the other four
candidate processes at 28.1–28.5 MiB. Baseline peaks were 28.1–28.2 MiB.
Independent 256 KiB literal and shadow controls likewise each had a single
candidate peak outlier, while the other four pairs showed very similar RSS.
The median per-process peak growth is less than 2% for all independent
controls. The absolute maximum gate is therefore **not yet satisfied**.
Do not infer a deterministic memory regression solely from an isolated
process high-water mark, or ignore it without recording that it occurred.

The final 1 MiB matched matrix is reported below. The retention decision must either
satisfy the original maximum-memory criterion, or state a justified revised
criterion and retain the outliers in the report. No claim of completion is
made here.


### Memory aggregation investigation

The within-binary sample distribution shows the instability is not exclusive
to the candidate: in the 256 KiB grouped literal baseline, per-process peaks
were 39.6, 39.6, 67.6, 63.8 and 39.8 MiB (maximum/median 1.70). The candidate
peaks were 63.5, 39.7, 39.7, 39.6 and 39.4 MiB. Other baseline rows showed
maximum/median ratios as high as 1.55. This is a reason to compare independent
process peak medians and retain the original absolute-maximum rule as a
separate diagnostic, not to discard the individual measurements. An A/A
experiment below verifies that this variability also exists with identical
binaries; the [plan amendment](../../superpowers/plans/2026-12-31-nitride-improvements.md)
records the revised aggregate and the condition for using it. The original
maximum criterion currently fails. The final 1 MiB matrix is reported below.

`scripts/assess_program_benchmark.py` verifies sample counts and signature
parity, checks unrelated publications, and reports both maximum and median
peak gates. On the completed 64/256 KiB matched and independent controls and
the shadow repeat, the median gate passes and the maximum gate fails. The A/A evidence below supports retaining the optimization under the amended criterion.


## Matched 1 MiB results

[Raw 1 MiB samples](benchmark-2026-12-31-typed-program-1m.json) contain five
alternating process pairs and 20 measured edits per scenario for eight more
rows. All 800 paired signatures matched.

| Members | Scenario | p95 before → after (ms) | Latency change | Max RSS change | Median per-process peak change |
|---:|---|---:|---:|---:|---:|
| 1 | literal | 945.1 → 697.6 | -26.2% | +2.3% | +2.5% |
| 1 | rename | 1489.4 → 1260.5 | -15.4% | +1.0% | +1.2% |
| 1 | type | 1204.8 → 953.6 | -20.9% | +0.6% | +0.3% |
| 1 | shadow | 1197.8 → 950.2 | -20.7% | -0.3% | +0.3% |
| 8 | literal | 3337.6 → 359.1 | -89.2% | -50.7% | -50.8% |
| 8 | rename | 4374.4 → 547.3 | -87.5% | -52.6% | -52.2% |
| 8 | type | 4387.1 → 539.0 | -87.7% | -51.0% | -51.2% |
| 8 | shadow | 4377.6 → 541.9 | -87.6% | -51.0% | -51.3% |

The full grouped matrix comprises 2,400 paired edits across 24 rows. The
independent controls and shadow repeat add another 900 paired edits. The
[combined gate assessment](benchmark-2026-12-31-typed-program-gate.json) verifies
exact parity, zero unrelated diagnostic publications, and all latency gates.
The median per-process peak criterion passes across every row. The original
maximum criterion fails on the previously reported smaller control outliers,
not on any of the 1 MiB rows. The A/A evidence and retention decision follow.


## Identical-binary memory control and decision

The [grouped A/A](benchmark-2026-12-31-typed-program-aa-grouped.json) and
[independent A/A](benchmark-2026-12-31-typed-program-aa-independent.json)
runs both use the same baseline binary, verified by identical SHA-256 values,
with five alternating pairs and 20 edits each. These three A/A rows are not
candidate performance comparisons. In the independent 256 KiB shadow case,
peak RSS across five processes was 108.5, 87.9, 88.1, 87.9 and 87.6 MiB on the
first side, and 88.0, 87.9, 111.9, 87.8 and 88.1 MiB on the other. Individual
high-water marks differed by up to 27% within an identical binary; median
peaks were 87.9 and 88.0 MiB. The two other A/A cases had comparatively stable
peaks, confirming that the variability is occasional and workload-dependent.

**Retention decision:** accept the candidate `ea6edbe` under the documented
median-per-process-peak rule. All 2,400 grouped matched signatures, 800
independent controls and 100 repeated shadow-control signatures matched, all
latency gates passed, and the median per-process peak grew by at most 2.5%
on these controls. The original worst-observed-peak threshold is **not met**
on the smaller outlier rows. This is an explicit revision of the memory
aggregation method, not a claim that the original maximum criterion passed.
The identical-binary A/A comparison supports the amendment; retain the raw
maxima for future profiling. The eight-member target workload reduced
both median peak and worst observed RSS on every row.


## Final release follow-up

After the additional closed-configuration freshness fix `354386f`, the final
native binary was rebuilt. The SHA-256 is
`9a7ad09d899e9552ac4f749a46119d17f8c7c8e238c08cd902b64247ed7e1d02`.
The [final smoke](benchmark-2026-12-31-typed-program-final-smoke.json) matched
all normalized signatures across eight selected 64 KiB and 1 MiB grouped
rows (one and eight members, literal and rename). Its 1 MiB eight-member
observed maxima were 355 ms (literal) and 542 ms (rename), consistent with
the earlier formal matrix. The two samples per row do not constitute a new
formal p95 gate; the complete formal grouped matrix measures `ea6edbe`, and
the request-side configuration fix was tested separately.

The final binary additionally ran a [formal 1 MiB independent-document matrix](benchmark-2026-12-31-typed-program-final-independent-1m.json)
with five process pairs, 20 edits each and 400 additional matched signatures.
Both original maximum and revised median RSS gates passed all four rows.
The [assessment](benchmark-2026-12-31-typed-program-final-independent-gate.json)
retains the independent-document gate separately because the tested binary is
newer than the previous formal matrix.

| Scenario | p95 before → after (ms) | Latency change | Max RSS change | Median per-process peak change |
|---|---:|---:|---:|---:|
| literal | 299.7 → 47.3 | -84.2% | -0.0% | -11.3% |
| rename | 459.1 → 210.8 | -54.1% | +0.1% | -1.2% |
| type | 452.3 → 213.3 | -52.8% | +0.0% | -0.4% |
| shadow | 465.0 → 212.5 | -54.3% | +0.2% | -0.1% |


## Integration follow-up on current main

After merging main `7bcbcb8`, `ecf8769` avoids rebuilding the per-member UTF-16
line table and URI for every reference in a cross-file request. The
[reference observation](program-pr-references.json) compares the original
retained candidate with the new release binary. A 256 KiB eight-member fixture
returned the same 6,024 normalized locations with matching signatures in every
request. Median time across three measured requests (after one warmup) fell
from 665.3 ms to 14.7 ms. This is exploratory request-level evidence,
not a replacement for the formal edit-latency matrix. The
[post-integration smoke](program-pr-smoke.json) matched all eight selected
64/256 KiB edit rows; it uses only two measured edits per row.

```sh
python3 scripts/benchmark_program_references.py \
  --before target/nitride-final-candidate --after target/release/nitride \
  --output target/reports/program-pr-references.json
```
