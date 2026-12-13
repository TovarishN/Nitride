# Scoped parse context

Nitride admits Nitrogen's scoped parse context (Nitrogen PR 94), which
CSNitrogen's C# 5 grammars use to recognize `await` only in async bodies.

```ngr
syntax module ScopedWords
{
  context Loud;
  syntax Document = Blocks:Block*;
  syntax Block = LoudBlock / QuietBlock;
  syntax LoudBlock = "loud" "{" Words:with(Loud = true) Word* "}";
  syntax QuietBlock = "quiet" "{" Words:with(Loud = false) Word* "}";
  extensible syntax Word
  {
    | LoudWord = context(Loud) "bang"
    | QuietWord = !context(Loud) "bang"
  }
}
```

- `context Name;` declares a Boolean flag owned by the module. A language has
  at most 64 flags; names resolve like rules (qualified, local, or a single
  imported module's).
- Every parse starts with all flags false. `with(Flag = true|false) e` parses
  `e` with that flag replaced; callers' flags pass on to everything they call.
- `context(Flag)` succeeds without consuming input when the flag is true;
  `!context(Flag)` is the ordinary negative predicate over it.
- Scopes and tests build no node, label or field. A scope around a Pratt
  operand keeps the operand's precedence. A scope around an infix's left
  operand and context in tokens are rejected at preparation.

## Implementation

The parsers carry the flags at parse time as a 64-bit set; codegen
(`nitride-codegen/src/context.rs`) resolves names to bits and records what
each rule depends on.

- Each rule's `reads` are the flags it reads, transitively, before a scope of
  its own replaces them. An extensible alternative shares its point's, and a
  point's are its alternatives'.
- `with` sets one bit for its body and restores it after; `context(Flag)`
  tests one. The recovery search keeps the set in each search state and
  restores it with a task when a scope ends, so probes run under the context
  of the state that issues them.
- Memoization, recognition facts, recovery probe caches and incremental reuse
  key on the rule and the caller's set masked by its `reads`, so a result
  computed under one context never answers a lookup under another, including
  across snapshot edits. Rules that read nothing key exactly as before.
- Aliases are decided with scopes seen through and tests not, as in Nitrogen.
- An operand of an extensible alternative is its direct final reference,
  through labels and scopes. As in Nitrogen, an alternative whose body is a
  *shared context choice* (arms alike but for context tests, predicates and
  scopes, e.g. `(context(F) "-" X:Expr) / (!context(F) "-" X:Expr)`) makes
  each arm's final element the operand (`Rule::operand_arms`).

Grammars without context flags generate exactly as before.

## Cost

A language keeps its prepared rule count whatever the number of flags. Rules
that read context cost an extra mask in their memo keys. (An earlier version
specialized context away by instantiating each rule per reachable context;
independent flags multiply those instances, and CSNitrogen's CSharp9 profile
needed over 130,000 of them against a limit of 65,535.)
