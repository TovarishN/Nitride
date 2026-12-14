# Design: native lookahead for C# lambda heads

Status: implemented, 2026-12-14: TovarishN/Nitrogen#97, TovarishN/CSNitrogen#282 and
TovarishN/Nitride#74; declaration-header scans, memoized lexical blocks and statement-header
scans follow (below). Memoized attribute sections, measured
in the prototype, are not part of it.

## Problem

The generated CSharp15 parser runs at about half the speed of the generated C# 4
parser on the same code. Profiling shows the code paths are the same; CSharp15
attempts more alternatives that then fail. On a tenth of Roslyn's
`src/Compilers` (339 files, 16.9 MB), **48% of all parser work is spent in
failed attempts**. The largest single source is `LambdaExpression`:

| Decision | Entries | Failed attempts | Failed work | Share of all work |
|---|---:|---:|---:|---:|
| `CSharp.Lambdas.LambdaExpression` choice | 171,527 | 342,189 of 343,054 | 72.4 M | 21% |
| `CSharp.Declarations.TypeDeclaration` prefix | 21,655 | 162,569 | 38.8 M | 11% |

Every expression that starts with an identifier or `(` first tries both
`LambdaExpression` alternatives. Since C# 10 a lambda may have an explicit
return type, so `Foo(a, b)` parses as return type `Foo` with an implicit
parameter list `(a, b)`. Only the missing `=>` rejects it, after the type and
the whole list have been parsed. Roslyn avoids this with a token scan for `=>`
before it commits to a lambda.

## Why the obvious grammar fix does not work

A lookahead written in the grammar (`&(Head* "=>")` over balanced groups) keeps
trees identical but makes the corpus **slower**: 24.6 s instead of 21.7 s,
24.6 work per byte instead of 20.0. Grammar-level scanning costs about as much
per byte as parsing, and it re-reads every argument list once per nesting level.

The scan has to be native code, where a byte costs about 100 times less than a
grammar step.

## Design as built

### `scan(B)`: a boundary finder as a zero-width test

A first prototype called a native finder through `bounded`, the only way to reach one
then. `bounded` is the wrong vehicle for a hot test: it works only in lexical
blocks, builds a flat sub-parser on each success, and a finder that fails is
charged with reading the whole input, so any edit anywhere would invalidate
every lambda decision.

Instead of a separate `scanner` declaration, the grammar reuses `boundary`
declarations and adds one test form:

```
boundary LambdaArrow = CSNitrogen.Syntax.LambdaBoundary.FindArrow;
…
| LambdaExpression = … scan(LambdaArrow) Attributes:LambdaAttributes? …
```

`scan(B)` matches the empty string where finder `B` reports an end from the
cursor; `!scan(B)` matches where it does not. It consumes nothing and adds no
node. Both grammar readers parse it as an ordinary grammar-function call;
function expansion turns a call of `scan` with one bare name into the test when
no function named `scan` is visible, so grammars that define `scan` keep their
meaning. It is an error in a token, in a lexical block, and for an unknown
boundary.

**Reads are recorded exactly.** In Nitrogen the finder reads through
`BoundaryInput.TryRead`, which tracks the furthest offset. In Nitride a scan
finder has the type `fn(&dyn Text, usize) -> Option<usize>`
(`nitride_core::boundary::ScanFinder`), separate from `bounded`'s `Finder`.
The recognizer and generated parsers pass the source reader itself as the
`Text`, so every character the finder reads is observed for incremental reuse,
on failure as on success, also across the pieces of an edited text. A failed
lambda scan therefore invalidates only the nodes whose scan read the edited
text.

Nitride registers scan finders by host name (`scan_finder`), and generated
parsers call them directly (`SyntaxContext::scan`). Error recovery treats a
scan as a predicate the probe parser evaluates; it never assumes a failed scan
passed.

### The finder

