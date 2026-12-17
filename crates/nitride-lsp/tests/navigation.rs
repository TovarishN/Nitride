mod support;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use support::*;

pub fn lang(path: &str) -> PathBuf {
    repo().join("languages").join(path)
}

pub fn calls(name: &str) -> PathBuf {
    let dir = scratch(name);
    manifest(
        &dir,
        "nitride.nproj",
        "Calls",
        ".calls",
        &[lang("calls/Calls.ngr")],
        "Calls.Program",
        Some(&lang("calls/Calls.ncatalog")),
    );
    dir
}

pub fn power(name: &str) -> PathBuf {
    let dir = scratch(name);
    manifest(
        &dir,
        "nitride.nproj",
        "PortablePower",
        ".powercalc",
        &[lang("portable/Portable.ngr"), lang("power/Power.ngr")],
        "Portable.Program",
        Some(&lang("power/Power.ncatalog")),
    );
    dir
}

/// Opens `path` with `text` and sends one request at (line, character).
pub fn at(
    root: &Path,
    path: &Path,
    text: &str,
    method: &str,
    line: u32,
    character: u32,
    extra: Value,
) -> Value {
    let mut params =
        json!({"textDocument":{"uri":uri(path)},"position":{"line":line,"character":character}});
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    let messages = Session::run(root, vec![open(path, text), request(5, method, params)]);
    response(&messages, 5).clone()
}

fn hover(root: &Path, path: &Path, text: &str, line: u32, character: u32) -> Value {
    at(
        root,
        path,
        text,
        "textDocument/hover",
        line,
        character,
        json!({}),
    )["result"]
        .clone()
}

#[test]
fn hover_documented_syntax_in_program() {
    let dir = scratch("hover-documented-syntax");
    let grammar = dir.join("Documented.ngr");
    std::fs::write(
        &grammar,
        r#"syntax module Documented {
  /// The document.
  syntax Root = Item;
  /// A line item.
  /// Its value follows the tag.
  syntax Item = "ITEM" Value;
  token Value = "*" ['0'..'9']+;
}"#,
    )
    .unwrap();
    manifest(
        &dir,
        "nitride.nproj",
        "Documented",
        ".item",
        &[grammar],
        "Documented.Root",
        None,
    );
    let result = hover(&dir, &dir.join("sample.item"), "ITEM*12", 0, 5);
    assert_eq!(
        result["contents"]["value"],
        "A line item.\nIts value follows the tag."
    );
    assert_eq!(
        result["range"],
        json!({"start":{"line":0,"character":0},"end":{"line":0,"character":7}})
    );
}

#[test]
fn hover_declaration_type() {
    let dir = calls("hover-declaration");
    let result = hover(&dir, &dir.join("x.calls"), "let a=1;\nsum(a,a);", 0, 4);
    assert_eq!(result["contents"]["value"], "`a` : Core.Scalar\n\n*value*");
    assert_eq!(
        result["range"],
        json!({"start":{"line":0,"character":4},"end":{"line":0,"character":5}})
    );
}

#[test]
fn hover_use_type() {
    let dir = calls("hover-use");
    let result = hover(&dir, &dir.join("x.calls"), "let a=1;\nsum(a,a);", 1, 4);
    assert_eq!(result["contents"]["value"], "`a` : Core.Scalar\n\n*value*");
}

#[test]
fn hover_builtin() {
    let dir = calls("hover-builtin");
    let result = hover(&dir, &dir.join("x.calls"), "sum(1,2);", 0, 1);
    assert_eq!(result["contents"]["value"], "`sum`\n\n*built-in function*");
}

#[test]
fn hover_expression_type() {
    let dir = power("hover-expression");
    let result = hover(&dir, &dir.join("x.powercalc"), "1+2;", 0, 1);
    let value = result["contents"]["value"].as_str().unwrap();
    assert!(
        value.starts_with('`') && value.contains("Scalar"),
        "{value}"
    );
}

