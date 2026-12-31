# Authoring a language

Create a standalone project in a **new** directory:

```sh
nitride new language Calculator --directory ./Calculator --extension .calc
cd Calculator
nitride run nitride.nproj sample.calc
```

The default typed starter evaluates `let answer = 42; show answer;` and returns
`{"ok":true,"trace":[],"values":[42.0]}`. It uses the existing Scalar literal,
sequential declaration, reference and show machinery, without host operations,
processes, components or grants. `--kind syntax` creates a smaller syntax-only
assignment language; use `nitride parse` for that preset. `--dry-run --json`
returns a deterministic file plan without creating the directory.

Generated projects include a native [`tests.ntest` suite](language-testing.md). Run
`nitride test` in their directory or use VS Code’s Testing view.

In VS Code, **Nitride: New Language** asks for the workspace folder, language
name, extension and preset. It creates the same files and offers to open the
standalone folder in a new window. It does not alter a parent workspace's
include list. Existing directories and open planned targets are refused.

Creation uses exclusive directory/file creation and writes the project manifest
last. If a write fails, cleanup removes only files whose bytes still match this
invocation's writes; changed or uncertain partial paths are reported and kept.
There is no `--force` or overwrite mode.

## Compose a language project

Use `extends` to load a base language manifest and add grammar modules.

```ngr
language Extended extends ../Base/Base.nproj {
  extensions .extended;
  grammar Extended.ngr;
}
```

The CLI and language server resolve the same composition in memory. Paths in
each manifest resolve relative to that manifest. Grammar, catalog, binding and
library declarations from the base come first. The derived project inherits the
start rule and trivia policy unless it declares its own. Its name, file suffixes
and optional `nitrogen` block are local to that project. A base can itself extend
another language. A workspace root may declare a composed language directly or
include a folder containing one.

## Run and debug a program across files

Pass the files in declaration order. For the typed Calculator starter, use
`let answer = 42;` in `definitions.calc` and `show answer;` in `main.calc`.

```sh
nitride run nitride.nproj definitions.calc main.calc
nitride debug nitride.nproj definitions.calc main.calc
```

Each file must parse independently, and the language's start rule must accept
the files joined with newlines. The engine then binds and checks them together
using the language's usual scope and declaration ordering. Keep each statement
expression in one file. The listed paths define the dependency order. Multi-file CLI errors identify the file and its local byte span.

For a typed program in the editor, add an optional `nitride.program.json`
next to the selected workspace manifest, for example:

```json
{"files":["definitions.calc","main.calc"]}
```

Files must exist within the workspace and use the same typed language. Order
is significant. Open buffers override disk contents; unlisted files retain
independent analysis. Cross-file definition, hover, references and completion
use the ordered declaration environment. A syntactically damaged member
reports its local repairs and is excluded from the joined semantic check
until its syntax is restored. Whole-program rename is conservative: all
members must parse and check, and a fresh check of the proposed edits must
preserve declaration identities, types and all reference targets. Name
collisions and incomplete programs are refused. Value hints are evaluated on
request for complete programs using known pure built-in operations and
constant built-in values only. External bindings and runtime inputs are not
evaluated for grouped hints.

`debug` writes one JSON event per line and pauses before the first statement.
Enter `step` to execute one statement, `continue` to run to a breakpoint,
`break main.calc:1` to pause at a statement expression on that line, or `quit`
to stop without executing the paused statement. Breakpoints use the path as
passed on the command line and a one-based line number. Each completed
statement emits a value event with its file and byte span. The exit event
includes the operation trace and values produced so far. The same effect grants
and whole-program preflight apply to `run` and `debug`.

## Set indentation for a language

Declare the concrete syntax rules whose interior lines should indent in the
language's `.nproj`. For example, a grammar with a multiline `Blocks.Block`
can use keywords for its delimiters.

```ngr
language Blocks {
  extensions .blocks;
  grammar Blocks.ngr;
  start Blocks.File;
  format indent Blocks.Block;
}
```

