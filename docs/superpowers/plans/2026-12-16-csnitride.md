# CSNitride Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move Nitride's C# parser into a separate project, CSNitride, with the same trees and speed, and generate C# extensions for Zed and VS Code from it.

**Architecture:** Nitride gains a `Natives` table through which an outside crate supplies scan functions, boundary functions and preprocessors. CSNitride links its C# functions into its own program and server. Nitride then drops C# and tests its engine on a small fixture language that uses the same interface.

**Tech Stack:** Rust 2024 (minimum 1.85), Python 3.12 scripts, TypeScript with `vscode-languageclient`, `zed_extension_api`, Tree-sitter C# queries.

**Spec:** `docs/superpowers/specs/2026-12-16-csnitride-design.md`

## Global Constraints

- Baseline: Nitride `8682abf`, CSNitrogen `46f05b3`.
- Trees are identical to the baseline for every profile and corpus file, including errors and recovered trees.
- C# parsing speed is within 2% of the baseline median, for full parses and edits, with the same build settings.
- Grammar bytes never change; `vendor_csharp.py --check` passes wherever the grammars live.
- The table is passed explicitly. There is no global registry.
- C# 14 is the default version for `.cs`.
- CSNitrogen and `~/work/Nitrogen` are only read. Never touch `editors/zed/grammars`, the `gifted-banach-b0a806` worktree or the user's untracked files; stage files by name.
- Nitride work happens in a worktree on branch `csnitride-interface`; CSNitride is a new local repository at `~/work/CSNitride`.
- Local commits on those two branches are covered by approval of this plan. Creating the GitHub repository, pushing, opening or merging a PR, and publishing each need the user's approval.
- Known failures on this Mac, passing in CI: `discovers_signed_grammars`, `repo_manifest_loads`.

## Review Focus

1. A grammar names a function the program does not have (CSNitrogen opened with ordinary `nitride`): a located error that lists the available names, or says there are none. Test in Task 2.
2. Two scans that share a remembered slot: the second must never receive the first one's answer. Test in Task 1.
3. A workspace declares its own C# languages (the CSNitrogen checkout): they win over the built-in ones, and edits to them apply. Test in Task 4.
4. An unknown or misspelled language version in settings: the server keeps working on C# 14 and says what is valid. Test in Task 6.
5. No `csnitride` on PATH in Zed, or a path with spaces: a message that names the setting to change; spaces work. Tests in Tasks 8 and 9.

## Files

**Nitride**

| File | Role |
| --- | --- |
| `crates/nitride-core/src/natives.rs` (new) | `Natives`, its entry types and lookups |
| `crates/nitride-core/src/boundary.rs` | Keeps `Text`, `Finder`, `ScanFinder`, `Remembered`, `INSIDE`; C# leaves in Task 11 |
| `crates/nitride-core/src/{grammar,preprocess}.rs` | Policy `Preprocessed`; result types stay, the C# scanner leaves in Task 11 |
| `crates/nitride-{prepare,codegen,lsp}/src` | `_in` variants that take `&Natives` |
| `crates/nitride-engine-fixture/` (new) | Functions for the test language `languages/engine` |
| `crates/nitride/src/observe.rs` (new, feature `observe`) | Parse and recovery observations, shared by both programs |
| `crates/nitride-extension/` (new) | The extension generator and its templates |

**CSNitride**

| File | Role |
| --- | --- |
| `crates/csnitride-natives/src/{scan,boundary,preprocess}.rs`, `lib.rs` | Moved C# functions; `pub static NATIVES` |
| `crates/csnitride/` | Library, `csnitride` program, embedded languages, build script |
| `crates/csnitride-tools/` | Profiler and compiler-audit programs |
| `languages/`, `fixtures/` | Moved unchanged |
| `editors/extension.json`, `editors/queries/` | Extension description and Zed queries |
| `scripts/build_extensions.py` | The one documented command |

---

### Task 1: Core interface

**Files:**
- Create: `crates/nitride-core/src/natives.rs`
- Modify: `crates/nitride-core/src/{lib,grammar,boundary,preprocess,parser}.rs`, `parser/shared/{recognize,snapshot}.rs`, `syntax/text.rs`
- Test: `crates/nitride-core/tests/natives.rs`

