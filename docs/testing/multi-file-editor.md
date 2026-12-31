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
result is claimed. The Zed extension crate passes its five local tests (`cargo test --locked --offline --manifest-path editors/zed/Cargo.toml`); installed-client acceptance was attempted again on the final server as described below. Installed
extensions and user preferences were left unchanged.

### Final installed-client attempt

The final native server was built at `354386f` (SHA-256
`9a7ad09d899e9552ac4f749a46119d17f8c7c8e238c08cd902b64247ed7e1d02`).
The closed-configuration lifecycle regression test covers creation, invalid
membership, fixing it, removal and recreation without file watchers. Its
first run exposed a macOS `/var` versus `/private/var` fixture alias; the
fixture was canonicalized and the focused test and full suite passed.
The final default Rust workspace (`cargo test --locked --offline --workspace`)
recorded 992 passed, zero failed, three ignored. Eleven benchmark-tool tests
passed. The current VS Code client compiled from source with 29 tests passed;
the current Zed WASI client built successfully with the pinned lock file.

| Client | Attempt and result | Evidence |
|---|---|---|
| VS Code 1.151.1 (bundle version), Nitride extension 0.5.0 | Fresh client bundle and native binary, isolated extension host. Application exited with signal 6 before an extension-host result or log. | [Raw attempt](multi-file-vscode-2026-12-31.json) |
| Zed 1.33.0 | Freshly built WASI component, installed prebuilt grammar, isolated CLI probe. CLI exited 1 with `Handshake before Zed spawn: Unknown Mach error: 44c`. No `didOpen` or diagnostics observed. | [Raw attempt](multi-file-zed-2026-12-31.json) |

These are unavailable installed-client acceptance environments, not passing
GUI tests or demonstrated Nitride protocol failures. Manual checks remain
open and must not be inferred from the Rust wire tests, JavaScript tests or
WASI build. The implementation and reproducible acceptance fixtures are
complete; the installed-client gate is explicitly left unverified. No user
editor preferences or installed extensions were changed.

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


## Integration recheck

After merging current main (`7bcbcb8`) and adding the cross-file reference
regression, the rebuilt server at `ecf8769` has SHA-256
`ccca237cab5ccf253c5d1761b60be61ecda683e4b1912bb075be9330e2edc4f1`.
The full Rust workspace passed **995 tests**, zero failed and three ignored.
All-target/all-feature Clippy, formatting, 63 release/benchmark Python tests,
29 VS Code extension tests, version verification and archive integrity checks
passed. The integrated references test verifies exact local UTF-16 positions,
CRLF, declaration inclusion, highlighting and shadowing.

The installed-client probes were repeated with the rebuilt server and compiled
client. [VS Code](multi-file-vscode-pr.json) again aborted before extension
host startup, and a separate standard macOS [LaunchServices launch](multi-file-vscode-launchservices-pr.json)
returned `kLSNoExecutableErr` before execution. [Zed](multi-file-zed-pr.json)
again failed the Mach handshake before spawning, with no LSP messages. No actual
editor-host pass is claimed; the isolated environment cannot start either app.
The existing manual acceptance recipe remains applicable on a working GUI
session. No installed extension or user settings were changed.

## Gravity runtime follow-up

The grouped rename implementation now reparses and checks the proposed edit,
compares declaration identities/types and reference targets, and refuses partial
or captured edits. Grouped hints are evaluated on request for complete
programs with pure builtin handlers and constant builtin values only. Runtime
input, time-dependent or external binding values are not guessed. Nine
`programs` protocol tests passed, including UTF-16/CRLF locations, rename
collision and damaged-member refusal, fresh hints after edits and absent
runtime input hints.

The VS Code harness now checks a returned whole-program rename edit and a
grouped hint before continuing its existing undo/close/reorder sequence.
On the fresh native binary (SHA-256
`144d7d8eb61594b299bb95f3c8617457a1d428281b871cda62eb4b766fd51475`),
the disposable VS Code host exited with signal 6 before an extension result.
The Zed CLI again reported the Mach handshake error before didOpen.
See [VS Code attempt](gravity-vscode-2026-12-31.json) and
[Zed attempt](gravity-zed-2026-12-31.json). Existing extensions and preferences
were left intact. GUI acceptance remains unavailable.

For a manual check, in the disposable two-file workspace request a rename
from the use of `x` to `total`, inspect both file edits, apply and undo, then
verify that `x * 7` shows `= 42` and an unsaved change of the declaration
to 2 changes the hint to `= 14`. A malformed member must suppress rename and
hints. Open the Gravity controller's two source files as an ordered program
and verify the typed references without invented torque value hints.
