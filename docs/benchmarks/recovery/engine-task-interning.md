# Recovery task interning on Engine

Compared the merged FIFO revision `dc0ea95` with `4ed6016` on an Apple
M4 Pro running macOS 27.2.1. Both builds used Rust 1.100.0, portable release
with full LTO, and no PGO or optional scanners. The [raw observations](engine-task-interning.json)
include the inputs, builds, warmups, timed pairs and profile summaries.

## Profile and change

On the 8 MiB dense fixture, a warmed three-second macOS sample at 1 ms
intervals recorded 109 task hashing and 83 `Tasks::push` leaf samples
out of 2,354 main-thread samples. A separate instrumented 1 MiB run recorded
1,507,685 expression pushes and 1,350,635 new entries. Most expression pushes
needed an insertion, so the change targets the cost of each lookup.

The interner now hashes the common expression, rule and close tasks using
two machine words. It omits label text from these hashes. The map still
compares the complete task, including its label, and the continuation ID.
The new regression test checks different labels and continuations and reuse
of identical keys. The seeded hasher and the FIFO frontier remain in use.

On the same large input, the candidate recorded 69 task hashing and 113
push leaf samples out of 2,473. The combined share went from 8.2% to 7.4%.
These profiles identify costs. The paired runs below measure elapsed time.

## Paired timings

The first run used seven timed pairs per workload and the second used nine.
Both alternated order in fresh processes after one checked warmup per build.
Times are snapshot construction medians in milliseconds, FIFO → candidate.

| Dense target | Run 1 | Run 2 |
|---|---:|---:|
| 64 KiB | 28.20 → 27.55 | 28.05 → 27.53 |
| 256 KiB | 111.01 → 109.14 | 110.88 → 108.57 |
| 1 MiB | 447.32 → 437.11 | 447.08 → 436.78 |

Dense medians fell by 1.7–2.3%. The 1 MiB junk control was 0.84% and
0.76% slower. The 256 KiB single-error case was 0.38% and 1.17% slower.
The valid controls use strict parsing. All 192 pairs and 48 warmups across
the 12 workloads matched the [recorded FIFO inputs and outputs](engine-fifo-2026-12-23.md),
including fingerprints, node and diagnostic counts, fallbacks and logical work.

The separate 8 MiB replay matched the FIFO fingerprint `12ab2381a40dd495`
and passed the existing bounded-variation work gate. Across nine pairs,
work ranged from 112,474,780 to 112,475,238 for FIFO and from 112,474,911
to 112,475,264 for the candidate. The earlier FIFO report also documented
variation between builds of the same revision at this size.

## Reproduce

From the repository root, run the following command twice with `--rounds 7`
and `--rounds 9` and a distinct report name for each run.

```sh
python3 scripts/benchmark_recovery_speed.py \
  --baseline-revision dc0ea95 --candidate-revision 4ed6016 \
  --toolchain 1.100.0 --rounds 7 --report task-run1.json
```

For the large fixture, generate `damaged(generated(8 << 20), "dense")` from
`scripts/workloads.py` and use the benchmark's `measure` function with the
first run's binaries, recovery mode and nine pairs.
