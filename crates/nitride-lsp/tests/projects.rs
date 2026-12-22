//! Project files in the editor: structure, colour, diagnostics, and navigation
//! from a `.nproj` to the files and start rule it names.
mod support;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use support::*;

const DATES: &str = "// Dates.\nlanguage Dates\n{\n  extensions .dates;\n  grammar Dates.ngr;\n  start Dates.Program;\n  catalog Dates.ncatalog;\n}\n";

/// A workspace whose `dates` folder holds copies of the Dates files and `DATES`.
fn dates(name: &str) -> (PathBuf, PathBuf) {
    let dir = scratch(name);
    std::fs::create_dir_all(dir.join("dates")).unwrap();
    for file in ["Dates.ngr", "Dates.ncatalog"] {
        std::fs::copy(
            repo().join("languages/dates").join(file),
            dir.join("dates").join(file),
        )
        .unwrap();
    }
    let file = dir.join("dates/Dates.nproj");
    std::fs::write(&file, DATES).unwrap();
    std::fs::write(dir.join("nitride.nproj"), "workspace { include dates; }\n").unwrap();
    (dir, file)
}

/// (line, character) of `needle` on the first line containing it.
fn find(text: &str, needle: &str) -> (u32, u32) {
    let n = text.lines().position(|l| l.contains(needle)).unwrap();
    let c = text.lines().nth(n).unwrap().find(needle).unwrap();
    (n as u32, c as u32)
}

fn ask(root: &Path, path: &Path, text: &str, method: &str, extra: Value) -> Value {
    let mut params = json!({"textDocument":{"uri":uri(path)}});
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    let messages = Session::run(root, vec![open(path, text), request(5, method, params)]);
    response(&messages, 5)["result"].clone()
}

fn definition(root: &Path, path: &Path, text: &str, needle: &str) -> Value {
    let (line, character) = find(text, needle);
    ask(
        root,
        path,
        text,
        "textDocument/definition",
        json!({"position":{"line":line,"character":character + 1}}),
    )
}

#[test]
fn nproj_document_symbols() {
    let (dir, file) = dates("nproj-symbols");
    let symbols = ask(&dir, &file, DATES, "textDocument/documentSymbol", json!({}));
    assert_eq!(symbols[0]["name"], "Dates", "{symbols}");
}

#[test]
fn definition_on_grammar_path_opens_file() {
    let (dir, file) = dates("nproj-path");
    let found = definition(&dir, &file, DATES, "Dates.ngr");
    assert_eq!(found["uri"], uri(&dir.join("dates/Dates.ngr")), "{found}");
    assert_eq!(found["range"]["start"], json!({"line":0,"character":0}));
    let found = definition(&dir, &file, DATES, "Dates.ncatalog");
    assert_eq!(
        found["uri"],
        uri(&dir.join("dates/Dates.ncatalog")),
        "{found}"
    );
}

#[test]
fn definition_on_include_opens_language_file() {
    let (dir, _) = dates("nproj-include");
    let root = dir.join("nitride.nproj");
    let text = std::fs::read_to_string(&root).unwrap();
    let found = definition(&dir, &root, &text, "dates;");
    assert_eq!(found["uri"], uri(&dir.join("dates/Dates.nproj")), "{found}");
}

#[test]
fn composition_uses_an_open_base_and_navigates_to_the_manifest() {
    let dir = scratch("nproj-composition");
    let base = dir.join("Base.nproj");
    let derived = dir.join("nitride.nproj");
    let text = "language Derived extends Base.nproj { extensions .derived; grammar Derived.ngr; }";
    std::fs::write(&derived, text).unwrap();
    std::fs::write(
        &base,
        "language Base { grammar Missing.ngr; start Base.Start; }",
    )
    .unwrap();
    std::fs::write(
        dir.join("Base.ngr"),
        "syntax module Base { extensible syntax Start { | Original = \"old\" } }",
    )
    .unwrap();
    std::fs::write(
        dir.join("Derived.ngr"),
        "syntax module Derived { extend syntax Base.Start { | Added = \"new\" } }",
    )
    .unwrap();
    let path = dir.join("example.derived");
    let messages = Session::run(
        &dir,
        vec![
            open(
                &base,
                "language Base { extensions .base; grammar Base.ngr; start Base.Start; }",
            ),
            open(&path, "new"),
            open(&derived, text),
            request(
                5,
                "textDocument/definition",
                json!({"textDocument":{"uri":uri(&derived)}, "position":{"line":0, "character":26}}),
            ),
        ],
    );
    assert_eq!(diagnostics(&messages, &path), json!([]));
    assert_eq!(response(&messages, 5)["result"]["uri"], uri(&base));
}