**Interfaces, produced:**

```rust
pub struct NativeScan { pub name: &'static str, pub path: &'static str, pub find: ScanFinder }
pub struct NativeBoundary { pub name: &'static str, pub path: &'static str, pub find: Finder }
pub struct Preprocessor {
    pub name: &'static str,
    pub path: &'static str,
    pub run: fn(source: &str, symbols: &[&str]) -> Preprocessed,
}
#[derive(Clone, Copy)]
pub struct Natives {
    pub scans: &'static [NativeScan],
    pub boundaries: &'static [NativeBoundary],
    pub trivia: &'static [Preprocessor],
}
impl Natives {
    pub const NONE: Natives;
    pub fn scan(&self, name: &str) -> Option<&'static NativeScan>;
    pub fn boundary(&self, name: &str) -> Option<&'static NativeBoundary>;
    /// `nitrogen`, `json`, or a preprocessor's name.
    pub fn trivia(&self, name: &str) -> Option<TriviaPolicy>;
    pub fn trivia_names(&self) -> String; // "nitrogen, json, csharp1, ..."
}
pub struct Remembered(pub u8); // Remembered::SLOTS == 2
```

`TriviaPolicy::Preprocessed(&'static Preprocessor)` is added; equality and hashing use `name`. `Expr::Bounded` gains `find: Finder`. Until Task 11, `nitride_core::csharp::NATIVES` lists the existing C# functions through these types, and `TriviaPolicy::CSharp` is gone.

- [ ] **Step 1:** Write failing tests `lookups_find_entries_by_name`, `none_has_only_the_plain_policies`, `policies_compare_by_name`, and `bounded_calls_its_own_function` (a hand-written `Language` whose `find` ends at `}`).
- [ ] **Step 2:** Write `a_slot_never_answers_for_another_scan`: two scans use slots 0 and 1 at one position and return different ends; a scan whose slot is `>= SLOTS` runs uncached and is still right.
- [ ] **Step 3:** Run `cargo test -p nitride-core --test natives`. Expected: does not compile.
- [ ] **Step 4:** Implement the types. `snapshot.rs` tests for `Preprocessed(_)` where it tested `CSharp(_)`; `for_trivia` calls `run`.
- [ ] **Step 5:** Run `cargo test -p nitride-core`. Expected: all pass, with the existing C# scan and preprocessing tests' assertions unchanged.
- [ ] **Step 6:** Commit "Describe host scans and preprocessing as a table".

### Task 2: Preparation, code generation and runtime loading

**Files:**
- Modify: `crates/nitride-prepare/src/{lib,project,nproj,normalize,functions,lexical}.rs`, `crates/nitride-codegen/src/{lib,syntax,runtime}.rs`, `crates/nitride/src/build.rs`
- Create: `crates/nitride-engine-fixture/{Cargo.toml,src/lib.rs}`, `languages/engine/{Engine.ngr,Engine.nproj,sample.engine}`
- Test: `crates/nitride-codegen/tests/natives.rs`

**Interfaces, produced:** each existing function keeps its signature; the new one takes the table last.

```rust
nitride_prepare::prepare_project_in(path: &Path, reader: &dyn ProjectReader, natives: &Natives) -> Result<PreparedProject, PrepareError>
nitride_prepare::read_language_in(project: &Source, exists: &dyn Fn(&Path) -> bool, natives: &Natives)
nitride_prepare::Catalog::{prepare_all_in, prepare_tolerant_all_in}(.., natives: &Natives)
nitride_codegen::generate_in(json: &str, natives: &Natives) -> Result<String, String>
nitride_codegen::LoadedLanguage::load_in(json: &str, natives: &Natives) -> Result<LoadedLanguage, String>
nitride::build::compile_project_in(project: impl AsRef<Path>, output: &str, natives: &Natives) -> Result<PathBuf, BuildError>
nitride_engine_fixture::NATIVES: Natives // scan Engine.FindArrow, boundary Engine.FindHoleEnd, trivia engine
```

During Tasks 2 to 10 the old signatures pass `nitride_core::csharp::NATIVES`, so C# still works inside Nitride. Task 11 changes that to `Natives::NONE`.

