"""Generated benchmark sources, whole and damaged.

`generated` writes the Engine test language, which `nitride-profile engine` and
the compiler audit compile in. `grammar` writes Nitride's own grammar language,
which a server reads from this repository's workspace.
"""


def generated(size):
    out = ["use System;\nuse System.Linq;\n"]
    length, index = len(out[0]), 0
    while length < size:
        block = (f"type N{index} {{ type C{index}<T> {{\n"
                 f"int f{index} = {index};\n"
                 f"string Name {{ get; set; }}\n"
                 f"int F(int x) {{ if (x > {index}) {{ return x * 2 + f{index}; }} else {{ while (i < x) {{ x = x + i; }} return x; }} }}\n"
                 f"void Q() {{ var xs = from a in new List({index}, 2, 3) where a > 1 select a * 2; Func<int, int> g = (y) => y + {index}; g(1); }}\n"
                 "} }\n")
        out.append(block)
        length += len(block)
        index += 1
    return "".join(out)


def grammar(size):
    out, length, index = [], 0, 0
    while length < size:
        block = (f"syntax module N{index}\n{{\n"
                 f"  token Name = ['a'..'z']+;\n"
                 f"  token Number = ['0'..'9']+;\n"
                 f"  function Count(n: Grammar.Int): Grammar.Rule = [char({index} + n)];\n"
                 f"  syntax Start = Items:(Name / \"k{index}\" Number)*;\n"
                 f"  extensible syntax Expr\n  {{\n"
                 f"    | Num = Value:Number\n"
                 f"    | Add = Left:Expr \"+\" Right:Expr precedence {index % 100 + 1}\n"
                 "  }\n}\n")
        out.append(block)
        length += len(block)
        index += 1
    return "".join(out)


def damaged(source, pattern):
    middle = len(source) // 2
    if pattern == "one":
        at = source.index(";", middle)
        return source[:at] + source[at + 1:]
    if pattern == "dense":
        return source.replace("return x;", "return x")
    if pattern == "junk":
        at = source.index("return", middle)
        return source[:at] + ("@ " * 64) + source[at:]
    if pattern == "truncated":
        return source[:len(source) * 3 // 4]
    raise ValueError(pattern)