#[test]
fn hover_rule_across_files() {
    let dir = power("hover-rule");
    let path = lang("power/Power.ngr");
    let text = std::fs::read_to_string(&path).unwrap();
    let line = text
        .lines()
        .position(|l| l.contains("Portable.Expr"))
        .unwrap() as u32;
    let character = text
        .lines()
        .nth(line as usize)
        .unwrap()
        .find("Portable.Expr")
        .unwrap() as u32
        + 10;
    let result = hover(&dir, &path, &text, line, character);
    let value = result["contents"]["value"].as_str().unwrap();
    assert!(value.contains("extensible syntax Expr"), "{value}");
    assert!(value.contains("`Portable.Expr`"), "{value}");
}

#[test]
fn nothing_under_cursor() {
    let dir = calls("hover-nothing");
    let path = dir.join("x.calls");
    let text = "// note\nlet  a=1;";
    for (line, character) in [(0, 3), (1, 0), (1, 4), (99, 0)] {
        assert_eq!(
            hover(&dir, &path, text, line, character),
            Value::Null,
            "{line}:{character}"
        );
    }
}

fn location(line: u32, start: u32, end: u32) -> Value {
    json!({"start":{"line":line,"character":start},"end":{"line":line,"character":end}})
}

const PROGRAM: &str = "let a=1;\nsum(a,a);";

#[test]
fn definition_from_use() {
    let dir = calls("definition-use");
    let path = dir.join("x.calls");
    for method in ["textDocument/definition", "textDocument/declaration"] {
        let result = at(&dir, &path, PROGRAM, method, 1, 4, json!({}))["result"].clone();
        assert_eq!(
            result,
            json!({"uri": uri(&path), "range": location(0, 4, 5)}),
            "{method}"
        );
    }
}

#[test]
fn references_with_and_without_declaration() {
    let dir = calls("references");
    let path = dir.join("x.calls");
    let count = |include: bool| {
        at(
            &dir,
            &path,
            PROGRAM,
            "textDocument/references",
            0,
            4,
            json!({"context":{"includeDeclaration":include}}),
        )["result"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!((count(true), count(false)), (3, 2));
}

#[test]
fn highlights_kinds() {
    let dir = calls("highlights");
    let path = dir.join("x.calls");
    let result = at(
        &dir,
        &path,
        PROGRAM,
        "textDocument/documentHighlight",
        1,
        6,
        json!({}),
    )["result"]
        .clone();
    assert_eq!(
        result,
        json!([{"range":location(0,4,5),"kind":3},{"range":location(1,4,5),"kind":2},{"range":location(1,6,7),"kind":2}])
    );
}

fn power_grammar_position(needle: &str, shift: u32) -> (PathBuf, String, u32, u32) {
    let path = lang("power/Power.ngr");
    let text = std::fs::read_to_string(&path).unwrap();
    let line = text.lines().position(|l| l.contains(needle)).unwrap();
    let character = text.lines().nth(line).unwrap().find(needle).unwrap() as u32 + shift;
    (path, text, line as u32, character)
}

#[test]
fn rule_definition_across_files() {
    let dir = power("rule-definition");
    let (path, text, line, character) = power_grammar_position("Portable.Expr", 10);
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/definition",
        line,
        character,
        json!({}),
    )["result"]
        .clone();
    let portable = lang("portable/Portable.ngr");
    assert_eq!(result["uri"], uri(&portable));
    let source = std::fs::read_to_string(&portable).unwrap();
    let expr_line = source
        .lines()
        .position(|l| l.contains("extensible syntax Expr"))
        .unwrap() as u64;
    assert_eq!(result["range"]["start"]["line"], expr_line);
}

#[test]
fn rule_references_across_files() {
    let dir = power("rule-references");
    let (path, text, line, character) = power_grammar_position("Portable.Expr", 10);
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/references",
        line,
        character,
        json!({"context":{"includeDeclaration":false}}),
    )["result"]
        .clone();
    let uris: Vec<_> = result
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["uri"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        uris.contains(&uri(&path)) && uris.contains(&uri(&lang("portable/Portable.ngr"))),
        "{uris:?}"
    );
}