- [ ] **Step 1:** Write `Engine.ngr`, a small brace language with classes, methods, Pratt expressions, generics against `<`, casts against parentheses, lambdas behind `scan`, interpolated strings behind `bounded`, a query form and a context flag; and its three functions. `engine` preprocesses `#if NAME` / `#endif` lines.
- [ ] **Step 2:** Write failing tests: `a_generated_parser_calls_the_native_path` (output contains `nitride_engine_fixture::find_arrow`), `loaded_and_generated_languages_build_the_same_tree` (on `sample.engine`), `directives_are_masked_and_spans_kept`.
- [ ] **Step 3:** Write `an_unknown_function_lists_what_is_available`. With `NATIVES` minus the arrow the message ends `(available: none)`; with a different scan registered it lists that name. Same checks for an unknown boundary and trivia name.
- [ ] **Step 4:** Run `cargo test -p nitride-codegen --test natives`. Expected: does not compile.
- [ ] **Step 5:** Implement. Pass `&Natives` down; add no static or thread-local.
- [ ] **Step 6:** Run `cargo test --workspace --locked`. Expected: only the two known failures.
- [ ] **Step 7:** Commit "Accept host scans and preprocessing from outside Nitride".

### Task 3: Shared observations and profiler

**Files:**
- Create: `crates/nitride/src/observe.rs`
- Modify: `crates/nitride/{Cargo.toml,src/lib.rs}`, `crates/nitride-cli/src/{lib,project,recovery}.rs`, `crates/nitride-cli/src/bin/profile.rs` (body moves to `crates/nitride-cli/src/profile.rs`)

**Interfaces, produced:**

```rust
nitride::observe::syntax_observe(language: &Language<'_>, source: &str) -> Value
nitride::observe::recovery_observe(language: &'static Language<'static>, source: &str) -> Value
nitride::observe::parse_project_in(project: &Path, sources: &[String], reader: &dyn ProjectReader, natives: &Natives) -> Result<Vec<Value>, String>
nitride_cli::profile::run(extra: &[ProfileLanguage]) -> ExitCode
pub struct ProfileLanguage { pub name: &'static str, pub language: &'static Language<'static>, pub lexers: &'static Lexers, pub parser: &'static Parser }
```

Use the existing static types of `LEXERS` and `PARSER` for the last two fields.

- [ ] **Step 1:** Save `nitride parse`, `--parse-csharp4`, `--recover-batch` and `nitride-profile --snapshot csharp4` output for `gtest-linq-01.cs` from the baseline binary.
- [ ] **Step 2:** Move the functions; `nitride-cli` re-exports them, so its tests do not change.
- [ ] **Step 3:** Compare the new output with step 1, ignoring timing fields. Expected: equal.
- [ ] **Step 4:** Run `cargo test -p nitride-cli -p nitride --all-features`. Expected: pass.
- [ ] **Step 5:** Commit "Share parse observations and the profiler as libraries".

### Task 4: Server with outside functions and built-in languages

**Files:**
- Modify: `crates/nitride-lsp/src/{lib,server,registry,manifest,analysis,background}.rs`
- Test: `crates/nitride-lsp/tests/builtin.rs`

**Interfaces, produced:**

```rust
pub struct BuiltinLanguage { pub name: &'static str, pub project: &'static str /* virtual path */, pub extensions: &'static [&'static str] }
pub struct Builtins {
    pub languages: &'static [BuiltinLanguage],
    pub files: &'static [(&'static str, &'static str)], // virtual path, text
    /// The suffix that follows the `languageVersion` option, and its default.
    pub versioned: Option<(&'static str, &'static str)>, // (".cs", "CSharp14")
}
// The three test helpers that build ServeOptions add `..Default::default()`.
pub struct ServeOptions { pub debounce: Duration, pub natives: Natives, pub builtins: Option<&'static Builtins> }
```

`initializationOptions.languageVersion` names a built-in language. `Registry::for_path` order: workspace languages, signed languages, built-ins. A built-in is prepared when a document first needs it, on the background worker.

