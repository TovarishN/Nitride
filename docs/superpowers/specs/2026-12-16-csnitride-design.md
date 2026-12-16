# CSNitride: moving the C# parser out of Nitride

Status: draft for approval, December 16, 2026. Starts from Nitride `8682abf`
(PR 91 merged) and CSNitrogen `46f05b3`.

## Intent

The user asked to "move csharp parser out of nitride project, the project must
generate csharp extensions for zed and vscode plugin", and then decided:

- C# grammars stay in CSNitrogen, which gets no Rust code.
- A separate project, CSNitride, holds the C# Nitride server and "all
  optimizations and specific functions".

## Goals

- Nitride builds and passes its tests with no C# parser, C# functions or C#
  grammars inside it.
- CSNitride produces the same C# trees as Nitride `8682abf`, at the same speed.
- One documented command in CSNitride builds working Zed and VS Code extensions.

## Non-goals

- Changing any grammar, or parsing more C# than today.
- C# semantics: types, name binding or compilation.
- Compiled parsers for more C# versions. Only C# 4 has one today; the rest are
  loaded at run time. CSNitride makes adding them possible later.
- Publishing to the VS Code Marketplace, the Zed registry or crates.io.

It would be a failure if the trees matched but parsing became slower, or if
Nitride kept C# names under a "generic" label.

## Approaches considered

1. **A separate C# server (chosen).** Nitride gets an interface for outside Rust
   functions. The C# project links them into its own program. They stay direct
   native calls. The ordinary `nitride` program can no longer load C# grammars.
2. **WebAssembly plugins.** The ordinary `nitride` program would load the
   functions from a file. Rejected: they run constantly during parsing, and the
   editor server would need a WebAssembly runtime it leaves out today.
3. **Express the functions in the grammar language.** Rejected: it changes the
   grammars and Nitrogen as well.

For the location, the user chose a new repository over adding Rust to CSNitrogen.

## The three projects

| Project | Holds |
| --- | --- |
| CSNitrogen | C# grammars (the source of truth) and the .NET parser. Unchanged by this work. |
| Nitride | The engine, the interface for outside functions, the general extension generator. |
| CSNitride | C# functions and preprocessor, the C# program and server, C# tests and benchmarks, the C# extensions. |

## Nitride: the interface for outside functions

Today three things are closed lists in `nitride-core`: 16 scan functions and one
boundary function (`boundary.rs`), and the `csharpN` trivia policies
(`grammar.rs`, `preprocess.rs`). They become entries in a table the caller passes in:

```rust
pub struct Natives {
    pub scans: &'static [NativeScan],           // name, Rust path, function
    pub boundaries: &'static [NativeBoundary],  // name, Rust path, function
    pub trivia: &'static [Preprocessor],        // name, Rust path, function
}
```

- The name is what a grammar or `.nproj` writes. Generated parsers use the Rust
  path, so they call the function directly. Runtime-loaded languages use the
  function pointer.
- `TriviaPolicy::CSharp(u8)` becomes `Preprocessed(&'static Preprocessor)`,
  compared by name. Its whitespace and comment rules stay Nitrogen's.
- `Expr::Bounded` stores its function, as `Expr::Scan` already does, instead of
  looking it up by name during a parse.
- `Remembered::{LambdaArrow, TypeKeyword}` becomes a small numbered slot chosen
  by the scan. The number of slots stays fixed, so the parser's cost is the same.
- The `Preprocessed` and `Directive` result types stay in core, along with
  snapshot masking and re-masking after edits. Only the C# scanner moves.
- Preparation, code generation, runtime loading and the language server get
  variants that take `&Natives`. Existing functions keep their signatures and
  pass an empty table, so about 150 existing calls do not change.
- The table is passed explicitly. There is no global registry.
- An unknown name remains a located error, and lists the names that are available.

The server also gets **built-in languages**: a program can supply projects and
grammars embedded in the executable, loaded when a matching file first opens.
The existing `ProjectReader` already separates loading from the disk. On this
Mac, loading the C# 14 grammar and parsing a small file takes about 0.28 s in
total, so loading on first use is acceptable.

## CSNitride

```
CSNitride/
  crates/csnitride-natives/   scan functions, preprocessor, the Natives table
  crates/csnitride/           library, `csnitride` program, build script
  languages/csharp/           vendored grammars, 20 profiles, provenance.json
  languages/csharp4/          the older pinned snapshot and its Mono corpus
  fixtures/  scripts/  editors/  docs/  .github/workflows/
```

- **Dependency on Nitride:** Cargo git dependencies pinned to one commit. A
  documented Cargo override uses a local Nitride checkout during development.
- **Grammars:** a byte-for-byte copy from a CSNitrogen commit, as now.
  `vendor_csharp.py` and `provenance.json` move with them, keep the same hashes,
  and CI keeps running `--check`. A copy keeps the build self-contained and
  supplies the `trivia csharpN;` line that CSNitrogen's own projects lack. The
  copying therefore continues, but no longer touches the engine.
- **Program:** `csnitride parse <version|project> <files>` prints the same
  observations as `nitride parse`. `csnitride lsp` is Nitride's server plus the
  C# functions and built-in C# languages.
