# FIFO recovery frontier on Engine

December 23, 2026 UTC. The portable generated Engine baseline was
`3e05c3f`. The FIFO candidate was `706c7cc`. Both used Rust 1.100.0,
full LTO, and no PGO or optional scanners on the same Apple M4 Pro.

The baseline was profiled first with macOS `sample` for three seconds
at 1 ms intervals. The input was the Engine dense fixture at the 8 MiB
target (8,361,439 actual bytes). Of 2,459 main-thread samples, 149 had
`BinaryHeap::pop` at the top of the stack and 103 had `BinaryHeap::push`,
or 10.2% combined. This motivated retrying the archived FIFO design on the
current engine.

The candidate profile on the identical input recorded 2,413 main-thread
samples and no binary-heap frames. Both profiled processes returned the same
tree and repair fingerprint, node count, diagnostics, and fallback count.

The frontier uses a FIFO bucket for each distinct priority. The queue keeps
the highest bucket active and orders lower buckets by the same rank tuple
used by the heap. FIFO order within a bucket preserves the earlier-enqueued
state tie-break. State deduplication, work and state limits, and cancellation
remain unchanged. The queue oracle compares 10,000 mixed operations with the
original serial-ranked heap.

## Paired timings

The [raw results](engine-fifo-2026-12-23.json) contain three full, alternating
fresh-process runs across the existing 12-case matrix. The first two runs used
seven timed pairs per case and the third used nine. Every input hash and output
signature matched the recorded [baseline](engine-baseline-2026-12-22.md).
All paired logical-work gates passed with exact counts.

Times are medians of the two variants in milliseconds. Each cell shows
baseline → FIFO.

| Dense target | Run 1 | Run 2 | Run 3 |
|---|---:|---:|---:|
| 64 KiB | 28.97 → 28.32 | 29.90 → 29.55 | 29.19 → 28.31 |
| 256 KiB | 114.63 → 112.20 | 152.80 → 157.31 | 113.90 → 111.20 |
| 1 MiB | 463.59 → 452.17 | 460.13 → 450.69 | 487.09 → 530.27 |

The 64 KiB dense case improved in every run. The 256 KiB and 1 MiB cases
improved by roughly 2% in two runs each, with one noisy reversal at each
size. For example, the run 3 individual 1 MiB baseline times ranged from
481 to 779 ms. A separate nine-pair 1 MiB dense run measured 468.73 → 461.05 ms
and matched the recorded logical work exactly. The raw report retains every
round. The single-error, junk, and valid controls do not establish a general
speedup.

A separate candidate reused the hash-map entry lookup when accepting a
state. It produced matching outputs and logical work, but the nine-pair
dense comparison against FIFO alone changed medians by less than 1% in
either direction at all three sizes. The branch retains only the FIFO change.

## Large profiling fixture

The 8 MiB fixture sits outside the recorded baseline matrix. Every replay
preserved fingerprint `12ab2381a40dd495`, 2,780,424 nodes, 27,259 diagnostics
and zero fallbacks. In the first five-pair run, one FIFO work count exceeded
the range allowed by the small baseline sample. A nine-pair baseline-only
replay between two independent builds observed work counts from 112,474,653
to 112,475,313. The separate nine-pair FIFO replay passed the original
bounded-variation gate, with 112,474,784–112,475,470 for the baseline and
112,474,759–112,475,267 for FIFO. The raw report retains the initial failure.

The recovery, incremental recovery, and fuzz replay integration suites passed
40 tests with one ignored. The core recovery filter, all-feature core Clippy,
and workspace formatting checks passed.

## Reproduce

From the repository root:

```sh
python3 scripts/benchmark_recovery_speed.py \
  --baseline-revision 3e05c3f --candidate-revision 706c7cc \
  --toolchain 1.100.0 --report recovery-fifo.json
```

Add `--rounds 9` to reproduce the third run's sample count. Use
`--baseline-revision 706c7cc --candidate-revision 0f3cc26 --rounds 9 --patterns dense`
for the isolated lookup experiment.

For the profiling fixture, generate `damaged(generated(8 << 20), "dense")`
from `scripts/workloads.py`. Invoke the recorded compiler-audit binaries with
`recover <fixture>` and sample the process with `sample <pid> 3 1 -file <output>`.
The large-fixture comparisons invoke the same binaries through the benchmark
runner's `measure` function, using five and nine alternating timed pairs.
