# C# profiles

Every named C# profile of [CSNitrogen](https://github.com/TovarishN/CSNitrogen),
vendored as Nitride projects: `CSharp1` through `CSharp14`, `CSharp7_1` through
`CSharp7_3`, and `CSharp1Safe` (CSharp1 without `unsafe`). Each folder holds one
`.nproj` over the shared modules in [Grammars](Grammars), in CSNitrogen's order,
from `CSharp.CompilationUnits.CompilationUnit`. The extension is the profile name
in lower case (`.csharp1` … `.csharp14`, `.csharp7_1`, `.csharp1safe`), so
ordinary `.cs` files are not claimed.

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

## Known gap

CSharp6 and later make `nameof(x)` tie with the invocation `nameof(x)` where both
readings parse. Nitrogen keeps such a tie as an `Ambiguous` node with an error
diagnostic, which CSNitrogen's C# 6 policy then sanctions; Nitride rejects the
parse. Until Nitride represents ambiguity, those profiles reject such `nameof`
uses. Every other measured file matches Nitrogen's tree.

[languages/csharp4](../csharp4) is a separate, older CSharp4 snapshot that the
benchmarks, `--parse-csharp4` and the Roslyn/Nitrogen reference fixtures pin. The
workspace serves `.csharp4` from this suite.
