# Semantic optimization vertical slice

Base 6ced621, local codex/semantic-optimizer branch. Open Brain unavailable;
current source is authoritative. Preserve primary checkout.

| Milestone | Acceptance |
|---|---|
| M1 | Conservative finite-f64 interval proof over checked numeric plans, explicit unknown, output range certificates, edge and negative tests. |
| M2 | Generate general, domain-pruned and range-specialized output-only plans; strict tie-safe min/max, source evidence, dead-code removal only with whole-program finite proof, reusable liveness registers, static Pareto metrics. |
| M3 | Reusable Rust and standalone C# execution, guarded domain selection and unrestricted checked fallback, deterministic weighted selection, empirical workload-local calibration. |
| M4 | Gravity checked graph and C# parity, boundary/error/overlap tests, local evidence and docs, full Rust tests/lint, clean milestone commits. |

The optimizer does not invent unrestricted algebraic equations, reassociate
floating-point expressions or infer real-world correctness. The output-only
ABI deliberately does not promise HIR trace identity. Outside a certified
domain the general plan preserves checked failure identity/order. Resource
metrics and sampled timing are distinct; no real simulator integration.

## Completion ledger

- M1: `9093f87` — finite interval proof, unknowns, randomized corner tests.
- M2: `9767d26` — pruned and range-specialized variants, strict tie
  selection, register liveness, source evidence and Pareto selection.
- M3: `f8ea984` — checked reusable Rust evaluation, standalone C# emissions,
  guarded fallback and deterministic weighted/empirical preferences.
- M4: Gravity derives 8/7/4-op general/pruned/specialized variants, 3/3/2
  scratch registers, static output bound ±2.25; 4,096 domain and 4,096
  fallback rows matched original checked graph in Rust and emitted C#.
  64 generated DAGs × 32 rows × three variants verify register reuse.
  Unproven domains, first unused overflow identity, signed-zero ties,
  overlapping buffers, unchanged outputs and recovery verified. Local arm64
  release median/256 rows: 5708/5625/3792 ns (direct candidate, five rounds,
  Rust 1.99.1; not a speed gate or dispatch/simulator benchmark). .NET 8.0.410
  build 0 warnings/errors. Final offline workspace 1,034 passed, 0 failed,
  3 ignored; fmt, diff check and all-feature/all-target Clippy (Rust 1.101.0,
  existing collapsible_if allowance) passed. Local commits, no hosted CI.
