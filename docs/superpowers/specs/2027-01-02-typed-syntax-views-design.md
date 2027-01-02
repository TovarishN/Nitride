# Typed syntax views: reading trees through generated Rust types

Status: approved and implemented, January 2, 2027. Starts from Nitride `3118dd0`.

## Intent

Code that reads a Nitride syntax tree names rules and fields by string. By a
rough pattern count, Loom and LoomCAD do so in about 500 places, and Nitride's
own grammar, catalog, project and test-suite readers in about 400 more. A
renamed field or a new alternative is found when the program runs, or never: a
misspelled required field panics, a misspelled list field is an empty list.

The user chose generated **typed views** so that the Rust compiler finds these
mistakes. The use cases and reasons here are our reading of the code; the user
chose the approach.

## Goals

- Each syntax rule has a Rust type, and each field a method whose type says
  whether it is required, optional or a list, and what it can hold.
- Renaming or removing a rule or field, or adding an alternative, is a compile
  error wherever the code must change.
- Old string lookups and views work on one tree, so a reader moves over one
  function at a time.
- Languages that do not ask for views get exactly the output they get today.

## Non-goals

- Changing a grammar, the parser, or the shape of any tree.
- Owned or editable trees, and building or printing syntax.
- Views over recovered trees or incremental snapshots (see Limits).
- Enums for words: a rule such as `"<=" / ">="` is read with `text()`.
- Languages loaded at run time, as LoomCAD's library build script does. Views
  are generated Rust, so they need a build step before the code that uses them.
- Updating Loom's vendored Nitride, or moving Loom or LoomCAD to views.

What would make this a failure even if it works: a view that panics on source
the parser accepted, or that silently leaves something out.

## Approaches considered

1. **Typed views (chosen).** Small `Copy` values that point into the existing
   tree. No copying; positions are kept; old and new code mix. Values are read
   through methods, and the tree must outlive them.
2. **Owned trees.** Structs with plain fields. Easy to match and change, but
   each parse is copied, and LoomCAD would keep its own model on top anyway.
3. **Checked names only.** Constants and a rule-kind enum. Smallest, but does
   not catch a field on the wrong rule, or optional and list mistakes.

## What the user writes

For LoomCAD's `Rate = "rate" From:Identifier "/" To:Identifier "=" Value:Expr ";"`:

```rust
use language::tree::{self, loom_part::{Part, Statement}};

let tree = tree::parse(source, Limits::default(), ParseOptions::default())?;
let part: Part<'_> = tree.root();
for statement in part.statements() {
    match statement {
        Statement::Rate(r) => rate(r.from().text(), r.to().text(), r.value()),
        Statement::Mate(m) => mate(m.label(), m.call()), // label() is an Option
        // … a missing case does not compile
    }
}
```

During a move, `tree.syntax()` is the ordinary `SyntaxTree`, a view's `id()` is
its node number, and `Rate::cast(&tree, id)` goes the other way, returning
`None` for a node of another rule.

## How trees look today

Checked by parsing samples with the current parser and printing the trees:

| Grammar | In the tree |
|---|---|
| `Y:("on" / "off")`, `Z:"lit"` | **Nothing.** Literals make no node, so the field is absent |
| `Value:(String / "none")` | The field for a string; nothing for `none` |
| `V:Identifier ("," V:Identifier)?` | `V` once or twice |
| `G:("[" Number Identifier "]")?` | Two `G` children of different rules, or none |
| `Item = Let / Word`, strict parse with `alias_nodes` | An `Item` node with one unlabeled child |
| The same without `alias_nodes` | The `Let` node alone; `LetWord = "pub" / "priv"` vanishes entirely |
| The same after recovery | As without `alias_nodes`; `RecoveryOptions` has no such option |

From the parser source: an outer label replaces an inner one; a rule inside a
token makes no node; and tied alternatives make an Ambiguous node of the
category's rule, in a parse that still succeeds.

Consequence: views need `alias_nodes`. Without it, `pub` in `pub let` cannot be
seen at all.

## Design

### Working out each field's type

A new module in `nitride-codegen`, `views`, first computes a *shape* for each
syntax rule from the prepared rules, separately from writing any Rust. For an
expression, the shape is the least and most nodes it yields, and which rules
they can be, for unlabeled nodes and for each label:

- Literal, class, any, predicate, context test, scan, capture and run: none.
- Reference, `Text` and `Node`: one node of that rule.
- Sequence: counts add. Choice: least of the leasts, most of the mosts; a label
  missing from one arm has a least of zero. Repeat: counts multiply by its
  bounds, saturating.
- Label: everything inside moves under it, replacing inner labels.
- Scope, `Lexical`, `Spaced` and `Bounded`: as their inside.

