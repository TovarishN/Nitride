//! Command-line help. `--help` prints it to stdout; a malformed command line
//! reports it as the error.

pub const HELP: &str = "\
usage: nitride <command> [arguments]

Projects are `.nproj` or `project.json` manifests.

Write a language:
  new language <name> --directory <path> --extension <.suffix>
      [--kind syntax|typed] [--dry-run] [--json]
  test [<suite.ntest>...] [--case <name>] [--list] [--json | --events]
  library list [--json]                     bundled grammar libraries
  library show <name>@<version>
  prepare <project> [--output <language.json>]
  catalog [<file.ncatalog>...]
  interface [--target rust|wit|wit-binding] <project>
  binding draft <project> <interface> <component.wasm>
  conform calendar|<project>                check host bindings against their examples

Use a language:
  parse <project> <source>...
  run <project> <source>...
  debug <project> <source>...

Editors:
  lsp                                       serve the language server over stdio
  extension <description.json> --out <folder> [--editor vscode|zed]
      [--server <program> --platform <id>]

Options:
  --grant <effect>                          allow a host effect; repeatable
  -h, --help
  --version

Bundled sample languages:
  <source.portable> | --observe <source>
  --calendar | --functions | --calls | --inference | --namespaces | --power <source>
  --dates | --rewrites <source> [--today yyyy-MM-dd]
  --parse-xml | --parse-composition <source>

Engine measurements:
  --bench <source> <iterations>
  --recover <profile> <source>
  --recover-batch";
