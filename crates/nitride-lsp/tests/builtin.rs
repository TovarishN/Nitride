//! Languages a program builds in, with host functions of its own: the Engine
//! language, whose functions only its fixture crate has.
mod support;
use nitride_core::{CancellationToken, with_cancellation};
use nitride_engine_fixture::{GRAMMAR, NATIVES, PROJECT, SAMPLE};
use nitride_lsp::registry::Registry;
use nitride_lsp::{BuiltinLanguage, Builtins, OutlineRule, ServeOptions, analysis};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use support::*;

/// Engine, and a second language of the same suffix, whose only text is
/// `later`.
const LATER: &str = "syntax module Later { syntax File = \"later\"; }";
static BUILTINS: Builtins = Builtins {
    languages: &[
        BuiltinLanguage {
            name: "Engine",
            project: "engine/Engine.nproj",
            extensions: &[".engine"],
        },
        BuiltinLanguage {
            name: "Later",
            project: "later/Later.nproj",
            extensions: &[".engine"],
        },
    ],
    files: &[
        ("engine/Engine.nproj", PROJECT),
        ("engine/Engine.ngr", GRAMMAR),
        (
            "later/Later.nproj",
            "language Later { extensions .engine; grammar ../shared/Later.ngr; start Later.File; }",
        ),
        ("shared/Later.ngr", LATER),
    ],
    versioned: Some((".engine", "Engine")),
    outline: &[
        OutlineRule {
            rule: "Engine.Use",
            name: &["Path"],
            kind: 2,
        },
        OutlineRule {
            rule: "Engine.Type",
            name: &["Name"],
            kind: 5,
        },
        OutlineRule {
            rule: "Engine.PlainMethod",
            name: &["Name"],
            kind: 6,
        },
        OutlineRule {
            rule: "Engine.Local",
            name: &["Type", "Path"],
            kind: 13,
        },
        OutlineRule {
            rule: "Engine.NoSuchRule",
            name: &["Name"],
            kind: 5,
        },
    ],
};

fn options(debounce: Duration) -> ServeOptions {
    ServeOptions {
        debounce,
        natives: NATIVES,
        builtins: Some(&BUILTINS),
    }
}

/// A session that names `version`; returns every server message.
fn run(root: &Path, version: Option<&str>, messages: Vec<Value>) -> Vec<Value> {
    let options = version.map(|version| json!({"languageVersion": version}));
    run_with(root, options.unwrap_or_default(), messages)
}

fn run_with(root: &Path, initialization: Value, messages: Vec<Value>) -> Vec<Value> {
    let mut first = initialize(1, root);
    first["params"]["initializationOptions"] = initialization;
    let mut input = frame(&first);
    for message in &messages {
        input.extend(frame(message));
    }
    input.extend(frame(&request(9999, "shutdown", Value::Null)));
    input.extend(frame(&notification("exit", Value::Null)));
    let mut output = Vec::new();
    nitride_lsp::serve(
        std::io::Cursor::new(input),
        &mut output,
        options(Duration::ZERO),
    )
    .unwrap();
    unframe(&output)
}

fn tokens(id: u64, path: &Path) -> Value {
    request(
        id,
        "textDocument/semanticTokens/full",
        json!({"textDocument":{"uri":uri(path)}}),
    )
}

fn shown(messages: &[Value]) -> Vec<&str> {
    messages
        .iter()
        .filter(|m| m["method"] == "window/showMessage")
        .map(|m| m["params"]["message"].as_str().unwrap())
        .collect()
}

#[test]
fn a_builtin_language_serves_a_file_without_a_workspace() {
    let root = scratch("builtin-serves");
    let path = root.join("a.engine");
    let messages = run(&root, None, vec![open(&path, SAMPLE), tokens(2, &path)]);
    assert_eq!(diagnostics(&messages, &path), json!([]));
    let data = &response(&messages, 2)["result"]["data"];
    assert!(data.as_array().unwrap().len() > 100, "{data}");
    assert!(shown(&messages).is_empty());

    let broken = run(&root, None, vec![open(&path, "type A { int }")]);
    assert_ne!(diagnostics(&broken, &path), json!([]));
}

#[test]
fn builtins_load_on_first_use() {
    let mut registry = Registry::new(NATIVES, Some(&BUILTINS), None);
    registry.reload(&[scratch("builtin-lazy")], &|_| None);
    assert!(registry.loaded_builtins().is_empty());
    let copy = registry.clone();
    let path = PathBuf::from("/x/a.engine");
    assert!(analysis::analyze(&copy, Path::new("/x/a.txt"), "", &|_| None).is_none());
    assert!(registry.loaded_builtins().is_empty());
    // Analysis runs on a copy of the registry; what it loads is shared.
    assert!(analysis::analyze(&copy, &path, SAMPLE, &|_| None).is_some());
    assert_eq!(registry.loaded_builtins(), ["Engine"]);
}