#[test]
fn definition_of_builtin_is_its_catalog_declaration() {
    let dir = calls("definition-builtin");
    let result = at(
        &dir,
        &dir.join("x.calls"),
        "sum(1,2);",
        "textDocument/definition",
        0,
        1,
        json!({}),
    );
    let location = &result["result"];
    assert!(
        location["uri"]
            .as_str()
            .unwrap()
            .ends_with("/Calls.ncatalog"),
        "{result}"
    );
    let catalog = std::fs::read_to_string(lang("calls/Calls.ncatalog")).unwrap();
    let line = location["range"]["start"]["line"].as_u64().unwrap() as usize;
    assert!(
        catalog
            .lines()
            .nth(line)
            .unwrap()
            .contains("builtin function sum"),
        "{result}"
    );
}

fn symbols(root: &Path, opened: Vec<Value>, query: &str) -> Vec<Value> {
    let mut messages = opened;
    messages.push(request(5, "workspace/symbol", json!({"query": query})));
    let messages = Session::run(root, messages);
    response(&messages, 5)["result"].as_array().unwrap().clone()
}

#[test]
fn workspace_symbols_find_rules() {
    let dir = power("symbols-rules");
    let found = symbols(&dir, vec![], "pow");
    let pow = found.iter().find(|s| s["name"] == "Pow").expect("Pow");
    assert_eq!(pow["containerName"], "Portable.Power");
    assert_eq!(pow["location"]["uri"], uri(&lang("power/Power.ngr")));
}

#[test]
fn workspace_symbols_find_open_definitions() {
    let dir = calls("symbols-open");
    let path = dir.join("x.calls");
    let found = symbols(&dir, vec![open(&path, "let total=1;\ntotal;")], "tot");
    let total = found.iter().find(|s| s["name"] == "total").expect("total");
    assert_eq!(total["location"]["uri"], uri(&path));
    assert_eq!(total["kind"], 13);
}

#[test]
fn grammar_with_syntax_error_still_navigates() {
    let dir = scratch("broken-grammar-nav");
    std::fs::copy(lang("portable/Portable.ngr"), dir.join("Portable.ngr")).unwrap();
    let path = dir.join("Portable.ngr");
    let text = std::fs::read_to_string(&path).unwrap() + "\nsyntax ???\n";
    let line = text
        .lines()
        .position(|l| l.contains("extensible syntax Expr"))
        .unwrap() as u32;
    let result = hover(&dir, &path, &text, line, 22);
    assert!(
        result["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .contains("Expr"),
        "{result}"
    );
}

#[test]
fn locations_use_canonical_paths() {
    let dir = scratch("canonical-paths");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::create_dir_all(dir.join("g")).unwrap();
    std::fs::copy(lang("portable/Portable.ngr"), dir.join("g/Portable.ngr")).unwrap();
    manifest(
        &dir,
        "nitride.nproj",
        "Portable",
        ".portable",
        &[dir.join("sub/../g/Portable.ngr")],
        "Portable.Program",
        Some(&lang("portable/Portable.ncatalog")),
    );
    let path = dir.join("g/Portable.ngr");
    let text = std::fs::read_to_string(&path).unwrap();
    let line = text.lines().position(|l| l.contains("Value:Expr")).unwrap() as u32;
    let character = text
        .lines()
        .nth(line as usize)
        .unwrap()
        .find("Value:Expr")
        .unwrap() as u32
        + 7;
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/definition",
        line,
        character,
        json!({}),
    )["result"]
        .clone();
    assert_eq!(result["uri"], uri(&path), "{result}");
}