| Least, most | Method returns |
|---|---|
| 1, 1 | `T` |
| 0, 1 | `Option<T>` |
| anything larger | an iterator of `T` |
| 0, 0 | no method; the type's documentation names the field and says why |

`T` is the rule's view, or `Token` for a token rule. If the field can hold
several rules, `T` is a generated enum named after the rule and field, as
`SourceBody` for `Source = "source" Body:(Raw / String) ";"`.

### Generated types

- A rule that is one unlabeled reference, or a choice only of them, becomes an
  **enum**, with a variant per rule, named after it. The wrapper node is seen
  through: `id()` is the inner node's, and `cast` accepts either node.
- An extensible category becomes an **enum** of its alternatives. A transparent
  alternative contributes what it stands for, and itself if it can be a literal.
- Every other syntax rule becomes a **struct** with a method per field. If it
  also has unlabeled children, as `Reject = Reason? ";"` would, they have no
  method; the type's documentation lists them and says to label them in the
  grammar. They stay readable through `tree.syntax()`.
- Every view and `Token` has `id()`, `span()` and `text()`, and is `Copy`.
  `Debug` prints the rule and span, not the contents.

`nitride-core` gains the small hand-written part that these share: `Token`, and
the helpers for finding children. It must build on Rust 1.88.

### Names

Everything is under `pub mod tree`, with one module inside per grammar module,
so equal rule names in two grammar modules do not clash. Methods are the field
name in snake case, by the function interfaces already use. A Rust keyword, or
`id`, `span`, `text` or `cast`, gets a trailing underscore: `Type` is `type_()`,
`Text` is `text_()`. Bundled grammars do have such fields.

If two names still clash, or a name cannot be Rust, generation fails and names
the rules. It never picks a different name silently.

### Parsing

`tree::parse` runs `parse_with_options` with the caller's options and
`alias_nodes` turned on. It returns the diagnostics as an error if parsing fails
**or if the parse is ambiguous**, since an ambiguous node fits no variant and
Nitride already refuses such trees for semantics. `tree::Tree` is made only
here, so a required field is always present and its method cannot panic on
accepted source.

### Turning it on

- `nitride_codegen::views(json)` returns the Rust to append, as `interfaces`
  does.
- `nitride::build::compile_project_with(project, output, &Options)` has the
  host functions and a `views` switch, off by default. The two existing
  functions keep their behavior and call it.

## First user

`nitride-testing/src/suite.rs`, the reader of `.ntest` files: about 340 lines,
with its own copies of `kind`, `concrete`, `field` and `fields`. It has an enum
field (`Body:(Raw / String)`), a field that words make optional
(`Value:(String / "none")`) and a word-only field (`BooleanValue`). Those four
helpers go; its public types, messages and spans stay.

## Testing

- **Shapes against real trees.** For the bundled languages, the engine fixture
  and the examples, parse their sample sources and check every node: each
  label's count and rules must fit the computed shape. This tests the inference
  apart from the Rust it writes.
- **Each row of the tables above**, plus Ambiguous input, transparent
  alternatives, nested labels, keyword fields and name clashes, with a small
  grammar made for it.
- **Unchanged output.** Without views, generated code is byte-identical; the
  checked-in seeds already verify this for four languages.
- **The suite reader's** existing tests pass without edits.
- The usual checks: `scripts/version.py check`, format, Clippy on stable and
  1.99.1, workspace tests, and `cargo check` on 1.88 and 1.97.

The embedding guide gets a section on views, and the changelog an entry.

## Limits

- **Recovered trees and snapshots have no views**, so editor features keep using
  strings. Recovery drops alias nodes and can omit required parts. Supporting it
  means an `alias_nodes` recovery option and views whose fields are all
  optional; that deserves its own design.
- **Word-only fields cannot be read**, as today. The fix is in the grammar: give
  the words a rule of their own, as LoomCAD's `ConstructionWord` does.
- **Loom and LoomCAD get views only after Loom's vendored Nitride is updated**,
  which is separate work.

## Order of work

1. Shape inference, tested against real trees.
2. `Token` and the shared helpers; generated types and `tree::parse`.
3. The build option.
4. The suite reader.
5. Guide and changelog.

Left to the builder: internal layout, helper names and the iterator type. Later,
if this works well: Nitride's grammar reader, the largest user of string lookups
here. It needs views in the checked-in seeds.

## Calls made here, for the user to check

- Ambiguous parses are errors from `tree::parse`.
- Word-only fields have no method rather than failing generation.
- Unlabeled children beside other syntax have no method either.
- Name clashes fail the build instead of being renamed.
- Recovered trees wait.
- The suite reader goes first.
