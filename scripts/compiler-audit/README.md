# Compiler optimization audit

Run from the repository root:

```powershell
rustup component add llvm-tools-preview
node scripts/compiler-audit/run.mjs
node scripts/compiler-audit/summarize.mjs # Windows x86-64 report and flag verification.
```

This standalone Cargo workspace takes the compiled Engine test language from
`crates/nitride-engine-fixture`, links only the parser and JSON reporting dependencies, and
uses the ordinary allocator. It does not load the CLI's WebAssembly runtime.
Its release profile matches the parser-relevant workspace settings: level 3
(Cargo's release default), full LTO, one codegen unit, and aborting panics.
Symbols are retained to help inspection.

The runner clears inherited Rust flag variables, records verbose build logs,
and compares portable, native CPU, portable PGO and native CPU plus PGO builds.
PGO requires the LLVM tools matching the active Rust toolchain. It trains on
separate 64 KiB valid/one-error/junk/dense inputs from the same generator family.
It measures five fresh processes for every case/build, rotating and reversing
build order after one unrecorded run. Timings exclude source reading, tree
export, fingerprinting, process startup and destruction. All emitted samples,
input and executable hashes, compiler identity and CPU are saved in
`target/reports/compiler-optimization-audit.json`. Build logs, generated inputs, profiles
and binaries stay under ignored `target/compiler-audit/`.

Every run fingerprints the full materialized tree, labeled edges, diagnostics
and recovery records outside the timed region. Any cross-build or repeat-run
mismatch makes the runner fail. This is a compiler-configuration equivalence
check, not an independent parser correctness oracle or exhaustive corpus test.
Logical work is reported but not used as a fingerprint: dense recovery already
has documented variable work counts.

The portable training profile is applied to both PGO variants. Training also
executes the harness's export and fingerprint validation. These measurements
are evidence for this harness and generated parser; production PGO should train
the actual deployed executable on its own representative workloads.

To inspect generated assembly after measuring (avoid compiling during timings):

```powershell
$env:RUSTFLAGS = '' # Use '-Ctarget-cpu=native' for the native build.
Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
cargo rustc --offline --release --manifest-path scripts/compiler-audit/Cargo.toml --target x86_64-pc-windows-msvc --target-dir target/compiler-audit/portable -- --emit=asm,link '-Cremark=loop-vectorize slp-vectorizer'
```

Pass the resulting `.s` file in the target's `release/deps` directory to
`node scripts/compiler-audit/inspect.mjs <file.s>`. The inspection script counts
static instruction sites within Windows `.seh_proc` blocks, including vector
register use, moves and selected packed comparison instructions. These are not
runtime samples or proof of vectorized token recognition. Inlined operations
are attributed to their enclosing function. Optimization remarks without debug
information may omit source locations.

Native CPU builds may require instruction sets absent from other machines.
The audit does not change production compilation defaults. PGO data is specific
to the source, compiler and training workloads; regenerate it after changes.

## ASCII runs

Generated lexical scanners always batch proven repeated one-byte ASCII traces,
so `nitride-core/ascii-runs` no longer changes anything. The optional
`nitride-core/simd-ascii-runs` Cargo feature includes scalar batching and adds
runtime AVX2 detection on x86-64; unsupported CPUs and other
architectures keep scalar scanning. It does not require a native CPU build or
change interpreted/incremental parsing into generated parsing.

## Apple Silicon reassessment

The [October 30 assessment](../../docs/benchmarks/compiler/compiler-assessment-2026-10-30.md)
compares fresh M4 Pro PGO/ASCII-batching runs with Nitrogen and Roslyn. The
explicit SIMD classifier is AVX2-only: on ARM64 the feature measures scalar
batching. A NEON classifier is a proposed follow-up, with no measured speedup.

Use a new output directory when changing source, compiler or training. The
runner accepts output/report paths so the Windows evidence stays intact:

```sh
NITRIDE_AUDIT_OUT=target/compiler-audit-macos \
NITRIDE_AUDIT_REPORT=target/reports/compiler-optimization-macos.json \
NITRIDE_LLVM_BIN=/opt/homebrew/opt/llvm/bin \
NITRIDE_AUDIT_ASCII=1 node scripts/compiler-audit/run.mjs
```

`NITRIDE_LLVM_BIN` is optional when Rust's bundled LLVM tools are installed.
Use tools compatible with rustc's LLVM profile format; this run used rustc
LLVM 23.1.3 and Homebrew `llvm-profdata` 23.1.4. `NITRIDE_AUDIT_ASCII=1` adds
feature-enabled and feature-enabled PGO builds, a separate feature-enabled
training profile, and the 1 MiB string case. It does not add NEON code.
`NITRIDE_AUDIT_REUSE_PROFILE=1` reuses the existing base training profile only;
use it solely when the source, toolchain and training inputs are unchanged.

The C# builds of this audit, with the Nitrogen and Roslyn comparisons, moved to
[CSNitride](https://github.com/TovarishN/CSNitride). The scripts that wrote the
archived C# and scanner reports are in this repository's history before that move.
