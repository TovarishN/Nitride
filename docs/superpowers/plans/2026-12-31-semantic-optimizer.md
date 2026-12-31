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
