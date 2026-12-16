//! `nitride extension` as a command; the generator has its own tests.
use std::process::Command;

#[test]
fn prints_the_folders_and_explains_errors() {
    let out = std::env::temp_dir().join(format!("nitride-cli-extension-{}", std::process::id()));
    let description = out.with_extension("json");
    let text = r#"{"id":"x","name":"X","version":"1.0.0","publisher":"p","description":"d",
        "repository":"r","license":"MIT","server":{"program":"x"},
        "languages":[{"id":"x","name":"X","extensions":[".x"]}]}"#;
    std::fs::write(&description, text).unwrap();
    let run = |more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_nitride"))
            .arg("extension")
            .arg(&description)
            .args(more)
            .output()
            .unwrap()
    };
    let written = run(&["--out", out.to_str().unwrap()]);
    let printed = String::from_utf8(written.stdout).unwrap();
    let folders = ["vscode", "zed"].map(|editor| out.join(editor).display().to_string());
    assert_eq!(printed.lines().collect::<Vec<_>>(), folders);
    let missing = run(&[]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--out <folder>"));
    std::fs::remove_dir_all(&out).unwrap();
    std::fs::remove_file(description).unwrap();
}
