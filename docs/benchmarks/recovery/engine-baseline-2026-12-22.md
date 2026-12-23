# Engine recovery baseline

December 22, 2026 UTC. Two independent builds and runs measured the generated
Engine fixture on an Apple M4 Pro with macOS 27.2.1 and Rust 1.100.0. The source
revision was `3e05c3f6123c31a998af9f801d2f148ec4cda0e0`, which pairs the
merged milestone 5 engine with the restored benchmark tooling. The recovery
implementation is unchanged from main at `a8aa6c3`.

The compiler-audit harness times generated snapshot construction in a fresh
process. Valid inputs use strict mode. One-error inputs remove a semicolon
near the midpoint. Junk inputs insert 64 copies of `@ ` near the midpoint.
Dense inputs remove the semicolon at every `return x;`. The generator targets
a minimum size by adding whole declarations, so the table reports actual bytes.

| Case | Bytes | Run 1 median (ms) | Run 2 median (ms) | Diagnostics | Logical work |
|---|---:|---:|---:|---:|---:|
| 64k-valid | 65,819 | 4.32 | 4.30 | 0 | 800,097 |
| 64k-one | 65,818 | 7.56 | 7.49 | 1 | 433,241 |
| 64k-junk | 65,947 | 7.64 | 7.72 | 25 | 435,036 |
| 64k-dense | 65,593 | 30.20 | 29.84 | 226 | 729,298 |
| 256k-valid | 262,289 | 15.63 | 15.88 | 0 | 3,167,727 |
| 256k-one | 262,288 | 26.38 | 26.98 | 1 | 1,899,653 |
| 256k-junk | 262,417 | 26.12 | 26.44 | 97 | 1,907,128 |
| 256k-dense | 261,397 | 115.96 | 116.23 | 892 | 3,102,877 |
| 1m-valid | 1,048,619 | 59.45 | 60.36 | 0 | 12,483,297 |
| 1m-one | 1,048,618 | 99.42 | 100.98 | 1 | 8,202,875 |
| 1m-junk | 1,048,747 | 100.20 | 101.40 | 3 | 8,207,993 |
| 1m-dense | 1,045,129 | 464.56 | 465.68 | 3,490 | 13,053,281 |

[Raw samples](engine-baseline-2026-12-22.json) retain 168 timed observations
and 24 checked warmups across the two runs. For each case, input hashes,
tree/diagnostic/recovery fingerprints, node and diagnostic counts, fallback
counts, and timed logical work agreed across both runs. Logical work describes
the counter for the named parser mode. Compare it within the same case and mode.

Both builds used Cargo's portable release profile with full LTO, the system
allocator, and empty target core flags and features. No PGO or optional scanners
were enabled. Timing excludes file I/O, tree export, fingerprinting, process
launch, and destruction. These results cover fresh whole-source snapshots.
Historical CSharp4 and Roslyn figures use different profiles and workloads.

## Reproduce

From the repository root with Python 3.12 or newer and Rust 1.100.0 installed:

```sh
python3 scripts/benchmark_recovery_speed.py \
  --baseline-revision 3e05c3f --toolchain 1.100.0 --report recovery-baseline-run1.json
python3 scripts/benchmark_recovery_speed.py \
  --baseline-revision 3e05c3f --toolchain 1.100.0 --report recovery-baseline-run2.json
```

Add `--offline` when the locked Cargo dependencies are cached. The driver
builds the selected revision from a Git archive, so working-tree edits and
untracked experiments stay out of the executable. It saves logs, inputs and
binaries under `target/recovery-audit/` and JSON reports under `target/reports/`.
The source tree, toolchain, input hashes, executable hash, per-process samples
and parsed output signatures are recorded in each report. Compare signatures
and work before comparing timings. Temporary source paths can affect executable
hashes across builds.

For a matched comparison, add `--candidate-revision <commit>`. Both revisions
must contain the Engine compiler-audit harness. The driver alternates the
order for each pair, checks output parity including warmups, and requires exact
timed logical-work equality when baseline work is stable. For variable baseline
work, the report records the allowed range and requires overlap. The optional
`--sizes 4m` runs the larger cases.

The raw evidence also includes a same-revision paired smoke run over all four
64 KiB cases. All 12 timed pairs passed the output and logical-work gates.

## Replay historical CSharp4 choice feedback

The [choice-feedback runner](../choice-feedback/run.py) applies the preserved
instrumentation patch to revision `536f73c62c82910421c9f2ac33c8d7f3a263f29f` in a
temporary checkout. A separate lockfile patch synchronizes the archived
workspace package versions without changing registry dependencies.

```sh
python3 docs/benchmarks/choice-feedback/run.py --toolchain 1.100.0
```

The replay matched 66 strict and recovery pairs. The report at
`target/reports/choice-feedback.json` contains corpus and build hashes and
decision counters for the instrumented build. The timing baseline above uses
the current generated Engine parser.