Each matching node adds one level between its opening and closing lines.
Multiple directives and inherited directives can name different rules.
Projects without a directive use the default brace-based indentation.
Formatting uses the editor's tab and space settings and preserves token
contents. The editor uses the grammar to suggest keywords at the cursor when
it can parse the preceding program text within its completion budget.

## Bundled lexical library

Projects explicitly pin the offline library:

```ngr
language Calculator {
  extensions .calc;
  library Nitride.Lexical version 1.0.0;
  grammar Calculator.ngr;
  start Calculator.Program;
}
```

JSON manifests use `"libraries":[{"name":"Nitride.Lexical","version":"1.0.0"}]`.
Only exact canonical stable versions are accepted. Unknown versions, duplicate
pins and conflicting pins are errors. There is no download, version range,
implicit import or fallback to another version. The editor retains its previous
working reader during an invalid edit and displays the pin error.

Use qualified tokens or local aliases; keep keyword exclusions local:

```ngr
token Identifier = Nitride.Lexical.AsciiIdentifier except "let" "show";
token Number = Nitride.Lexical.UnsignedDecimal;
```

`nitride library list --json` reports the canonical bundled manifest, including
export names, source URIs and SHA256 hashes. `nitride library show
Nitride.Lexical@1.0.0` prints its source verbatim. Prepared tables and generated
parsers contain the resolved rules and need no library lookup at runtime.
Library identity/version/URI/hash are part of project fingerprints; physical
input paths exclude bundled sources. Future versions retain the immutable 1.0.0
entry. Numeric rule IDs are not a stable API.

| Token | Policy |
| --- | --- |
| AsciiIdentifierStart / AsciiIdentifierContinue | ASCII letters/underscore; continuation also digits |
| AsciiIdentifier | ASCII start followed by zero or more continuation characters |
| Digit / HexDigit | One decimal digit / hexadecimal digit |
| UnsignedInteger | One or more decimal digits; leading zeros allowed |
| UnsignedDecimal | Integer with optional fractional digits; no sign, exponent, leading or trailing dot |
| HexInteger | `0x` or `0X` and at least one hexadecimal digit; no suffix |
| JsonString | JSON lexical string, including escapes; no decoding or Unicode identifier policy |

Token internals do not skip whitespace/comments. A project's `trivia json;`
controls text outside tokens and is separate from lexical reuse.

## Navigation and project fixes

Place consecutive `///` Markdown lines immediately above a rule to document it.
Nitride shows the description on hover in the grammar and over matching syntax
in workspace source files. Existing symbol and type hovers take precedence.

VS Code opens definitions at
`nitride-lib:/Nitride.Lexical/1.0.0/Lexical.ngr` through a read-only content
provider. Library documents retain grammar coloring, outline and navigation.
Formatting, code actions and rename are refused; a local reference cannot
rename a library definition. Virtual changes cannot replace canonical content.
Other clients opt into `initializationOptions.libraryDocuments`; clients without
it still receive hover metadata but no unusable library definition URI.

Project quick fixes can create a missing **referenced** grammar/catalog, or add
the exact pin for an explicit `Nitride.Lexical.Token` reference. A grammar
scaffold adds a declared missing start rule only when unambiguous and absent
from the other readable inputs and its module can be created without conflict.
That scaffold uses an admitted `"TODO"` placeholder; otherwise it creates an
empty module with a nonconflicting name.
An empty catalog fixes the missing file, without inventing semantic contracts.

Project actions require documentChanges and edit-resolving code action support;
file creation additionally requires the `create` resource operation. Resolve
checks the source/project snapshots, versions, workspace boundary, symlinks,
open buffers and current filesystem. CreateFile has overwrite and ignoreIfExists
both false. Existing-document pin edits are versioned; VS Code opens the
unchanged project buffer before resolving a pin action. Other clients must open
the owning project before resolving it. Stale actions are disabled. Shared
physical grammars with ambiguous project ownership have no pin edit or silently
selected library navigation context. No binding stubs or arbitrary short-name
imports are suggested. Client workspace edits retain their normal undo/failure
semantics; no global filesystem atomicity is promised.
