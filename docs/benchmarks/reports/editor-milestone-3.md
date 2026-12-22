# Background syntax projection and narrower editor invalidation

Measured on Apple M4 Pro with Rust 1.99.1. Both executables used the release
profile and disabled default features. The baseline was `0ef99f3`. The
candidate contained the milestone 3 working tree.

Each case ran five fresh process pairs, alternating executable order.
Each process discarded its first sample for each workload. The table reports
medians over the remaining 15 samples per variant. Times include native LSP
transport and local client framing. They exclude editor rendering.

| Workload | Projection or reload, ms before → after | Unrelated reply, ms before → after |
|---|---:|---:|
| 256 KiB projection, request-only buffer | 0.273 → 0.278 | 0.278 → 0.091 |
| 256 KiB projection, matching editor snapshot | 0.273 → 0.239 | 0.277 → 0.093 |
| 4 MiB projection, request-only buffer | 3.616 → 3.625 | 3.632 → 0.983 |
| 4 MiB projection, matching editor snapshot | 3.644 → 3.153 | 3.651 → 1.034 |
| One grammar edit with eight unrelated documents open | 4.577 → 1.895 | — |

The unrelated request followed the projection request in the same stdio batch.
It received a reply first in 60 of 60 candidate samples and zero of 60
baseline samples. Every projection returned the expected original byte span,
rule name and replacement. When one grammar changed, both builds published
diagnostics for its program. The candidate published zero diagnostics for the
eight unchanged neighbor documents, compared with eight publications per
reload on the baseline. The reload timer includes a workspace-symbol freshness
barrier, which expedites pending analysis.

Request-only projection latency stayed close to baseline on this fixture.
A matching snapshot saved parse work and still required materializing and
walking the tree. Inputs used a long repeated literal plus one rewritten token.
Dense rewrites, malformed host files, and GUI latency require separate
measurements.

Build each revision from its own checkout with the same toolchain and retain the
executables under different paths.

```sh
cargo build --locked --release --no-default-features -p nitride-cli --bin nitride
python3 scripts/benchmark_editor_projection.py \
  --before path/to/baseline/nitride --after path/to/candidate/nitride \
  --output target/reports/editor-milestone-3.json \
  --build-description 'Rust release, no default features'
```

The report records binary hashes, input and reply fingerprints, diagnostic
counts, response ordering and raw timings. Run the benchmark with other builds
and tests idle.
