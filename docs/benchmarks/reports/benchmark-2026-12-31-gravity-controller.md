# Gravity runtime numeric controller — December 31, 2026

[Raw machine-readable measurements](benchmark-2026-12-31-gravity-controller.json).
The [example](../../../examples/gravity-controller/README.md) compiles two files,
checks six nominally typed runtime inputs and runs a bounded PD control kernel.
The Rust benchmark compares 1,024 varying input sets against the independent
Nitride interpreter and one million against the equivalent handwritten
formula. C# compares both generated methods against handwritten C# bitwise on
every one of one million input sets. Checksum across all measured runs is
5973374. Tests exercise invalid input, overflow, cache recovery, missing
bindings, signed-zero changes, nominal units and unchanged-input skipping.
No actual physics step is included.

Local arm64 macOS; Rust 1.99.1 release, .NET SDK 8.0.410 Release (net8.0).

| Mode | Milliseconds per million calls | Steady-state allocations |
|---|---:|---:|
| Rust cached | 25.94 (one measured run) | 0 allocation/reallocation calls |
| C# cached + trace | 99.52 / 20.56 / 20.56 | 0 bytes on calling thread |
| C# direct checked | 8.09 / 8.11 / 7.89 | 0 bytes on calling thread |
| Handwritten C# | 5.27 / 5.26 / 5.26 | 0 bytes on calling thread |

These are exploratory samples inclusive of input construction and checksum.
The C# cached first pair reflects substantial warmup variability (tiered JIT
or machine conditions were not separately isolated); all results are retained.
The direct checked emitter takes about 1.5x handwritten C# elapsed time on the
median of three samples. Handwritten code does not perform equivalent finite
validation, so this is not a like-for-like evaluation of validation overhead.
For tiny frequently changing kernels, direct code is preferable. Dependency
caching is useful for incremental work, but speedup on larger or more expensive
kernels remains to be demonstrated. Rust and C# allocation metrics use different
instrumentation. The allocation result does not cover compilation, errors or
initialization.

Repeat with `python3 scripts/benchmark_gravity_controller.py --sdk-version 8.0.410`.
The driver uses an offline Cargo build and no NuGet package sources.