#[test]
fn syntax_only_call_heads_and_kinds() {
    let dir = scratch("syntax-kinds");
    manifest(
        &dir,
        "nitrogen.json",
        "Calls",
        ".calls",
        &[lang("calls/Calls.ngr")],
        "Calls.Program",
        None,
    );
    let path = dir.join("x.calls");
    let text = "function f = 1;\nf(2);\nlet g = 3;\nfunction g = 4;\ng(g);";
    let definition = at(
        &dir,
        &path,
        text,
        "textDocument/definition",
        1,
        0,
        json!({}),
    )["result"]
        .clone();
    assert_eq!(
        definition["range"]["start"],
        json!({"line":0,"character":9}),
        "call head f"
    );
    let references = at(
        &dir,
        &path,
        text,
        "textDocument/references",
        2,
        4,
        json!({"context":{"includeDeclaration":true}}),
    )["result"]
        .clone();
    let lines: Vec<_> = references
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert!(
        !lines.contains(&3),
        "value g must not include function g's declaration: {lines:?}"
    );
}

#[test]
fn empty_name_is_not_a_definition() {
    let dir = calls("empty-name");
    let result = hover(&dir, &dir.join("x.calls"), "let =1;", 0, 4);
    assert!(!result.to_string().contains("``"), "{result}");
}

pub fn rewrites(name: &str) -> PathBuf {
    let dir = scratch(name);
    manifest(
        &dir,
        "nitride.nproj",
        "Rewrites",
        ".rewrites",
        &[lang("dates/Dates.ngr"), lang("rewrites/Rewrites.ngr")],
        "Dates.Program",
        Some(&lang("dates/Dates.ncatalog")),
    );
    dir
}

#[test]
fn rewrite_literals_go_to_their_templates() {
    let dir = rewrites("rewrite-definition");
    let path = dir.join("x.rewrites");
    let text = "let count = 3;\ncount fortnights;\n~count;\ntwice(2 days);\n";
    let grammar = std::fs::read_to_string(lang("rewrites/Rewrites.ngr")).unwrap();
    // A named helper goes to its function; an inline template to its alternative.
    for (line, character, declared) in [
        (1, 8, "syntax function FortnightDuration"),
        (2, 0, "| Soon = \"~\""),
        (3, 2, "| Twice = \"twice\""),
    ] {
        let result = at(
            &dir,
            &path,
            text,
            "textDocument/definition",
            line,
            character,
            json!({}),
        );
        let location = &result["result"];
        assert!(
            location["uri"].as_str().unwrap().ends_with("/Rewrites.ngr"),
            "{result}"
        );
        let target = location["range"]["start"]["line"].as_u64().unwrap() as usize;
        assert!(
            grammar.lines().nth(target).unwrap().contains(declared),
            "{declared}: {result}"
        );
    }
    let result = hover(&dir, &path, text, 1, 8);
    assert_eq!(
        result["contents"]["value"],
        "`Rewrites.FortnightDuration` : Core.Scalar\n\n*rewrite*"
    );
}

#[test]
fn quote_placeholders_navigate_to_their_binders() {
    let dir = rewrites("quote-placeholders");
    let path = lang("rewrites/Rewrites.ngr");
    let text = std::fs::read_to_string(&path).unwrap();
    // (line, character) of the first `needle` in the first line containing `line`.
    let find = |line: &str, needle: &str| {
        let n = text.lines().position(|l| l.contains(line)).unwrap();
        let c = text.lines().nth(n).unwrap().find(needle).unwrap();
        (n as u32, c as u32)
    };
    for (use_line, use_text, def_line, def_text) in [
        (
            "$Count * 14",
            "Count *",
            "FortnightDuration(Count:",
            "Count:",
        ),
        ("_ => <[ $Value", "Value ]", "SwapAddition(Value:", "Value:"),
        (
            "<[ $Right + $Left ]>",
            "Right + $Left ]",
            "Right: Expr)",
            "Right:",
        ),
        ("| Soon", "Amount days", "| Soon", "Amount:"),
        // Clicking the `$` of a placeholder.
        ("| Soon", "$Amount days", "| Soon", "Amount:"),
    ] {
        let (line, character) = find(use_line, use_text);
        let result = at(
            &dir,
            &path,
            &text,
            "textDocument/definition",
            line,
            character,
            json!({}),
        );
        let (line, start) = find(def_line, def_text);
        let end = start + def_text.len() as u32 - 1;
        assert_eq!(
            result["result"]["range"],
            location(line, start, end),
            "{use_text}"
        );
    }
    let (line, character) = find("| Twice", "Inner:");
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/references",
        line,
        character,
        json!({"context":{"includeDeclaration":true}}),
    );
    assert_eq!(result["result"].as_array().unwrap().len(), 3);
    let result = hover(&dir, &path, &text, line, character);
    assert_eq!(
        result["contents"]["value"],
        "```ngr\nInner:Expr\n```\n*field*"
    );
}