`LambdaBoundary.FindArrow` (C#) and `boundary::csharp_lambda_arrow` (Rust) are
line-for-line ports. From the cursor they accept:

- trivia (whitespace, `//` and `/* */` comments; directives are already masked);
- words (identifiers and keywords, any non-ASCII character, `\u` escapes), and
  outside groups a word may follow another word only after a modifier
  (`async`, `static`, `ref`, `readonly`, `scoped`);
- `.`, `:`, `?`, `*`, `@`;
- `<` and `>`, counted; `,` only while a `<` is open;
- balanced `[…]` and `(…)` groups, skipping strings, characters, verbatim,
  interpolated (holes included) and raw literals and comments inside them;
  after a `(…)` group only `=>`, another group, `[`, `?` or `*` may follow.

It returns the end of `=>`, or nothing at anything else. It never rejects a
head the grammar accepts, and it may accept a non-lambda, which the grammar
then rejects as before.

Each restriction removes a quadratic case found on the corpus: `,` outside
`<…>` and words after a group let the scan run from every element of a large
array initializer to its end (`WellKnownMembers.cs`, 50 times slower), and
adjacent words let it run from every element of a pattern chain
`ErrorCode.A or ErrorCode.B or … =>` to the arrow (`ErrorFacts.Generated.cs`,
10 times slower).

## Results

Apple M4 Pro, one thread, all 3,391 UTF-8 files of Roslyn's `src/Compilers`
(159.5 MB), CSharp15 with the build's conditional symbols. Each file is parsed
by both grammars in turn; the numbers agree within 1% between runs.

| | Before | `scan(LambdaArrow)` |
|---|---:|---:|
| Nitride generated parser | 21.6 s, 7.4 MB/s | **16.2 s, 9.9 MB/s (−25%)** |
| Median per-file time | 1.00 | 0.79 |
| Parser work | 1.00 | 0.82 |
| Slowest file change | — | +3 ms (`CodeGenLengthBasedSwitchTests.cs`, 89 ms) |
| CSNitrogen (.NET, best of 3) | 19.97 s | **14.11 s (−29%)** |
| Trees identical | — | 3,391 / 3,391 in both |

The prototype also memoized attribute sections, for another 4.5%; that change
is still open (below).

## Tests

- **Finder:** every head form, literals and comments holding brackets and
  arrows inside groups, look-alikes that must stop early (calls, comparisons,
  pattern chains, unclosed literals and comments), and reading through a text
  that is not contiguous (`boundary::lambda::tests`; CSNitrogen
  `LambdaArrowScanTests` through the whole parser).
- **Engine:** a passing scan adds no node, a failing scan rejects its
  alternative after one finder call, negation, and incremental reparses equal to
  fresh parses where an edit changes what a scan read past its node's end,
  including across the pieces of an edited text (`nitride-core/tests/scan.rs`;
  verified to fail when the finder's reads are not recorded).
- **Preparation:** lowering, negation, a user-defined `scan` function, and each
  error (`nitride-prepare/tests/scan_tests.rs`).
- **Parity:** the corpus above, and CSNitrogen's Oracle (5,368), CSharp5,
  CSharp6 and CSharp15 Roslyn oracle suites.

## Follow-up: declaration headers

After the lambda scan, on the tenth of the corpus 33% of work was still in
failed attempts, and declarations held most of it: `TypeDeclaration` (37.6 M
failed work), `StandardClassMember` (33.8 M) and the braced-or-semicolon choice
of each type kind (14.6 M for classes). Each member is tried as each kind of
type first, and each attempt parses the member's attributes and modifiers again
before its keyword rejects it.

Two more scan finders, `DeclarationBoundary.FindTypeKeyword` and
`FindAsyncModifier` (`boundary::csharp_type_keyword` and
`csharp_async_modifier` here), share the lambda finder's trivia and group
skipping. Each skips attribute sections before the first word and then words,
and accepts at a target keyword. A target matches only a whole run of ASCII word
characters; any non-ASCII character, `@` or `\` separates runs, because whether
a non-ASCII character is a space depends on the profile's Unicode policy
(`class` U+2000 `C` declares a class). The scans gate:

- each type kind's rule (class, struct, interface, enum, delegate, record,
  union, and enums with a named base), and the record and union start tests of
  `ContextualTypeDeclarationStart`, with `scan(TypeKeyword)`;
- `AsyncHeader`, with `scan(AsyncModifier)`.

The gates sit at the start of each kind's own rule, not on `TypeDeclaration`'s
alternatives or on `StandardClassMember`: an alternative of one labeled
reference is collapsed into its child, and a transparent alternative must be one
element, so a prefix there would add a node to every tree.

Results on all 3,391 files, the same setup as above:

| | Lambda scan only | With declaration scans |
|---|---:|---:|
| Nitride generated parser | 16.3 s, 9.8 MB/s | **15.4 s, 10.3 MB/s (−5%)** |
| Parser work | 1.00 | 0.91 |
| Failed work, tenth of the corpus | 33% | 21% |
| CSNitrogen (.NET, best of 3) | 15.29 s | **14.26 s (−7%)** |
| Trees identical | — | 3,391 / 3,391 in both |

The saving is smaller than the failed work removed: the member rules now parse
the header that the failed type attempts used to leave memoized. Every type kind
is still tried for a real type declaration, since `TypeDeclaration` takes the
longest match, so a file of nothing but empty classes
(`T_1247520.cs`, 837 KB) parses 8% slower, from the scans' reads.

## Follow-up: memoized lexical blocks

A per-alternative breakdown of the `Expression` prefix showed its largest
failed alternative was not a lookahead problem: `Utf8RawStringExpression`
(13.1 M failed work on the tenth). It is a lexical block,
`parse(RawPlain) Suffix`, so each raw string was lexed twice, once by
`RawStringExpression` and again by the `u8` alternative, which then fails at the
missing suffix. Nitride memoizes rule results only at repeated elements, for
incremental reuse, so the second lexing was never a hit.

A rule whose body is a lexical block is now memoized outside tokens, by rule,
position, minimum precedence and the rule's context flags, as the memoized Pratt
points are. Each entry records its own reads, depth and failure reach, so a
replay observes exactly what the recognition read, and incremental reuse stays
exact. No grammar or tree changes.

| | Without | With the memo |
|---|---:|---:|
| Nitride, current grammar | 15.5 s | **14.5 s (−6%)** |
| Nitride, grammar before the declaration scans | 16.4 s | 15.4 s (−6%) |
| Trees identical | — | 3,391 / 3,391 |

Dropping the `u8` alternative altogether would have saved 6.8%, so the memo
recovers nearly all of it.

## Follow-up: statement headers

With the memo in, failed attempts were 17% of work on the tenth of the corpus.
Two choices tried every statement as something it rarely is:

- `Statement`'s prefix tried each statement as a local function first
  (`LocalFunctionStatement`, 4.6 M failed work, with `SynchronousLocalFunction`
  inside it), parsing a return type before the missing name rejected it.
- `StandardStatement`'s body tried each one as a variable declaration before
  its embedded forms (the largest part of its 8.6 M), so every call
  `a.B(c);` parsed `a.B` as a type first.

Both headers are a type followed by a name, and they differ only in what
follows the name: `(` or `<` for a local function, `=`, `;` or `,` for a
variable. One scan, `LocalFunctionBoundary`, serves both
(`scan(LocalFunctionName)` and `scan(VariableName)`). It reads words,
`< > , . : ? *` and balanced groups, accepts at a word followed by a follower
when the token before it can end a type (a word other than `return`, `new` and
the like, or `> ? * ) ]`), and rejects at a word followed by `(` that cannot be
the name, so a call is rejected at its first `(` without reading its arguments.
It accepts anything it cannot decide (non-ASCII text, `\` escapes, `#`), so it
never rejects a header the grammar accepts. `FixedBufferMember` (1.4 M) gained
`scan(FixedKeyword)`, the header-word scan of the type declarations.

| Roslyn compilers corpus | Before | After |
|---|---:|---:|
| Local-function and fixed-buffer scans (TovarishN/CSNitrogen#285, TovarishN/Nitride#77) | 14.28 s | 13.67 s (−4.3%), work −2.1% |
| Variable-declaration scan (TovarishN/CSNitrogen#286) | 14.03 s | 13.47 s (−4.0%), work −2.3% |
| Trees identical | — | 3,391 / 3,391 each |

## Remaining waste

The targets left after the statement-header scans, by failed work on the
tenth of the corpus before them:

- Pattern and switch-label forms (about 10 M together): few attempts but
  costly ones, mostly in large `switch` statements.
- Nullable and array type names (4.6 M) tried as prefixes of expressions.
- `TypeDeclaration` (5.0 M): every kind is tried for each type declaration.
- Attribute sections: wrapping them in a memoized extension point
  (`MemoAttributeSection*` with one transparent alternative) gave 4.5% in the
  first prototype with identical trees; part of that overlaps the declaration
  scans.
