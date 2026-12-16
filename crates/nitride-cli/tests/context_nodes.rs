//! Which rules that test context leave a node, as observations show them.
use std::path::{Path, PathBuf};

/// A fresh temporary directory holding `files`.
fn directory(files: &[(&str, &str)]) -> PathBuf {
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "nitride-context-nodes-{}-{call}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    for (name, text) in files {
        std::fs::write(directory.join(name), text).unwrap();
    }
    directory
}

/// The rule of each node `manifest`'s language observes in `source`.
fn rules(manifest: &Path, source: &Path) -> Vec<String> {
    let observation =
        &nitride_cli::parse_project(manifest, &[source.display().to_string()]).unwrap()[0];
    assert_eq!(observation["ok"], true, "{observation}");
    observation["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["rule"].as_str().unwrap().to_owned())
        .collect()
}

/// As in Nitrogen, a rule whose body tests context is not an alias, though
/// specialization folds its body to one reference: its node is observed.
#[test]
fn a_context_tested_rule_keeps_its_node() {
    let root = directory(&[
        (
            "T.ngr",
            "syntax module T\n{\n context V;\n token A = \"a\";\n token B = \"b\";\n syntax Fmt = (context(V) Value:A) / (!context(V) Value:B);\n syntax Hole = \"{\" Format:Fmt? \"}\";\n syntax Start = \"x\" with(V = false) Hole;\n}\n",
        ),
        (
            "T.nproj",
            "language T\n{\n  extensions .t;\n  grammar T.ngr;\n  start T.Start;\n}\n",
        ),
        ("s.t", "x{b}"),
    ]);
    assert_eq!(
        rules(&root.join("T.nproj"), &root.join("s.t")),
        ["T.Start", "T.Hole", "T.Fmt", "T.B"]
    );
    std::fs::remove_dir_all(&root).unwrap();
}
