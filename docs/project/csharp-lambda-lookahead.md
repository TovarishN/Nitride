# Design: native lookahead for C# lambda heads

Status: implemented, 2026-12-14: TovarishN/Nitrogen#97 (merged), TovarishN/CSNitrogen#282 and this
repository's port. Memoized attribute sections, measured in the prototype, are not part of it.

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

## Remaining waste

On the tenth of the corpus with the prototype, failed attempts were still 30%
of work. The next targets, by failed work:

- `TypeDeclaration` prefix (27.8 M) and `ClassDeclaration` choice (14.0 M):
  members try each type kind in turn, and each kind now has two alternatives
  (braced and semicolon bodies). Dispatching on the type keyword after
  attributes and modifiers would remove most of it.
- `StandardClassMember` choice (24.0 M): members parsed as type declarations
  first.
- `StandardStatement` and `LocalFunctionDeclaration` (8.7 M and 3.5 M):
  statements that start like local functions.
- Attribute sections: declaration headers read them once per type-declaration
  attempt. Wrapping them in a memoized extension point (`MemoAttributeSection*`
  with one transparent alternative) gave 4.5% in the prototype with identical
  trees.