#[test]
fn modules_navigate_from_using_and_qualifiers() {
    let dir = rewrites("module-navigation");
    let path = lang("rewrites/Rewrites.ngr");
    let text = std::fs::read_to_string(&path).unwrap();
    let dates = std::fs::read_to_string(lang("dates/Dates.ngr")).unwrap();
    let declaration = dates
        .lines()
        .position(|l| l.contains("syntax module Dates"))
        .unwrap() as u32;
    let module = location(declaration, 14, 19);
    let find = |line: &str, needle: &str| {
        let n = text.lines().position(|l| l.contains(line)).unwrap();
        let c = text.lines().nth(n).unwrap().find(needle).unwrap();
        (n as u32, c as u32)
    };
    let definition = |(line, character): (u32, u32)| {
        at(
            &dir,
            &path,
            &text,
            "textDocument/definition",
            line,
            character,
            json!({}),
        )["result"]
            .clone()
    };
    for (line, needle) in [
        ("using Dates", "Dates"),
        ("extend syntax Dates.Expr", "Dates."),
    ] {
        let result = definition(find(line, needle));
        assert_eq!(result["range"], module, "{line}");
        assert!(
            result["uri"].as_str().unwrap().ends_with("Dates.ngr"),
            "{line}"
        );
    }
    // The rule of a qualified name still resolves past its qualifier.
    let result = definition(find("extend syntax Dates.Expr", "Expr"));
    assert_ne!(result["range"], module);
    let (line, character) = find("using Dates", "Dates");
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/prepareRename",
        line,
        character,
        json!({}),
    );
    assert!(result["error"].is_object(), "{result}");
}

#[test]
fn rule_check_names_navigate_to_their_binders() {
    let dir = scratch("rule-check-names");
    manifest(
        &dir,
        "nitride.nproj",
        "Xml",
        ".xml",
        &[lang("xml/Xml.ngr")],
        "Xml.Document",
        None,
    );
    let path = lang("xml/Xml.ngr");
    let text = std::fs::read_to_string(&path).unwrap();
    let find = |line: &str, needle: &str| {
        let n = text.lines().position(|l| l.contains(line)).unwrap();
        let c = text.lines().nth(n).unwrap().find(needle).unwrap();
        (n as u32, c as u32)
    };
    for (use_line, use_text, def_line, def_text) in [
        // A capture from its pattern hole and from the warning message.
        ("(pass:Text)", "pass</password>", "(pass:Text)", "pass:"),
        ("=> warning XML1001", "pass}", "(pass:Text)", "pass:"),
        // Fields from a check's comparison, message and target.
        ("check XML0001", "Close.Text :", "syntax Paired", "Close:"),
        ("check XML0001", "Open.Text}", "syntax Paired", "Open:"),
        ("check XML0001", "Close;", "syntax Paired", "Close:"),
    ] {
        let (line, character) = find(use_line, use_text);
        let result = at(
            &dir,
            &path,
            &text,
            "textDocument/definition",
            line,
            character,
            json!({}),
        );
        let (line, start) = find(def_line, def_text);
        let end = start + def_text.len() as u32 - 1;
        assert_eq!(
            result["result"]["range"],
            location(line, start, end),
            "{use_text}"
        );
    }
}