#[test]
fn a_cancelled_first_analysis_still_leaves_a_working_language() {
    let path = Path::new("/x/a.engine");
    // An edit can supersede the analysis at any of its checks.
    for checks in [1, 2, 3, 5, 10, 100] {
        let registry = Registry::new(NATIVES, Some(&BUILTINS), None);
        let seen = AtomicUsize::new(0);
        let token = CancellationToken::from_predicate(move || {
            seen.fetch_add(1, Ordering::Relaxed) >= checks
        });
        let _ = with_cancellation(&token, || {
            analysis::analyze(&registry, path, SAMPLE, &|_| None)
        });
        let analysis = analysis::analyze(&registry, path, SAMPLE, &|_| None).unwrap();
        assert!(
            analysis.problems.is_empty(),
            "{checks}: {:?}",
            analysis.problems
        );
    }
}

#[test]
fn the_version_option_selects_the_language() {
    let root = scratch("builtin-version");
    let path = root.join("a.engine");
    let named = run(&root, Some("Later"), vec![open(&path, "later")]);
    assert_eq!(diagnostics(&named, &path), json!([]));
    let default = run(&root, None, vec![open(&path, "later")]);
    assert_ne!(diagnostics(&default, &path), json!([]));
}

#[test]
fn an_unknown_version_keeps_the_default_and_warns() {
    let root = scratch("builtin-unknown");
    let path = root.join("a.engine");
    let messages = run(&root, Some("Sooner"), vec![open(&path, SAMPLE)]);
    assert_eq!(
        shown(&messages),
        ["Unknown language version Sooner; using Engine. Available: Engine, Later."]
    );
    assert_eq!(diagnostics(&messages, &path), json!([]));
}

#[test]
fn a_version_can_be_written_without_the_languages_name() {
    let version = |name: &str| BUILTINS.version(name).ok();
    for name in ["Later", "later", "LATER"] {
        assert_eq!(version(name), Some("Later"), "{name}");
    }
    for name in ["", "ater", "Sooner", "7", "_"] {
        assert_eq!(version(name), None, "{name}");
    }
    static NUMBERED: Builtins = Builtins {
        languages: &[
            BuiltinLanguage {
                name: "Lang7",
                project: "a",
                extensions: &[],
            },
            BuiltinLanguage {
                name: "Lang7_3",
                project: "b",
                extensions: &[],
            },
        ],
        files: &[],
        versioned: None,
        outline: &[],
    };
    for (name, expected) in [
        ("7", "Lang7"),
        ("7.3", "Lang7_3"),
        ("7_3", "Lang7_3"),
        ("lang7.3", "Lang7_3"),
    ] {
        assert_eq!(NUMBERED.version(name), Ok(expected), "{name}");
    }
    assert!(NUMBERED.version("7.30").is_err());
}

#[test]
fn a_version_that_is_not_text_is_read_or_reported() {
    let root = scratch("builtin-number");
    let path = root.join("a.engine");
    for (value, shown_as) in [
        (json!(14), "14"),
        (json!(7.5), "7.5"),
        (json!(true), "true"),
    ] {
        let options = json!({"languageVersion": value});
        let messages = run_with(&root, options, vec![open(&path, SAMPLE)]);
        assert_eq!(
            shown(&messages),
            [format!(
                "Unknown language version {shown_as}; using Engine. Available: Engine, Later."
            )]
        );
        assert_eq!(diagnostics(&messages, &path), json!([]));
    }
    let null = run_with(&root, json!({"languageVersion": null}), vec![]);
    assert!(shown(&null).is_empty());
}

/// The formatter indents by braces alone, which is not how every language is
/// written: it would flatten a continued expression.
#[test]
fn builtin_languages_are_not_formatted() {
    let root = scratch("builtin-format");
    let path = root.join("a.engine");
    let text = "type A {\n  int B() {\n    return a\n        .b;\n  }\n}\n";
    let format = |id, path: &Path| {
        request(
            id,
            "textDocument/formatting",
            json!({"textDocument":{"uri":uri(path)},"options":{"tabSize":2,"insertSpaces":true}}),
        )
    };
    let grammar = root.join("a.ngr");
    let messages = run(
        &root,
        None,
        vec![
            open(&path, text),
            format(2, &path),
            open(&grammar, "syntax module A\n{\nsyntax B = \"b\";\n}\n"),
            format(3, &grammar),
        ],
    );
    assert_eq!(diagnostics(&messages, &path), json!([]));
    assert_eq!(response(&messages, 2)["result"], json!([]));
    assert_ne!(response(&messages, 3)["result"], json!([]));
}