#[test]
fn manifest_assists_with_the_base_project_clause() {
    let dir = scratch("nproj-composition-assist");
    let file = dir.join("nitride.nproj");
    std::fs::write(dir.join("Base.nproj"), "language Base { }").unwrap();
    let text = "language Derived extends Base.nproj { extensions .derived; }";
    let result = ask(
        &dir,
        &file,
        text,
        "textDocument/hover",
        json!({"position":{"line":0,"character":18}}),
    );
    assert!(
        result["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Base.nproj"),
        "{result}"
    );
    let target = definition(&dir, &file, text, "extends");
    assert_eq!(target["uri"], uri(&dir.join("Base.nproj")), "{target}");
    let text = "language Derived ext";
    let result = ask(
        &dir,
        &file,
        text,
        "textDocument/completion",
        json!({"position":{"line":0,"character":text.len()}}),
    );
    assert_eq!(result[0]["label"], "extends", "{result}");
    let text = "language Derived extends Ba";
    let result = ask(
        &dir,
        &file,
        text,
        "textDocument/completion",
        json!({"position":{"line":0,"character":text.len()}}),
    );
    assert_eq!(result[0]["textEdit"]["newText"], "Base.nproj", "{result}");
    let text = "// comment { ; é\nlanguage Derived extends /* } */ Base.nproj {}";
    let result = ask(
        &dir,
        &file,
        text,
        "textDocument/completion",
        json!({"position":{"line":1,"character": "language Derived extends /* } */ Ba".len()}}),
    );
    let edit = &result[0]["textEdit"];
    assert_eq!(edit["newText"], "Base.nproj");
    assert_eq!(
        edit["range"]["start"]["character"],
        "language Derived extends /* } */ ".len()
    );
    assert_eq!(
        edit["range"]["end"]["character"],
        "language Derived extends /* } */ Base.nproj".len()
    );
}

#[test]
fn project_start_definition_follows_unsaved_base_manifest() {
    let dir = scratch("nproj-inherited-start");
    let derived = dir.join("nitride.nproj");
    let base = dir.join("Base.nproj");
    let text = "language Derived extends Base.nproj { extensions .derived; start Base.Start; }";
    let original = "language Base { grammar Base.ngr; start Base.Start; }";
    std::fs::write(&derived, text).unwrap();
    std::fs::write(&base, original).unwrap();
    for name in ["Base.ngr", "Alternate.ngr"] {
        std::fs::write(
            dir.join(name),
            "syntax module Base { syntax Start = \"x\"; }",
        )
        .unwrap();
    }
    let position = text.find("Base.Start").unwrap() + 1;
    let definition = |id| {
        request(
            id,
            "textDocument/definition",
            json!({
                "textDocument":{"uri":uri(&derived)}, "position":{"line":0,"character":position},
            }),
        )
    };
    let messages = Session::run(
        &dir,
        vec![
            open(&derived, text),
            definition(5),
            open(&base, original),
            change(&base, 2, &original.replace("Base.ngr", "Alternate.ngr")),
            definition(6),
        ],
    );
    for (id, name) in [(5, "Base.ngr"), (6, "Alternate.ngr")] {
        assert_eq!(
            response(&messages, id)["result"]["uri"],
            uri(&dir.join(name))
        );
    }
}

#[test]
fn composed_language_completes_and_documents_its_keyword() {
    let dir = scratch("nproj-composed-keyword");
    std::fs::write(
        dir.join("nitride.nproj"),
        "language Derived extends Base.nproj { extensions .derived; grammar Derived.ngr; }",
    )
    .unwrap();
    std::fs::write(
        dir.join("Base.nproj"),
        "language Base { grammar Base.ngr; start Base.Start; }",
    )
    .unwrap();
    std::fs::write(
        dir.join("Base.ngr"),
        "syntax module Base { extensible syntax Start { | Original = \"old\" } }",
    )
    .unwrap();
    std::fs::write(dir.join("Derived.ngr"), "syntax module Derived {\n/// A documented keyword.\ntoken Keyword = \"unless\";\nextend syntax Base.Start { | Added = Keyword }\n}").unwrap();
    let path = dir.join("example.derived");
    let result = ask(
        &dir,
        &path,
        "unless",
        "textDocument/hover",
        json!({"position":{"line":0,"character":2}}),
    );
    assert_eq!(
        result["contents"]["value"], "A documented keyword.",
        "{result}"
    );
    let target = definition(&dir, &path, "unless", "unless");
    assert_eq!(target["uri"], uri(&dir.join("Derived.ngr")), "{target}");
    assert_eq!(
        target["range"]["start"],
        json!({"line":2,"character":6}),
        "{target}"
    );
    let result = ask(
        &dir,
        &path,
        "unl",
        "textDocument/completion",
        json!({"position":{"line":0,"character":3}}),
    );
    assert_eq!(result[0]["label"], "unless", "{result}");
}

