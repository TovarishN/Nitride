---
name: nitride
description: Work on the Nitride Rust language engine, grammar and catalog sources, host bindings, CLI, language server, and semantic IntelliSense in Zed or VS Code plugins in the Nitride repository.
---

# Nitride development

Use the [current project status](../../docs/project/status.md) to establish supported behavior and the [architecture](../../docs/project/architecture.md) to find the owning crate. Nitride is an independent native Rust engine. Treat Nitrogen behavior as a reference where the relevant profile uses it. Ordinary native builds and language preparation do not require .NET.

## Find the owning layer

- For parsing, recovery, binding, HIR, or execution behavior, start in `crates/nitride-core`. For project manifests, grammar or catalog preparation, start in `crates/nitride-prepare`. For generated tables and loaded languages, start in `crates/nitride-codegen`.
- For language changes, start with the owning `.ngr`, `.ncatalog`, `.nbind`, and project manifest. Cargo generates tables for bundled profiles. Read the relevant [authoring](../../docs/guides/authoring.md), [catalog](../../docs/guides/catalog-language.md), or [host binding](../../docs/guides/host-binding.md) guide.
- For embedding, start with the `nitride` facade and the [embedding guide](../../docs/guides/embedding.md). For editor behavior shared across clients, trace the request through `crates/nitride-lsp` before changing client code. For client-specific behavior, inspect the [Zed README](../../editors/zed/README.md) or [VS Code README](../../editors/vscode/README.md).

## Develop IDE plugins with semantic IntelliSense

Nitride IDE plugins must provide **Go to Definition**, **Code Completion**, and
**Hover** for the languages and file types they register. Use the language
server's semantic model for symbol queries, and keep editor-specific code
focused on language registration, server launch, and request routing.

- **Go to Definition** (`textDocument/definition`) resolves a reference to its
  declaration URI and range, including declarations in another file.
- **Code Completion** (`textDocument/completion`) offers symbols and members
  valid at the cursor. Return edit ranges in the original document and support
  incomplete source, such as a partially typed member access.
- **Hover** (`textDocument/hover`) shows the resolved symbol, its type or
  signature when available, and documentation when present.

Advertise these capabilities at initialization and verify that the editor
attaches the intended server to the actual file type. For host languages, use
the host's semantic provider for its symbols and Nitride for extension syntax.
If the host reads a projection, map positions and edits back to the original
buffers and refresh the projection when unsaved source or grammar changes.

Exercise all three features in LSP tests and in the installed plugin. Check a
cross-file definition, a completion that inserts the expected text, and a
hover that shows the resolved symbol. Repeat with an unsaved edit that changes
a semantic result. Compare the running server's executable and build with the
freshly built artifact. Restart the editor's server when the running build is
stale, then repeat the checks in the target editor.

## Verify through the affected entry point

- Run focused Rust checks from the repo root, for example `cargo test --locked -p nitride-lsp --test navigation` for navigation changes. Use the [language testing guide](../../docs/guides/language-testing.md) for DSL behavior with an existing `.ntest` suite.
- The CLI's default features enable WebAssembly component execution and component-backed LSP evaluation. Use `--no-default-features` for a smaller build when the behavior under test does not require components.
- Zed has a separate Cargo workspace. Run `cargo test --locked --manifest-path editors/zed/Cargo.toml` for the extension crate, and follow its README to prepare an installable dev extension when checking editor behavior. Use the editor entry point when the change depends on task discovery, language registration, or rendering.
- For parser performance claims, use the maintained workflows in the [documentation index](../../docs/README.md). Record the profile, inputs and build mode, and distinguish strict parsing, recovery and incremental edits.
