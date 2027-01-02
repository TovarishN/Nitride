# Typed Syntax Views Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Generate Rust types through which code reads a Nitride syntax tree, so grammar changes become compile errors.

**Architecture:** `nitride-codegen` infers each rule's shape (how many nodes of which rules, per label) from the prepared rules, then writes Rust from the shapes. `nitride-core` holds the hand-written `Node`, `Token` and `Fields` the generated code uses. Nothing changes unless views are asked for.

**Tech Stack:** Rust 2024, `serde_json`; no new dependencies.

**Spec:** `docs/superpowers/specs/2027-01-02-typed-syntax-views-design.md`

## Global Constraints

- `nitride-core` builds on Rust 1.88; the workspace on 1.97.
- Without views, generated code is byte-identical.
- No grammar, parser or tree-shape change.
- Generated code names `nitride_core`, like the rest, and passes Clippy with `-D warnings` where included.
- Name clashes and names Rust cannot use are errors that name the rules.

## Review Focus

- A wrapper listing both a rule and another wrapper of it (`A = Wrap / Call`, `Wrap = Call / Member`): the variant is the one parsed. Task 2.
- A rule or field named like Rust's own (`Option`, `Type`, `Text`): generated code still compiles. Task 2.
- Empty source, and a list with no items: an empty iterator. Task 2.
- A transparent alternative over a literal: a view of its own, not a panic. Task 2.
- Source with multibyte text and comments: spans and text match the tree. Task 2.

### Task 1: Shapes

**Files:** Create `crates/nitride-codegen/src/views.rs` and `src/views/tests.rs`; modify `src/lib.rs`.

**Produces:** `struct Nodes { min: u32, max: u32, rules: BTreeSet<usize> }`, `struct Shape { open: Nodes, fields: Vec<(String, Nodes)> }`, `fn shape(expr: &Value, ids: &HashMap<&str, usize>) -> Result<Shape, String>`.

- [x] Test `shapes_fit_every_sample_tree`: for bundled languages with samples and both engine-fixture languages, parse with `alias_nodes`, and for every node check each label's count is within `min..=max`, each child's rule is allowed, and no label is unknown.
- [x] Test `counts`: the table of the spec's "How trees look today", as `(min, max)` per field.
- [x] Implement by the spec's rules; an unknown expression kind is an error.
- [x] `cargo test -p nitride-codegen --lib views` passes.

### Task 2: Generated types

**Files:** Create `crates/nitride-core/src/syntax/view.rs`, `crates/nitride-engine-fixture/views/{Views.ngr,Views.nproj}`, `crates/nitride-codegen/tests/views.rs`; modify `views.rs`, `syntax.rs`, the fixture's `build.rs` and `lib.rs`.

**Produces:** `nitride_codegen::views(input: &str) -> Result<String, String>`; `nitride_core::view::{Node, Token, Fields}`; generated `tree::{Tree, parse, <module>::<Rule>}`.

- [x] Fixture grammar covering every table row and Review Focus line; the fixture also generates views for Engine and Lexical.
- [x] Tests: required, optional and list fields; field enum; word-optional and word-only; wrapper, nested wrapper, category and transparent enums; `cast` from wrapper, inner and other nodes; ambiguity is an error; names; clash errors name both rules; `generate` is unchanged by `views`.
- [x] Implement; `cargo test -p nitride-codegen --test views` passes.
- [x] Compile the views of every bundled, Loom and LoomCAD grammar once, outside the repository.

### Task 3: Build option

**Files:** Modify `crates/nitride/src/build.rs`.

**Produces:** `#[derive(Default)] pub struct Options<'a> { pub natives: Option<&'a Natives>, pub views: bool }` and `compile_project_with(project, output, &Options) -> Result<PathBuf, BuildError>`.

- [x] Test: output has `pub mod tree` only with `views: true`, and is otherwise the same text.
- [x] Implement; the two existing functions call it.

### Task 4: Suite reader

**Files:** Modify `crates/nitride-testing/build.rs`, `src/suite.rs`.

- [x] Generate views; rewrite the decoder on them; remove `kind`, `concrete`, `field`, `fields`.
- [x] `cargo test -p nitride-testing` and the CLI and LSP tests pass with no test edits.

### Task 5: Documentation and checks

- [x] A views section in `docs/guides/embedding.md`; a changelog entry.
- [x] Version check, format, Clippy on stable and 1.99.1, workspace tests, `cargo check` on 1.88 (`nitride-core`) and 1.97, bootstrap `--check`.