#[test]
fn syntax_token_projection_follows_unsaved_grammar_and_close() {
    let dir = scratch("live-projection");
    let grammar = dir.join("Test.ngr");
    let code = dir.join("example.test");
    let original =
        "syntax module Test { token Keyword = \"old\" => \"before\"; syntax Start = Keyword; }";
    std::fs::write(&grammar, original).unwrap();
    std::fs::write(
        dir.join("nitride.nproj"),
        "language Test { extensions .test; grammar Test.ngr; start Test.Start; }",
    )
    .unwrap();
    let tokens = |id, text| {
        request(
            id,
            "nitride/syntaxTokens",
            json!({
                "textDocument":{"uri":uri(&code)}, "text":text,
            }),
        )
    };
    let messages = Session::run(
        &dir,
        vec![
            open(&code, "old"),
            tokens(5, "old"),
            open(&grammar, original),
            change(&grammar, 2, &original.replace("\"old\"", "\"changed\"")),
            tokens(6, "old"),
            tokens(7, "changed"),
            change(&grammar, 3, &original.replace("\"before\"", "\"after\"")),
            tokens(9, "old"),
            change(&grammar, 4, &original.replace(" => \"before\"", "")),
            tokens(10, "old"),
            notification(
                "textDocument/didClose",
                json!({"textDocument":{"uri":uri(&grammar)}}),
            ),
            tokens(8, "old"),
        ],
    );
    let nodes = |id| response(&messages, id)["result"]["nodes"].clone();
    let expanded = |length, replacement| json!([{"span":[0,length],"rule":"Test.Keyword","replacement":replacement}]);
    assert_eq!(nodes(5), expanded(3, "before"));
    assert_eq!(nodes(6), json!([]));
    assert_eq!(nodes(7), expanded(7, "before"));
    assert_eq!(nodes(9), expanded(3, "after"));
    assert_eq!(nodes(10), json!([]));
    assert_eq!(nodes(8), expanded(3, "before"));
}

#[test]
fn syntax_projection_preserves_quote_holes_with_unsaved_rewrites() {
    let dir = scratch("live-quote");
    let grammar = dir.join("Test.ngr");
    let code = dir.join("example.test");
    let original = r#"syntax module Test {
        extensible syntax Expr {
            | Value = "x" / "y"
            | Plus = Left:Expr "+" Right:Expr precedence 10
            | Minus = Left:Expr "-" Right:Expr precedence 10
            | Pair = "pair" "(" First:Expr "," Second:Expr ")"
                rewrites <[ $Second + $First + $Second ]>
        }
    }"#;
    let source = "pair(x,y)";
    std::fs::write(&grammar, original).unwrap();
    std::fs::write(
        dir.join("nitride.nproj"),
        "language Test { extensions .test; grammar Test.ngr; start Test.Expr; }",
    )
    .unwrap();

    let project = |id| {
        request(
            id,
            "nitride/syntaxTokens",
            json!({
                "textDocument":{"uri":uri(&code)}, "text":source,
            }),
        )
    };
    let messages = Session::run(
        &dir,
        vec![
            open(&code, source),
            project(5),
            open(&grammar, original),
            change(
                &grammar,
                2,
                &original.replace(" + $First + ", " - $First - "),
            ),
            project(6),
            notification(
                "textDocument/didClose",
                json!({"textDocument":{"uri":uri(&grammar)}}),
            ),
            project(7),
        ],
    );
    let parts = |operator| {
        json!([
            {"span":[7,8]}, {"text":operator}, {"span":[5,6]}, {"text":operator}, {"span":[7,8]},
        ])
    };
    for (id, operator) in [(5, " + "), (6, " - "), (7, " + ")] {
        assert_eq!(
            response(&messages, id)["result"]["nodes"],
            json!([{"span":[0,9],"rule":"Test.Pair","parts":parts(operator)}]),
        );
    }
}

