# Multi-file typed editor verification

The first implementation is based on `dc0ea95`. Source-map refactoring
(`e42ecd1`) and grouped LSP support (`4e568a4`) were checked locally.

- Baseline CLI workbench tests passed. Expanded CLI workbench and shared
  source-map tests passed.
- The full Rust workspace after grouped editor implementation recorded
  988 passed, zero failed, three ignored.
- Focused wire tests cover ordered membership, unsaved edits, cross-file
  definition/hover/completion, UTF-16 replacement ranges, closing a member,
  order changes, duplicate membership and an invalid closed configuration.
- A paused background job test changes a closed dependency after analysis
  and before publication. The unrelated request completes while the job is
  held; only the fresh diagnostic is published after release.
- The generated VS Code client watches member and configuration files.

## Installed editors

A disposable VS Code extension-host check is available via
`scripts/program_editor_acceptance.py`. It copies the installed 0.4.0
extension into an isolated folder and substitutes the newly built native
server. The local attempt using the installed Code executable exited with
signal 6 before an extension-host result was produced. No installed-client
result is claimed. The Zed extension crate passes its five local tests (`cargo test --locked --offline --manifest-path editors/zed/Cargo.toml`); installed-client acceptance has not yet been performed. Installed
extensions and user preferences were left unchanged.

### Repeat the acceptance checks

Use a fresh native server and the built client for the same checkout. The
extended VS Code harness now checks a real editor undo, closing the declaration
buffer, a closed dependency disk edit, and writing a reordered configuration.
It records the extension bundle and server hashes, plus the client version
when the host can start. It uses disposable extensions and user-data folders.

```sh
cargo build --locked --release -p nitride-cli --no-default-features --bin nitride
npm --prefix editors/vscode ci
npm --prefix editors/vscode run compile
python3 scripts/program_editor_acceptance.py \
  --code '/Applications/Visual Studio Code.app/Contents/MacOS/Code' \
  --extension editors/vscode --binary target/release/nitride \
  --output target/reports/program-vscode.json
```

The Zed probe launches its installed CLI with an isolated user-data directory,
current language client component, a prebuilt Nitride grammar and the fresh
native binary. It records only the disposable workspace's initial LSP traffic.
A clean diagnostic from the main file is a handshake check, not manual GUI
acceptance or evidence of unsaved edits.

```sh
cargo build --manifest-path editors/zed/Cargo.toml --locked --release --target wasm32-wasip2
python3 scripts/program_zed_probe.py \
  --zed '/Applications/Zed.app/Contents/MacOS/cli' \
  --binary target/release/nitride \
  --extension-wasm editors/zed/target/wasm32-wasip2/release/nitride_zed.wasm \
  --grammar-wasm /path/to/installed/nitride/grammars/nitride.wasm \
  --output target/reports/program-zed.json
```

For a manual check, copy `languages/portable` under a disposable workspace
as `portable`, and create the following files:

| File | Text |
|---|---|
| `nitride.nproj` | `workspace { include portable; }` |
| `nitride.program.json` | `{"files":["declarations.portable","main.portable"]}` |
| `declarations.portable` | `let x : Scalar = 6; // no final newline` |
| `main.portable` | `x * 7;` |

Configure the fresh server using the editor's binary override. In Zed, add
`"file_types": {"Nitride Program": ["portable"]}` to the workspace's
`.zed/settings.json` and use the explicit `lsp.nitride.binary.path` and
`arguments: ["lsp"]` settings described in [the Zed guide](../../editors/zed/README.md).
Then verify the following in both clients:

1. Open both program files. No unresolved-name diagnostic should appear.
   Definition from `x` in `main.portable` targets line 1, column 5 in
   `declarations.portable`; hover reports `Scalar`.
2. Replace the main expression temporarily with `x` and invoke completion at
   the end of the identifier. `x` is offered. Undo the temporary edit.
3. Rename only the `x` declaration to `y` without saving. The use of `x` becomes
   unresolved. Undo; the diagnostic disappears and definition works again.
4. Close the clean declaration buffer. Change its disk contents to `let y : Scalar = 6;`.
   A fresh request in the main file must not return the old target. Restore
   the declaration on disk and verify the target again.
5. Reverse the file order in the configuration, then restore it. The fresh
   definition/diagnostic changes with the order. The CLI must agree when
   invoked with the corresponding order of file arguments.

Record the exact client version, native binary hash and any failed or
unavailable checks separately from the LSP tests.
