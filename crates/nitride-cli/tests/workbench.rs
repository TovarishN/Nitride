use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../languages/portable/Portable.nproj")
}

fn sources(test: &str, first: &str, second: &str) -> (PathBuf, PathBuf) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("workbench-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let one = dir.join("declarations.portable");
    let two = dir.join("main.portable");
    std::fs::write(&one, first).unwrap();
    std::fs::write(&two, second).unwrap();
    (one, two)
}

#[test]
fn ordered_files_share_declarations_and_map_errors() {
    let (one, two) = sources("run", "let x : Scalar = 6; // no final newline", "x * 7;");
    let run = |first, second| {
        Command::new(env!("CARGO_BIN_EXE_nitride"))
            .arg("run")
            .arg(project())
            .args([first, second])
            .output()
            .unwrap()
    };
    let result = run(&one, &two);
    assert!(result.status.success(), "{result:?}");
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["values"], json!([42.0]));

    let result = run(&two, &one);
    assert_eq!(result.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(error["path"], json!(two));
    assert_eq!(error["span"], json!([0, 1]));

    let result = run(&one, &one);
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("duplicate program file"));

    std::fs::write(&one, "let x : Scalar = 6; /* incomplete comment").unwrap();
    std::fs::write(&two, "/* valid comment */ 7;").unwrap();
    let result = run(&one, &two);
    assert_eq!(result.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(error["path"], json!(one));
}

#[test]
fn debugger_stops_before_a_breakpoint_and_preserves_prior_values() {
    let (one, two) = sources("debug", "let x : Scalar = 6;", "x * 7;\nx / 0;");
    let mut child = Command::new(env!("CARGO_BIN_EXE_nitride"))
        .arg("debug")
        .arg(project())
        .args([&one, &two])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    write!(
        child.stdin.take().unwrap(),
        "break {}:2\ncontinue\nquit\n",
        two.display()
    )
    .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let events: Vec<Value> = String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events[0]["event"], "paused");
    assert_eq!(events[0]["path"], json!(one));
    assert_eq!(events[1]["value"], 6.0);
    assert_eq!(events[2]["value"], 42.0);
    assert_eq!(events[3]["event"], "paused");
    assert_eq!(events[3]["path"], json!(two));
    assert_eq!(events[3]["line"], 2);
    assert_eq!(events[4]["event"], "exit");
    assert_eq!(events[4]["stopped"], true);
    assert_eq!(events[4]["values"], json!([42.0]));
}

#[test]
fn empty_and_crlf_files_keep_local_diagnostic_spans() {
    let (one, two) = sources("locations", "", "// 😀\r\nmissing;");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_nitride"))
            .arg("run")
            .arg(project())
            .args([&one, &two])
            .output()
            .unwrap()
    };
    let result = run();
    assert_eq!(result.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(error["path"], json!(two));
    assert_eq!(error["span"], json!([9, 16]));
    assert_eq!(error["line"], 2);
    std::fs::write(&two, "42;").unwrap();
    let result = run();
    assert!(result.status.success());
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["values"], json!([42.0]));
}
