# Lexical blocks

A syntax rule's body may be a Nitrogen lexical block. It matches delimiters
whose length is decided by the source itself, as C# 11 raw string literals do:
`"""…"""` closes with as many quotes as it opened with, and `$$"""…"""` opens a
hole with as many braces as it has dollar signs.

```ngr
syntax module Lexical
{
  boundary HoleEnd = CSNitrogen.Syntax.InterpolatedStringBoundary.FindHoleEnd;

  extensible syntax Expr
  {
    | Raw = lexical {
        fragment Piece = Plain / run('"', shorter, quotes) / run('{', shorter, braces);
        inline syntax Hole =
          run('{', exact, braces) bounded(HoleEnd) { Value:parse(Expr) } run('}', prefix, braces);
        match capture(braces, '$', 1) capture(quotes, '"', 3)
          (Hole / text(Piece+))* run('"', exact, quotes);
      }
  }
}
```

The block's owner skips leading trivia once. Everything inside it matches
exactly, with no trivia between elements, unless an element says otherwise.

| Element | Meaning |
|---|---|
| `fragment N = E;` | Expanded in place wherever `N` is used. |
| `inline syntax N = E;` | A node of kind `Owner.N` wherever `N` is used. |
| `capture(w, 'c', min)` | The longest run of `c`, at least `min` long; binds its length to `w`. |
| `run('c', mode, w)` | A run of `c` judged against width `w` (below). |
| `text(E)` | What `E` matches, as one leaf of kind `Owner.Text`. |
| `spaced(E)` | Skips trivia once, then `E` exactly. |
| `parse(R)` | An ordinary call of syntax rule `R`, with trivia. |
| `bounded(B) { E }` | `E` must parse exactly the text up to the end finder `B` reports. |

Widths are bound only by `capture`s among the first elements of `match`, at most
four per block. For a run of length `n` and width `w`:

| Mode | Matches when | Consumes |
|---|---|---|
| `exact` | `n == w` | `n` |
| `shorter` | `0 < n < w` | `n` |
| `excess` | `w < n < 2w` | `n - w` |
| `prefix` | `w <= n < 2w` | `w` |

A `bounded` group asks its finder where the code ends, for example where a hole's
expression stops at its first top-level `:` or `}`. It parses only that text,
then skips trailing trivia and must reach the end. Finders are code, so
`boundary` declarations can name only the finders built into Nitride; today that
is `CSNitrogen.Syntax.InterpolatedStringBoundary.FindHoleEnd`
([source](../../crates/nitride-core/src/boundary.rs)).

Every parser handles blocks alike: the interpreters, generated parsers,
incremental edits and recovery. Recovery treats a block as one unit, as it does
a token. The [fixture language](../../languages/lexical) exercises each element,
and `crates/nitride-cli/tests/lexical.rs` checks that every parser path agrees.