- [ ] **Step 1:** Write failing tests with the Engine fixture as a built-in: `a_builtin_language_serves_a_file_without_a_workspace`, `builtins_load_on_first_use` (no preparation after `initialize` alone), `the_version_option_selects_the_language`.
- [ ] **Step 2:** Write `workspace_languages_win_over_builtins`: a workspace `.nproj` claims the same suffix with a changed grammar; the document follows it, also after the grammar is edited.
- [ ] **Step 3:** Write `an_unknown_version_keeps_the_default_and_warns`: the server sends one `window/showMessage` that lists the valid names, and the document is still analysed.
- [ ] **Step 4:** Run `cargo test -p nitride-lsp --test builtin`. Expected: fail. Implement, then expected: pass.
- [ ] **Step 5:** Run `cargo test -p nitride-lsp` and `cargo test -p nitride-cli --test lsp_binary`. Expected: pass except the known failures.
- [ ] **Step 6:** Commit "Serve built-in languages and outside functions".

### Task 5: Baseline and comparison tool

**Files:**
- Create: `~/work/CSNitride/scripts/compare_baseline.py`, `~/work/CSNitride/fixtures/baseline/{manifest.json,trees.json}`

**Interfaces, produced:** `python3 scripts/compare_baseline.py record|check --program PATH`. Programs are run as `PROGRAM parse PROJECT FILE` for strict trees, and through the audit harness for recovered trees.

- [ ] **Step 1:** Build the baseline programs from `8682abf` outside both repositories: `nitride`, `nitride-profile` and `nitride-compiler-audit`.
- [ ] **Step 2:** `record` writes a SHA-256 of the observation, without timing fields, for all 20 profiles over: the `csharp4` Mono corpus, CSNitrogen's `tests/Corpus` at `46f05b3`, the sources in `csharp_profiles.rs`, and one damaged copy of each file (its middle token removed). `manifest.json` names the two commits and each input's hash. CSNitrogen's corpus is read from the commit and not copied.
- [ ] **Step 3:** Run `check` with the baseline program. Expected: `0 differences`. Run it with a changed input. Expected: that file is named and the exit status is 1.
- [ ] **Step 4:** Record speed with `compare_parser_builds.py` and `compare_parser_edits.py`, baseline against itself, 9 rounds, to learn the noise level.
- [ ] **Step 5:** Commit in CSNitride: "Record the Nitride baseline".

### Task 6: CSNitride program and server

**Files:**
- Create: `Cargo.toml`, `LICENSE`, `.gitattributes`, `README.md`, `CLAUDE.md`, `crates/csnitride-natives/**`, `crates/csnitride/**`, `crates/csnitride-tools/**`
- Copy unchanged: `languages/csharp`, `languages/csharp4`, `scripts/vendor_csharp.py` (adjusted only for the new root)
- Test: `crates/csnitride/tests/{profiles,csharp4,lsp}.rs`

**Interfaces:** consumes Tasks 1 to 4. Produces `csnitride_natives::NATIVES`, `csnitride::{BUILTINS, csharp4}`, and the program:

```
csnitride parse <version|project.nproj> <file>...
csnitride recover <version|project.nproj> <file>...
csnitride lsp
csnitride --version
```

Nitride is a Git dependency pinned by `rev`. During development an untracked `.cargo/config.toml` patches it to the Nitride worktree; the README documents this.

- [ ] **Step 1:** Copy `languages/` and `.gitattributes`. Run `python3 scripts/vendor_csharp.py --check`. Expected: no output, exit 0, with `provenance.json` unchanged.
- [ ] **Step 2:** Move the C# functions and their unit tests from `boundary.rs` and `preprocess.rs`. `NATIVES` has the 16 scans, 1 boundary and `csharp1` to `csharp15`, under their existing names.
- [ ] **Step 3:** Write failing tests: the moved `csharp_profiles.rs` and `csharp4.rs` tests, `version_names_ignore_case` (`csharp14`, `CSharp14`, `14`), `an_unknown_version_lists_the_versions`, and `the_server_parses_cs_as_csharp14` (a `record` with a missing `;` gives exactly one diagnostic).
- [ ] **Step 4:** Implement the crates. The build script generates the embedded file table from `provenance.json` and compiles `csharp4` with `compile_project_in`.
- [ ] **Step 5:** Run `cargo test --workspace`. Expected: pass.
- [ ] **Step 6:** Run `compare_baseline.py check --program target/release/csnitride`. Expected: `0 differences`.
- [ ] **Step 7:** Compare speed with the baseline, 9 rounds. Expected: every median within 2%. If not, stop and find the cause before going on.
- [ ] **Step 8:** Commit "Add the C# parser, program and server".

