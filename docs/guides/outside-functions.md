# Functions from your own program

Some languages need a decision a grammar cannot make cheaply: where an
interpolation hole ends, whether a `=>` lies ahead, or which `#if` sections are
active. A grammar names such a function, and the program that loads the grammar
supplies it. The `nitride` program supplies only the C# functions, which are moving
to [CSNitride](https://github.com/TovarishN/CSNitride), and refuses a grammar that
names any other.

| In the project | Rust type | What it answers |
|---|---|---|
| `boundary B = Name;` used by `bounded(B) { … }` | `boundary::Finder` | The end of the bounded text |
| `boundary B = Name;` used by `scan(B)` | `boundary::ScanFinder` | Whether a scan ahead passes |
| `trivia name;` in the `.nproj` | `natives::Preprocessor` | The text with directives masked |

List the functions in a `nitride_core::natives::Natives` table. Each entry has
the name the grammar uses and the function's Rust path, which generated code
calls directly. Pass the table to the function ending in `_in`:

- `nitride::build::compile_project_in` in a build script;
- `nitride_prepare::prepare_project_in` and `LoadedLanguage::load_in` at run time;
- `nitride_lsp::ServeOptions { natives, .. }` for a language server.

The functions without `_in` use the C# table until it moves. An unknown name is an error that
lists the available ones.

A `ScanFinder` reads through `boundary::Text`, which records what it read, so an
edit there reparses the node. When several alternatives run the same scan at one
position, `Text::remember` keeps its answer. Name each kind of scan differently,
and give each its own slot: scans sharing one are right but run again.

The [engine fixture](../../crates/nitride-engine-fixture/src/natives.rs) is a small
complete example, and [CSNitride](https://github.com/TovarishN/CSNitride) a large one.
