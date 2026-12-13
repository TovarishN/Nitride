# C# profiles

Every named C# profile of [CSNitrogen](https://github.com/TovarishN/CSNitrogen),
vendored as Nitride projects: `CSharp1` through `CSharp15`, `CSharp7_1` through
`CSharp7_3`, `CSharp1Safe` (CSharp1 without `unsafe`) and `CSharp3NoQueries`
(CSharp3 without query expressions). Each folder holds one
`.nproj` over the shared modules in [Grammars](Grammars), in CSNitrogen's order,
from `CSharp.CompilationUnits.CompilationUnit`. The extension is the profile name
in lower case (`.csharp1` … `.csharp15`, `.csharp7_1`, `.csharp1safe`,
`.csharp3noqueries`), so ordinary `.cs` files are not claimed.

`CSharp11` through `CSharp15` do not load yet. Their `RawStringLiterals` module
uses Nitrogen constructs Nitride does not implement: a `boundary` bound to a
CSNitrogen host function, `lexical { fragment … match … }` blocks with
`capture`/`run` delimiter counting, and `text`, `bounded`, `parse` and `spaced`.
Preparing those profiles reports the first unsupported construct.

```sh
./target/release/nitride parse languages/csharp/CSharp6/CSharp6.nproj file.cs
```

These are syntax-only grammars, as CSNitrogen's raw compositions are. They do not
include CSNitrogen's C# runtime layer: conditional-compilation preprocessing,
historical Unicode trivia policies and post-parse source checks. Coverage of
CSharp6 and later is partial, as it is in CSNitrogen.

## Provenance

[provenance.json](provenance.json) records the CSNitrogen revision, each
profile's grammar list and the SHA-256 of every grammar. Grammars come from a
committed revision, never a working tree, and keep their bytes
(`.gitattributes`). To update or check them:

```sh
python3 scripts/vendor_csharp.py --source ../CSNitrogen [--commit REV]
python3 scripts/vendor_csharp.py --check
```

Parse parity with Nitrogen's generated parser for the same revision is measured
with CSNitrogen's `eng/nitride-parity` tool.

## Ambiguous `nameof`

CSharp6 and later make `nameof(x)` tie with the invocation `nameof(x)` where both
readings parse. As in Nitrogen, the parse succeeds with an Ambiguous node whose
children are both readings, and one error diagnostic (category `ambiguity`) per
Ambiguous node. `nitride parse` lists both readings under the enclosing node and
reports the tie in `diagnostics`; the editor shows it as an error. CSNitrogen's
C# 6 policy sanctions this tie; Nitride applies no source policy. CSNitrogen's
parity tool shows no differences on `nameof` samples in CSharp6 through CSharp14,
and every other measured file matches Nitrogen's tree.

[languages/csharp4](../csharp4) is a separate, older CSharp4 snapshot that the
benchmarks, `--parse-csharp4` and the Roslyn/Nitrogen reference fixtures pin. The
workspace serves `.csharp4` from this suite.
