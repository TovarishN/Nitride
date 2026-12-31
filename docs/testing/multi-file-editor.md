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