- **Working on CSNitrogen's grammars:** ordinary `nitride` will report the C#
  functions as unknown there. Set `nitride.server.path` to `csnitride` in that
  workspace. `eng/nitride-parity` takes a program path, so it is given
  `csnitride` too.
- **Licence:** MIT, like Nitride. The Mono corpus keeps its own licence files.

## Extensions

Nitride gets a general command, `nitride extension`. It reads a small
description (name, file types, server program, settings, optional Tree-sitter
grammar and queries) and writes a VS Code and a Zed extension. Nitride's own two
hand-written extensions stay as they are.

CSNitride wraps it in one command: `python3 scripts/build_extensions.py`. It
builds the optimized server, generates both extensions, packages the VSIX and
compiles the Zed extension.

| | VS Code | Zed |
| --- | --- | --- |
| Server | Bundled in the VSIX | Found on PATH, or set in settings |
| Files | `.cs`, through VS Code's own `csharp` language | `.cs` |
| Highlighting | VS Code's C# colours plus the server's tokens | Pinned `tree-sitter-c-sharp` |

- C# 14 is the default for `.cs`. A setting selects another version.
- `.csharp1` to `.csharp15` and the variant suffixes keep selecting their version.
- The extension provides diagnostics, outline, folding, selection and highlighting.
- With Microsoft's C# extension also on, some syntax errors and outline entries
  can appear twice. The README says how to turn either one off.
- In Zed, the server also attaches to the `CSharp` language from Zed's C#
  extension, because only one extension can own `.cs`. LoomCAD's extension
  already attaches to another extension's language.
- Checked in Zed 1.32.0 on 2026-12-16, in a separate profile. With Zed's C#
  extension on, its `CSharp` language keeps `.cs`, and the server runs there and
  on our own language for `.csharp14`. With it off, our language owns `.cs`. So
  the Zed extension declares its own language for every file type and attaches
  the server to both languages. If the C# extension's own server crashes at
  startup, Zed also closes files on ours; turning that server off avoids it.

## Tests and CI

- **Move to CSNitride:** C# profile, corpus, scan, preprocessing and scaling
  tests; C# recovery fixtures; `csharp4` references; Roslyn comparison tools; C#
  benchmarks.
- **Stay in Nitride on another grammar:** ten `nitride-cli` test files use C# 4 to
  test the engine: recovery, incremental parsing, shared and generated syntax,
  lexers and profiling. So do `nitride-codegen/tests/runtime.rs`, the fuzz target
  and release training. A small new test grammar covers the same features:
  generics against comparisons, casts, deep nesting, shared prefixes, queries,
  scan functions and a preprocessor. Before a C# engine test leaves, its
  behaviour has a passing Nitride test.
- **CSNitride CI:** formatting, lints, tests on Linux, Windows and macOS, the
  provenance check, and building both extensions.
- **Profile-guided builds:** CSNitride trains on C# sources. Nitride trains on its
  own languages.
- Archived benchmark reports in Nitride stay unchanged as history; CI checks
  their hashes.

## Order of work

Each step leaves both projects' tests passing.

1. **Baseline.** Record trees for every profile over the corpora, and speed, from
   `8682abf`.
2. **Interface (Nitride).** Add `Natives`. C# is still inside, but goes through
   the interface.
3. **CSNitride.** Functions, grammars, program, server and tests. Compare its
   trees and speed with the baseline.
4. **Extensions.** The Zed `.cs` check, then the generator and the C# command.
   Build both and load them in the editors.
5. **Removal (Nitride).** Replacement engine tests first, then delete C#, update
   the docs, changelog and `CLAUDE.md`. CSNitride moves to that commit.

Removing `--parse-csharp4`, `TriviaPolicy::CSharp` and the C# languages breaks
compatibility, so Nitride's next release must be a new minor version.

## Done means

- A search of Nitride's crates, scripts, workflows and languages finds no C#
  parser support. Nitrogen's C# semantic members in `.ngr` files, the .NET
  reference tools for other languages, and archived reports remain.
- Trees are identical to the baseline for every profile and corpus file, including
  rejected files' errors and recovered trees.
- C# parsing speed is within 2% of the baseline median, for full parses and
  edits, with the same build settings.
- Both extensions build with the one command, and each opens a `.cs` file with
  working diagnostics and outline in its editor.

## Safeguards

- Work happens in separate worktrees. The user's untracked files, the
  `gifted-banach-b0a806` worktree, `editors/zed/grammars` and `~/work/Nitrogen`
  are not touched, and CSNitrogen is only read.
- Creating the GitHub repository, every commit, push, PR and merge, and anything
  published waits for the user's approval of that step.

## Calls made here, not by the user

- Vendored grammar copies, rather than a Git submodule.
- The older `csharp4` snapshot moves too, because tests and benchmarks pin it.
- The extension generator is general and lives in Nitride.
- C# 14 as the default version for `.cs`, and the 2% speed limit.
- An explicit function table, rather than a global registry.

## Left to the builder

Exact names and signatures, the description file's format, how the test grammar is
split into modules, and which helper scripts are merged or dropped.