/// The XML grammar (Nitrogen's named-pattern example) in a workspace, its
/// text and the (line, character) of `needle` on the first line holding `line`.
fn secret_grammar(name: &str) -> (PathBuf, PathBuf, String) {
    let dir = scratch(name);
    manifest(
        &dir,
        "nitride.nproj",
        "Xml",
        ".xml",
        &[lang("xml/Xml.ngr")],
        "Xml.Document",
        None,
    );
    let path = lang("xml/Xml.ngr");
    let text = std::fs::read_to_string(&path).unwrap();
    (dir, path, text)
}

fn find_in(text: &str, line: &str, needle: &str) -> (u32, u32) {
    let n = text.lines().position(|l| l.contains(line)).unwrap();
    let c = text.lines().nth(n).unwrap().find(needle).unwrap();
    (n as u32, c as u32)
}

#[test]
fn pattern_definition() {
    let (dir, path, text) = secret_grammar("pattern-definition");
    let (line, character) = find_in(&text, "(secret: ..Secret)", "Secret)");
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/definition",
        line,
        character + 1,
        json!({}),
    );
    let (line, start) = find_in(&text, "pattern Secret", "Secret");
    assert_eq!(
        result["result"]["range"],
        location(line, start, start + 6),
        "{result}"
    );
}

#[test]
fn pattern_references() {
    let (dir, path, text) = secret_grammar("pattern-references");
    let (line, character) = find_in(&text, "pattern Secret", "Secret");
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/references",
        line,
        character + 1,
        json!({"context":{"includeDeclaration":true}}),
    );
    let lines: Vec<u64> = result["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    let declaration = find_in(&text, "pattern Secret", "Secret").0 as u64;
    let usage = find_in(&text, "(secret: ..Secret)", "Secret)").0 as u64;
    assert_eq!(lines.len(), 2, "{result}");
    assert!(
        lines.contains(&declaration) && lines.contains(&usage),
        "{result}"
    );
}

#[test]
fn pattern_hover() {
    let (dir, path, text) = secret_grammar("pattern-hover");
    let (line, character) = find_in(&text, "(secret: ..Secret)", "Secret)");
    let result = hover(&dir, &path, &text, line, character + 1);
    let value = result["contents"]["value"].as_str().unwrap_or_default();
    assert!(value.contains("pattern Secret : Element"), "{result}");
    assert!(value.contains("*named pattern* `Xml.Secret`"), "{result}");
}

#[test]
fn pattern_completion_after_dots() {
    let (dir, path, text) = secret_grammar("pattern-completion");
    let (line, character) = find_in(&text, "(secret: ..Secret)", "..Secret");
    let result = at(
        &dir,
        &path,
        &text,
        "textDocument/completion",
        line,
        character + 2,
        json!({}),
    );
    let items = result["result"]["items"]
        .as_array()
        .or(result["result"].as_array())
        .cloned()
        .unwrap_or_default();
    assert!(items.iter().any(|i| i["label"] == "Secret"), "{result}");
}

#[test]
fn incomplete_pattern_keeps_outline() {
    let (dir, path, text) = secret_grammar("pattern-incomplete");
    let edited = text.replacen(
        "  syntax Attribute",
        "  pattern Secr\n  syntax Attribute",
        1,
    );
    let messages = Session::run(
        &dir,
        vec![
            open(&path, &edited),
            request(
                5,
                "textDocument/documentSymbol",
                json!({"textDocument":{"uri":uri(&path)}}),
            ),
        ],
    );
    assert!(!diagnostics(&messages, &path).as_array().unwrap().is_empty());
    let symbols = response(&messages, 5)["result"].to_string();
    assert!(symbols.contains("Paired"), "{symbols}");
}

#[test]
fn contextual_grammar_function_definition() {
    let dir = scratch("contextual-definition");
    let path = dir.join("Words.ngr");
    let text = "syntax module Words\n{\n  function Contextual(word: Grammar.Text): Grammar.Rule = word;\n  token Add = Contextual(\"add\");\n}\n";
    std::fs::write(&path, text).unwrap();
    let definition = at(
        &dir,
        &path,
        text,
        "textDocument/definition",
        3,
        17,
        json!({}),
    );
    assert_eq!(definition["result"]["uri"], uri(&path), "{definition}");
    assert_eq!(
        definition["result"]["range"],
        location(2, 11, 21),
        "{definition}"
    );
}