#[test]
fn editor_uses_the_manifest_selected_at_initialization() {
    let dir = scratch("explicit-workspace");
    let child = dir.join("child");
    std::fs::create_dir(&child).unwrap();
    let code = child.join("example.test");
    let chosen = dir.join("Chosen.nproj");
    let grammar = dir.join("Chosen.ngr");
    let source = r#"syntax module Chosen { token X = "x" => "original"; syntax Start = X; }"#;
    for (name, contents) in [
        (
            "nitride.nproj",
            "language Default { extensions .test; grammar Default.ngr; start Default.Start; }",
        ),
        (
            "Default.ngr",
            r#"syntax module Default { token X = "x" => "default"; syntax Start = X; }"#,
        ),
        (
            "Chosen.nproj",
            "language Chosen { extensions .test; grammar Chosen.ngr; start Chosen.Start; }",
        ),
        ("Chosen.ngr", source),
    ] {
        std::fs::write(dir.join(name), contents).unwrap();
    }
    let project = |id| {
        request(
            id,
            "nitride/syntaxTokens",
            json!({
                "textDocument":{"uri":uri(&code)}, "text":"x"
            }),
        )
    };
    let mut init = initialize(1, &child);
    init["params"]["initializationOptions"] = json!({"workspaceManifestUri":uri(&chosen)});
    let messages = [
        init,
        notification("initialized", json!({})),
        open(&code, "x"),
        project(5),
        open(&grammar, source),
        change(&grammar, 2, &source.replace("original", "unsaved")),
        project(6),
        request(9999, "shutdown", Value::Null),
        notification("exit", Value::Null),
    ];
    let interaction = Session::raw(messages.iter().flat_map(frame).collect());
    for (id, replacement) in [(5, "original"), (6, "unsaved")] {
        assert_eq!(
            response(&interaction, id)["result"]["nodes"],
            json!([{"span":[0,1],"rule":"Chosen.X","replacement":replacement}])
        );
    }
}

#[test]
fn definition_on_start_goes_to_rule() {
    let (dir, file) = dates("nproj-start");
    let found = definition(&dir, &file, DATES, "Dates.Program");
    assert_eq!(found["uri"], uri(&dir.join("dates/Dates.ngr")), "{found}");
    let grammar = std::fs::read_to_string(dir.join("dates/Dates.ngr")).unwrap();
    let line = grammar
        .lines()
        .position(|l| l.contains("syntax Program"))
        .unwrap();
    assert_eq!(found["range"]["start"]["line"], line as u64, "{found}");
}

#[test]
fn unlisted_nproj_is_checked_alone() {
    let dir = scratch("nproj-alone");
    let file = dir.join("Lone.nproj");
    let text = "language Lone { grammar Gone.ngr; start Lone.S; }";
    let messages = Session::run(&dir, vec![open(&file, text)]);
    let found = diagnostics(&messages, &file);
    assert!(found.to_string().contains("file not found"), "{found}");
    assert_eq!(found[0]["range"]["start"], json!({"line":0,"character":24}));
}

#[test]
fn listed_nproj_shows_workspace_problems_once() {
    let (dir, file) = dates("nproj-listed");
    let text = DATES.replace("start Dates.Program;", "start Dates.Nope;");
    std::fs::write(&file, &text).unwrap();
    let messages = Session::run(&dir, vec![open(&file, &text)]);
    let found = diagnostics(&messages, &file);
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    assert!(found.to_string().contains("start rule"), "{found}");
}

#[test]
fn nproj_semantic_tokens() {
    let (dir, file) = dates("nproj-tokens");
    let tokens = ask(
        &dir,
        &file,
        DATES,
        "textDocument/semanticTokens/full",
        json!({}),
    );
    let data: Vec<u64> = tokens["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    // `language` opens line 1 (after the comment line, if comments are tokens).
    let starts: Vec<_> = data.chunks(5).map(|t| t[2]).collect();
    assert!(starts.contains(&8), "{data:?}");
    assert!(data.len() >= 5 * 5, "{data:?}");
}

#[test]
fn nproj_path_segments_are_not_keywords() {
    let (dir, _) = dates("nproj-path-keywords");
    let file = dir.join("nitride.nproj");
    let text = "workspace\n{\n  include languages/grammar;\n}\n";
    std::fs::write(&file, text).unwrap();
    let tokens = ask(
        &dir,
        &file,
        text,
        "textDocument/semanticTokens/full",
        json!({}),
    );
    let data: Vec<u64> = tokens["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    // Absolute (line, start, length) of each token.
    let (mut line, mut start) = (0, 0);
    let spans: Vec<_> = data
        .chunks(5)
        .map(|t| {
            if t[0] > 0 {
                start = 0;
            }
            line += t[0];
            start += t[1];
            (line, start, t[2], t[3])
        })
        .collect();
    let (_, keyword) = find(text, "grammar");
    assert!(
        !spans
            .iter()
            .any(|&(l, s, _, _)| l == 2 && s == keyword as u64),
        "{spans:?}"
    );
}