### Task 7: C# tests, tools and CI in CSNitride

**Files:**
- Move: the C# parts of `fixtures/`, `scripts/csharp4_*.py`, `csharp_inventory.py`, `compare_parser_*.py`, `scripts/compiler-audit`, the C# cases of the recovery and benchmark scripts, the Roslyn and C# 4 modes of `tools/Nitride.Reference` and `tools/Nitride.RecoveryReference`
- Create: `.github/workflows/ci.yml`, `scripts/pgo.py`

- [ ] **Step 1:** Copy each C# assertion from the ten `nitride-cli` test files into `crates/csnitride/tests/`, under the same test names. List each moved test in the shared notes with its future Nitride counterpart; Task 11 uses that list.
- [ ] **Step 2:** Split `fixtures/recovery/manifest.json`: entries whose `profile` is `csharp4` go to CSNitride with their hashes unchanged. Expected: the two files' entry counts add up to the original.
- [ ] **Step 3:** `scripts/pgo.py` trains on C# sources using Nitride's `pgo_generated.py` approach, and prints the binary's path last.
- [ ] **Step 4:** Write `ci.yml`: format, clippy with `-D warnings`, tests on `ubuntu-24.04`, `windows-2025` and `macos-15`, `vendor_csharp.py --check`, `compare_baseline.py check`, and both extension builds.
- [ ] **Step 5:** Run every `ci.yml` command locally that this Mac can run. Expected: pass.
- [ ] **Step 6:** Commit "Move C# tests, benchmarks and CI".

### Task 8: Zed check for `.cs`

A short experiment before the generator depends on the answer. Nothing from it is kept except the result.

- [ ] **Step 1:** In the scratch folder, write a minimal Zed extension: a language `C# (Nitride)` for `.cs` and `.csharp14` using `tree-sitter-c-sharp` at `485f0bae0274ac9114797fc10db6f7034e4086e3`, and a server `csnitride` attached to both `C# (Nitride)` and `CSharp`.
- [ ] **Step 2:** Ask the user before installing it as a dev extension in their Zed.
- [ ] **Step 3:** Record which language owns `.cs`, and whether the server starts, with Zed's C# extension on and off.
- [ ] **Step 4:** Write the rule the generator must follow into the spec's Extensions section and the shared notes. If the server cannot attach to `CSharp`, stop and bring the choice to the user.

### Task 9: Extension generator

**Files:**
- Create: `crates/nitride-extension/{Cargo.toml,src/lib.rs,templates/**}`
- Modify: `crates/nitride-cli/src/main.rs`, `docs/guides/extensions.md` (new), `docs/README.md`
- Test: `crates/nitride-extension/tests/generate.rs`

**Interfaces, produced:**

```
nitride extension <description.json> --out <folder> [--editor vscode|zed] [--server <program> --platform <id>]
```

```rust
pub fn generate(description: &Description, base: &Path, out: &Path, options: &Options) -> Result<Vec<PathBuf>, String>
```