#[test]
fn grammar_function_definition_link_has_source_symbol_range() {
    let dir = scratch("function-definition-link");
    let path = dir.join("Example.ngr");
    let text = "syntax module Example {\nfunction Identity(word: Grammar.Text): Grammar.Rule = word;\ntoken Word = Identity(\"word\");\n}";
    let mut input = frame(
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "rootUri":uri(&dir), "capabilities":{"textDocument":{"definition":{"linkSupport":true}}}
        }}),
    );
    for message in [
        notification("initialized", json!({})),
        open(&path, text),
        request(
            2,
            "textDocument/definition",
            json!({"textDocument":{"uri":uri(&path)},"position":{"line":2,"character":15}}),
        ),
        request(3, "shutdown", Value::Null),
        notification("exit", Value::Null),
    ] {
        input.extend(frame(&message));
    }
    let messages = Session::raw(input);
    let result = &response(&messages, 2)["result"];
    assert_eq!(
        result[0]["originSelectionRange"],
        location(2, 13, 21),
        "{result}"
    );
    assert_eq!(result[0]["targetUri"], uri(&path), "{result}");
    assert_eq!(
        result[0]["targetSelectionRange"],
        location(1, 9, 17),
        "{result}"
    );
    assert_eq!(result[0]["targetRange"], location(1, 9, 17), "{result}");
}

#[test]
fn grammar_function_locals_navigate_with_lexical_scope() {
    let dir = scratch("grammar-function-locals");
    let path = dir.join("Example.ngr");
    let text = concat!(
        "syntax module Example {\n",
        "  token item = \"global\";\n",
        "  function Build(word: Grammar.Text, n: Grammar.Int) : Grammar.Rule =\n",
        "    let size = n;\n",
        "    let item = word;\n",
        "    item seq n in 0 .. size + n {\n",
        "      let size = size + n;\n",
        "      where size > 0 : [char(size)]\n",
        "    } item;\n",
        "  token Outside = item;\n",
        "}\n",
    );
    let uses = [
        (3, "n;", 2, "n: Grammar.Int", "n"),
        (4, "word;", 2, "word:", "word"),
        (5, "item seq", 4, "item =", "item"),
        (5, "n {", 2, "n: Grammar.Int", "n"),
        (6, "size +", 3, "size =", "size"),
        (6, "n;", 5, "n in", "n"),
        (7, "size >", 6, "size =", "size"),
        (7, "size)", 6, "size =", "size"),
        (8, "item;", 4, "item =", "item"),
        (9, "item;", 1, "item =", "item"),
    ];
    let column = |line: usize, needle: &str| text.lines().nth(line).unwrap().find(needle).unwrap();
    let mut messages = vec![open(&path, text)];
    for (id, &(line, use_text, _, _, _)) in uses.iter().enumerate() {
        messages.push(request(
            id as u64 + 2,
            "textDocument/definition",
            json!({"textDocument":{"uri":uri(&path)},"position":{"line":line,"character":column(line, use_text)}}),
        ));
    }
    messages.push(request(
        100,
        "textDocument/references",
        json!({"textDocument":{"uri":uri(&path)},"position":{"line":1,"character":9},"context":{"includeDeclaration":false}}),
    ));
    let responses = Session::run(&dir, messages);
    for (id, &(line, use_text, def_line, def_text, name)) in uses.iter().enumerate() {
        let result = &response(&responses, id as u64 + 2)["result"];
        let start = column(def_line, def_text) as u32;
        assert_eq!(
            result["range"],
            location(def_line as u32, start, start + name.len() as u32),
            "line {}: {use_text}: {result}",
            line + 1
        );
    }
    let references = &response(&responses, 100)["result"];
    assert_eq!(
        references,
        &json!([{"uri":uri(&path),"range":location(9, 18, 22)}]),
        "the global rule must not claim the function-local uses"
    );
}
