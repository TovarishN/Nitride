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

Formal gate: in progress. Do not equate the smoke matrix with 100 measured
edits per scenario.