`description.json` has `id`, `name`, `version`, `publisher`, `description`, `repository`, `license`, `server` (`program`, `arguments`), `languages` (`id`, `name`, `extensions`, `existing` for an editor's own language), `settings` (`languageVersion` with its values and default), and `zed.grammar` (`repository`, `rev`, `queries`). Unknown keys are errors.

- [ ] **Step 1:** Write failing tests using a description for the Engine language: `writes_both_extensions`, `an_unknown_key_is_named`, `refuses_a_folder_it_did_not_create`, `the_same_input_writes_the_same_bytes`, `paths_with_spaces_work`.
- [ ] **Step 2:** Write the templates. VS Code: start order is the `<id>.server.path` setting, the bundled server, then PATH. Zed: the `binary.path` setting, then PATH; the not-found message names `lsp.<id>.binary.path`. The Zed template keeps unit tests for both, including a path with spaces.
- [ ] **Step 3:** Run `cargo test -p nitride-extension`. Expected: pass.
- [ ] **Step 4:** Build the generated Engine extensions: `npm ci`, `npm run compile` and `vsce package` for one, `cargo build --target wasm32-wasip2` for the other. Expected: a `.vsix` and a `.wasm`.
- [ ] **Step 5:** Write the guide. Commit "Generate editor extensions for a language".

### Task 10: The C# extensions

**Files:**
- Create: `editors/extension.json`, `editors/queries/*.scm` with their source commit and licence, `scripts/build_extensions.py`, `scripts/test_build_extensions.py`, `docs/extensions.md`

**Interfaces, produced:** `python3 scripts/build_extensions.py [--no-pgo] [--out dist]` prints the paths of the VSIX and the Zed extension folder.

- [ ] **Step 1:** Write failing tests for the VSIX contents: one server for the platform, no `.wasm`, the version from `Cargo.toml`, the `csharp` language, 14 as the default version, and all 20 versions listed in the setting.
- [ ] **Step 2:** Write the description, with ID `csnitride`, and the script. Expected: tests pass and the command builds both.
- [ ] **Step 3:** Run the VSIX in VS Code's extension test host with a temporary profile: open a `.cs` file with a missing `;`. Expected: one diagnostic at the right place, and an outline with the class and method. Change the version to `CSharp1` and open a generic class. Expected: a diagnostic.
- [ ] **Step 4:** Ask the user before installing the Zed dev extension, then make the same checks in Zed.
- [ ] **Step 5:** Document installing, settings, and turning off duplicates with Microsoft's or Zed's C# extension. Commit "Build C# extensions for VS Code and Zed".

### Task 11: Remove C# from Nitride

**Files:**
- Delete: `languages/csharp`, `languages/csharp4`, `scripts/vendor_csharp.py`, `nitride_core::csharp`, the C# parts of `boundary.rs`, `preprocess.rs`, `fixtures/`, `scripts/` and `tools/`
- Modify: `crates/nitride-cli/{build.rs,src,tests}`, `crates/nitride-codegen/tests/runtime.rs`, `crates/nitride-lsp/tests/diagnostics.rs`, `fuzz/support/incremental.rs`, `scripts/release/train.py`, `nitride.nproj`, `.zed/settings.json`, `.gitattributes`, `.github/workflows/ci.yml`, `CLAUDE.md`, `README.md`, `CHANGELOG.md`, the current guides and status pages

- [ ] **Step 1:** For each test on Task 7's list, write its Engine counterpart first. Expected: it passes while C# is still present.
- [ ] **Step 2:** For the recovery, incremental and shared-parser groups, check that the counterparts can fail: break the engine behaviour each group covers, once, and see a counterpart fail. Undo the change.
- [ ] **Step 3:** Delete C#. The old signatures now pass `Natives::NONE`.
- [ ] **Step 4:** Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --workspace --locked`, `python3 scripts/version.py check`, both `check_evidence_archive.py` commands and the script unit tests from `ci.yml`. Expected: pass except the two known failures.
- [ ] **Step 5:** Run `git grep -niE 'csharp|CSNitrogen' -- crates scripts languages .github nitride.nproj`. Expected: only Nitrogen's C# semantic members, the .NET reference tools for other languages, and links to CSNitride.
- [ ] **Step 6:** Add the breaking changes and the pointer to CSNitride to `CHANGELOG.md`. Leave the version number for the release.
- [ ] **Step 7:** Commit "Move C# to CSNitride".

### Task 12: Final check and hand-over

- [ ] **Step 1:** Point CSNitride at the final Nitride commit. Run its tests, `compare_baseline.py check`, and the speed comparison. Expected: 0 differences, every median within 2%.
- [ ] **Step 2:** Run CSNitrogen's `eng/nitride-parity` against `csnitride` for CSharp5 and CSharp14, from a separate checkout. Expected: the same result as with the baseline program.
- [ ] **Step 3:** Rebuild both extensions from clean checkouts with the one documented command.
- [ ] **Step 4:** Review the whole change in both repositories against the spec, then fix what the review finds.
- [ ] **Step 5:** Ask the user about publishing, in this order: create `TovarishN/CSNitride`; open the Nitride interface and generator PR; after it merges, pin CSNitride to that commit and push; open the Nitride removal PR; after it merges, move the pin again.