#[test]
fn a_client_can_turn_formatting_off() {
    let root = scratch("builtin-no-format");
    let offered = |options: Value| {
        let messages = run_with(&root, options, vec![]);
        let capabilities = response(&messages, 1)["result"]["capabilities"].clone();
        [
            "documentFormattingProvider",
            "documentRangeFormattingProvider",
            "documentOnTypeFormattingProvider",
        ]
        .map(|key| !capabilities[key].is_null())
    };
    assert_eq!(offered(Value::Null), [true; 3]);
    assert_eq!(offered(json!({"formatting": true})), [true; 3]);
    assert_eq!(offered(json!({"formatting": false})), [false; 3]);
}

#[test]
fn workspace_languages_win_over_builtins() {
    let root = scratch("builtin-workspace");
    let grammar = root.join("Mine.ngr");
    let text = |word: &str| format!("syntax module Mine {{ syntax File = \"{word}\"; }}");
    std::fs::write(&grammar, text("mine")).unwrap();
    std::fs::write(
        root.join("nitride.nproj"),
        "language Mine { extensions .engine; grammar Mine.ngr; start Mine.File; }",
    )
    .unwrap();
    let path = root.join("a.engine");
    let messages = run(
        &root,
        None,
        vec![
            open(&path, "mine"),
            marker(2),
            open(&grammar, &text("mine")),
            change(&grammar, 2, &text("yours")),
            marker(3),
        ],
    );
    let before = &messages[..messages.iter().position(|m| m["id"] == 2).unwrap()];
    assert_eq!(diagnostics(before, &path), json!([]));
    assert_ne!(diagnostics(after(&messages, 2), &path), json!([]));
}

#[test]
fn builtin_extensions_are_reported_to_the_client() {
    let root = scratch("builtin-extensions");
    let messages = run(
        &root,
        None,
        vec![request(2, "nitride/languageExtensions", json!({}))],
    );
    assert_eq!(response(&messages, 2)["result"], json!([".engine"]));
}

#[test]
fn a_builtin_project_can_be_prepared_without_a_server() {
    let prepare = |project| {
        nitride_prepare::prepare_project_in(Path::new(project), &BUILTINS, &NATIVES)
            .map(|prepared| prepared.data["start"].clone())
            .map_err(|e| e.to_string())
    };
    assert_eq!(prepare("later/Later.nproj"), Ok(json!("Later.File")));
    assert!(
        prepare("later/Missing.nproj")
            .unwrap_err()
            .contains("no such built-in file")
    );
}

/// `(kind, name, source of its range, children)` of each symbol.
fn outline(text: &str) -> Vec<(u64, String, String, usize)> {
    // Each call its own folder: the tests run side by side.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = scratch(&format!("builtin-outline-{call}"));
    let path = root.join("a.engine");
    let symbols = request(
        2,
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":uri(&path)}}),
    );
    let messages = run(&root, None, vec![open(&path, text), symbols]);
    fn add(symbols: &Value, text: &str, out: &mut Vec<(u64, String, String, usize)>) {
        for symbol in symbols.as_array().unwrap() {
            let at = |end: &str| symbol["range"][end]["character"].as_u64().unwrap() as usize;
            out.push((
                symbol["kind"].as_u64().unwrap(),
                symbol["name"].as_str().unwrap().to_owned(),
                text[at("start")..at("end")].to_owned(),
                symbol["children"].as_array().unwrap().len(),
            ));
            add(&symbol["children"], text, out);
        }
    }
    let mut out = Vec::new();
    add(&response(&messages, 2)["result"], text, &mut out);
    out
}

#[test]
fn outline_rules_name_and_nest_the_symbols() {
    let text = "type A { type B { int F() { a.b c; } } }";
    let symbol = |kind, name: &str, range: &str, children| {
        (kind, name.to_owned(), range.to_owned(), children)
    };
    assert_eq!(
        outline(text),
        [
            symbol(5, "A", text, 1),
            symbol(5, "B", "type B { int F() { a.b c; } }", 1),
            symbol(6, "F", "int F() { a.b c; }", 2),
            // Several names in one declaration each have their own range.
            symbol(13, "a", "a", 0),
            symbol(13, "b", "b", 0),
        ]
    );
    // A single name stands for its whole declaration.
    assert_eq!(outline("use a;"), [symbol(2, "a", "use a;", 0)]);
}

#[test]
fn an_outline_survives_errors_and_skips_missing_names() {
    let names: Vec<_> = outline("type A { int F() { 1 } } type { }")
        .into_iter()
        .map(|s| s.1)
        .collect();
    assert_eq!(names, ["A", "F"]);
}
