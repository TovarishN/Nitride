# Editor extensions

`nitride extension` writes a VS Code and a Zed extension for a language server,
such as a program that embeds `nitride_lsp::serve` with its own languages.

```sh
nitride extension extension.json --out dist
```

This writes `dist/vscode` and `dist/zed`, and prints both folders. Running it
again replaces what it wrote and keeps what a build added, such as
`node_modules`. It refuses a folder it did not make. `--editor vscode` or
`--editor zed` writes only one.

## The description

```json
{
  "id": "calc",
  "name": "Calculator",
  "version": "0.1.0",
  "publisher": "example",
  "description": "Diagnostics and outline for calculator files.",
  "repository": "https://github.com/example/calc",
  "license": "MIT",
  "server": { "program": "calc-server", "arguments": ["lsp"] },
  "languages": [
    {
      "id": "calc",
      "name": "Calculator",
      "extensions": [".calc"],
      "lineComment": "//",
      "blockComment": ["/*", "*/"]
    }
  ]
}
```

Paths are relative to the description. An unknown key is an error. Optional keys:

| Key | Meaning |
| --- | --- |
| `licenseFile` | The licence text to ship. |
| `languages[].existing.vscode` | A language VS Code already has for these files, by identifier. The file types join it, with its colours. |
| `languages[].existing.zed` | A language of another Zed extension for these files, by name. That extension keeps the files while it is on, so the server also runs there. |
| `settings.languageVersion` | `values` and `default`. The server receives the choice as the `languageVersion` initialization option. |
| `zed.grammar` | A Tree-sitter grammar for Zed's colours: `name` (as in the parser), `repository`, `rev` (a full commit hash) and `queries` (a folder of `.scm` files). |

The extensions send `"formatting": false` to the server, since another extension
may format the same files, and a `nitride_lsp` server then offers no formatting.
In Zed, `"formatting": true` in the initialization options turns it on. A
program's built-in languages are never formatted.

## VS Code

```sh
nitride extension extension.json --out dist --editor vscode \
    --server target/release/calc-server --platform darwin-arm64
cd dist/vscode
npm ci && npm run compile && npm test && npm run package
```

This makes a VSIX with the server inside, for that platform. Without `--server`,
users need the program on PATH. The `calc.server.path` setting comes first, then
the bundled server, then PATH. Changing a setting restarts the server.

## Zed

Run `zed: install dev extension` in Zed and choose `dist/zed`. Zed compiles it,
which needs Rust from rustup. To check it yourself:

```sh
cd dist/zed
cargo test
cargo build --release --target wasm32-wasip2
```

Zed extensions do not contain programs: the server must be on PATH, or named in
Zed's settings as `lsp.calc.binary.path`. `lsp.calc.initialization_options`
selects a language version.
