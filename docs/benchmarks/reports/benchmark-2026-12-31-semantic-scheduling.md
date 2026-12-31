# Semantic execution scheduling — 2026-12-31

Local arm64 macOS release build; no hosted or cross-platform claim.
Run from the repository root:

```sh
NITRIDE_SCHEDULE_BENCH=1 cargo run --release --offline --locked -p nitride-gravity-controller
```

400 distinct checked Angle declarations depend on target; a damper
expression depends on damping and velocity. The optimized plan retains
1,604 HIR slots; only two depend on velocity. Two outputs are published.
20,000 warm evaluations per trial; three alternating-order trials for
each mode; zero allocations in each timed interval. Sparse changes
velocity, dense changes velocity and target (most iterations).
Construction/compilation is excluded.

| Workload | Scan median | Sparse median | Ratio (scan/sparse) |
|---|---:|---:|---:|
| Velocity only | 11.399 ms | 0.444 ms | 25.68x |
| Velocity and target | 34.471 ms | 34.724 ms | 0.993x |

Raw elapsed nanoseconds:

| Workload | Scan | Sparse |
|---|---|---|
| Velocity only | 12223916, 11398833, 11027000 | 443875, 443792, 446583 |
| Velocity and target | 34288416, 34470875, 34789208 | 34724209, 34903000, 34054584 |

Checksums 74983.75 in all trials (damper output). Independent original
graph evaluation, scan and sparse outputs agree bitwise in differential
tests, including both outputs, signed zero, nonfinite failures, all trace
slots and cold recovery. The synthetic workload favors sparse
dependencies and is not a measured Gravity simulator speedup. Dense
updates use the scan fallback. Selection remains explicit and default
execution is unchanged.
