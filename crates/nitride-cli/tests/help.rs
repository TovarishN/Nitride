use std::process::{Command, Output};

fn nitride(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nitride"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn help_lists_the_commands_on_stdout() {
    for flag in ["--help", "-h", "help"] {
        let output = nitride(&[flag]);
        assert!(output.status.success(), "{flag}");
        assert!(output.stderr.is_empty(), "{flag}");
        let text = String::from_utf8(output.stdout).unwrap();
        for command in [
            "new",
            "test",
            "library",
            "prepare",
            "catalog",
            "interface",
            "binding",
            "conform",
            "parse",
            "run",
            "debug",
            "lsp",
            "extension",
        ] {
            assert!(
                text.contains(&format!("\n  {command}")),
                "{flag} omits {command}"
            );
        }
    }
}

#[test]
fn malformed_command_lines_report_usage() {
    for args in [&[][..], &["--unknown"], &["parse", "only-a-project.nproj"]] {
        let output = nitride(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("usage: nitride"));
    }
}

#[test]
fn an_unreadable_source_names_the_path() {
    let output = nitride(&["no-such-command"]);
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("cannot read no-such-command"), "{error}");
    assert!(error.contains("nitride --help"), "{error}");
}
