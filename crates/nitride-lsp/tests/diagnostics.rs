mod support;
use serde_json::json;
use std::path::PathBuf;
use support::*;

fn lang(path: &str) -> PathBuf {
    repo().join("languages").join(path)
}

fn power_workspace(name: &str) -> PathBuf {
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

#[test]
fn program_syntax_error() {
    let dir = power_workspace("syntax-error");
    let program = dir.join("x.powercalc");
    let messages = Session::run(&dir, vec![open(&program, "let x : Scalar = ;")]);
    let diagnostics = diagnostics(&messages, &program);
    let errors: Vec<_> = diagnostics
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["severity"] == 1)
        .collect();
    assert_eq!(errors.len(), 1, "{diagnostics}");
    assert_eq!(
        errors[0]["range"]["start"],
        json!({"line":0,"character":17})
    );
    assert_eq!(errors[0]["source"], "nitride");
}

#[test]
fn typed_semantic_error() {
    let dir = scratch("semantic-error");
    manifest(
        &dir,
        "nitride.nproj",
        "Calls",
        ".calls",
        &[lang("calls/Calls.ngr")],
        "Calls.Program",
        Some(&lang("calls/Calls.ncatalog")),
    );
    let program = dir.join("x.calls");
    let messages = Session::run(&dir, vec![open(&program, "nope(1);")]);
    let diagnostics = diagnostics(&messages, &program);
    assert!(!diagnostics.as_array().unwrap().is_empty());
    assert_eq!(diagnostics[0]["severity"], 1);
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({"line":0,"character":0})
    );
}

#[test]
fn reference_grammar_warnings() {
    let dir = scratch("reference-warnings");
    let grammar = lang("calls/Calls.Reference.ngr");
    manifest(
        &dir,
        "nitrogen.json",
        "Calls",
        ".calls",
        std::slice::from_ref(&grammar),
        "Calls.Program",
        None,
    );
    let program = dir.join("x.calls");
    let sample = std::fs::read_to_string(lang("calls/sample.calls")).unwrap();
    let grammar_text = std::fs::read_to_string(&grammar).unwrap();
    let messages = Session::run(
        &dir,
        vec![open(&grammar, &grammar_text), open(&program, &sample)],
    );
    let warnings = diagnostics(&messages, &grammar);
    assert!(!warnings.as_array().unwrap().is_empty());
    for warning in warnings.as_array().unwrap() {
        assert_eq!(warning["severity"], 2);
        assert_eq!(warning["message"], "C# semantic member is not admitted");
    }
    assert_eq!(diagnostics(&messages, &program), json!([]));
}

#[test]
fn broken_grammar_keeps_last_language() {
    let dir = scratch("broken-grammar");
    let power = dir.join("Power.ngr");
    let original = std::fs::read_to_string(lang("power/Power.ngr")).unwrap();
    std::fs::write(&power, &original).unwrap();
    manifest(
        &dir,
        "nitride.nproj",
        "PortablePower",
        ".powercalc",
        &[lang("portable/Portable.ngr"), power.clone()],
        "Portable.Program",
        Some(&lang("power/Power.ncatalog")),
    );
    let program = dir.join("x.powercalc");
    let messages = Session::run(
        &dir,
        vec![
            open(&power, &original),
            open(&program, "let x : Scalar = 2;\nx ^ 3;"),
            marker(101),
            change(&power, 2, "syntax module Portable.Power {"),
            marker(102),
            change(&power, 3, &original.replace("\"^\"", "\"**\"")),
            marker(103),
        ],
    );
    let step = |id| {
        all_diagnostics(after(&messages, id), &program)
            .first()
            .cloned()
            .unwrap()
    };
    let grammar_step = |id| {
        all_diagnostics(after(&messages, id), &power)
            .first()
            .cloned()
            .unwrap()
    };
    assert_eq!(all_diagnostics(&messages, &program)[0], json!([]));
    assert_eq!(step(101), json!([]), "old language still parses x ^ 3");
    assert_eq!(grammar_step(101)[0]["severity"], 1);
    assert!(
        !step(102).as_array().unwrap().is_empty(),
        "new language rejects ^"
    );
    assert_eq!(grammar_step(102), json!([]));
}

#[test]
fn deep_nesting_is_a_diagnostic() {
    let dir = power_workspace("deep-nesting");
    let program = dir.join("x.powercalc");
    let text = format!("{}1{};", "(".repeat(100_000), ")".repeat(100_000));
    let messages = Session::run(&dir, vec![open(&program, &text)]);
    assert!(
        !diagnostics(&messages, &program)
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn close_clears_diagnostics() {
    let dir = power_workspace("close");
    let program = dir.join("x.powercalc");
    let messages = Session::run(
        &dir,
        vec![
            open(&program, "let x = ;"),
            notification(
                "textDocument/didClose",
                json!({"textDocument":{"uri":uri(&program)}}),
            ),
        ],
    );
    let published = all_diagnostics(&messages, &program);
    assert!(!published[0].as_array().unwrap().is_empty());
    assert_eq!(published.last().unwrap(), &json!([]));
}

/// An open grammar buffer is found even when the manifest spells its path
/// differently (`sub/../`, or `C:\` against a `file:///c%3A/` URI on Windows).
#[test]
fn grammar_buffer_found_by_equivalent_path() {
    let dir = scratch("equivalent-path");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let power = dir.join("Power.ngr");
    let original = std::fs::read_to_string(lang("power/Power.ngr")).unwrap();
    std::fs::write(&power, &original).unwrap();
    manifest(
        &dir,
        "nitride.nproj",
        "PortablePower",
        ".powercalc",
        &[lang("portable/Portable.ngr"), dir.join("sub/../Power.ngr")],
        "Portable.Program",
        Some(&lang("power/Power.ncatalog")),
    );
    let messages = Session::run(&dir, vec![open(&power, "syntax module Portable.Power {")]);
    let errors = diagnostics(&messages, &power);
    assert_eq!(errors[0]["severity"], 1, "{errors}");
}

/// Opening a grammar whose text matches the disk changes no language, so
/// open programs are not analysed again.
#[test]
fn unchanged_grammar_does_not_reanalyse() {
    let dir = power_workspace("unchanged-grammar");
    let program = dir.join("x.powercalc");
    let grammar = lang("power/Power.ngr");
    let text = std::fs::read_to_string(&grammar).unwrap();
    let messages = Session::run(&dir, vec![open(&program, "1;"), open(&grammar, &text)]);
    assert_eq!(all_diagnostics(&messages, &program).len(), 1);
}

fn xml_workspace(name: &str) -> PathBuf {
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
    dir
}

fn coded(diagnostics: &serde_json::Value, code: &str) -> Vec<serde_json::Value> {
    diagnostics
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == code)
        .cloned()
        .collect()
}

#[test]
fn xml_mismatched_close_tag() {
    let dir = xml_workspace("xml-mismatch");
    let document = dir.join("x.xml");
    let messages = Session::run(&dir, vec![open(&document, "<a><b></c></a>")]);
    let diagnostics = diagnostics(&messages, &document);
    let found = coded(&diagnostics, "XML0001");
    assert_eq!(found.len(), 1, "{diagnostics}");
    assert_eq!(found[0]["severity"], 1);
    assert_eq!(found[0]["range"]["start"], json!({"line":0,"character":8}));
    assert_eq!(found[0]["message"], "closing tag 'c' does not match 'b'");
}

#[test]
fn xml_password_inside_credentials() {
    let dir = xml_workspace("xml-password");
    let document = dir.join("x.xml");
    let sample = std::fs::read_to_string(lang("xml/sample.xml")).unwrap();
    let messages = Session::run(&dir, vec![open(&document, &sample)]);
    let diagnostics = diagnostics(&messages, &document);
    let found = coded(&diagnostics, "XML1001");
    assert_eq!(found.len(), 1, "{diagnostics}");
    assert_eq!(found[0]["severity"], 2);
    assert!(
        found[0]["message"]
            .as_str()
            .unwrap()
            .ends_with("secret-ref instead. example-only-password"),
        "{diagnostics}"
    );
    assert!(coded(&diagnostics, "XML0001").is_empty(), "{diagnostics}");
}

#[test]
fn xml_checks_stay_quiet_on_clean_documents() {
    let dir = xml_workspace("xml-clean");
    let document = dir.join("x.xml");
    let text = "<configuration>\n  <password>outside</password>\n  <credentials user=\"a\">\n    <secret-ref name=\"db\"/>\n  </credentials>\n</configuration>";
    let messages = Session::run(&dir, vec![open(&document, text)]);
    assert_eq!(diagnostics(&messages, &document), json!([]));
}

/// A grammar no workspace language lists (a copy in a nested worktree, say) is
/// checked with the language file beside it, so its `using` modules resolve.
#[test]
fn unlisted_grammar_uses_the_language_beside_it() {
    let dir = scratch("unlisted-grammar");
    let composition = repo().join("languages/composition");
    for folder in ["languages/composition", "copy/languages/composition"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        for file in ["Base.ngr", "Uses.ngr", "Composition.nproj"] {
            std::fs::copy(composition.join(file), dir.join(folder).join(file)).unwrap();
        }
    }
    std::fs::write(
        dir.join("nitride.nproj"),
        "workspace { include languages/composition; }\n",
    )
    .unwrap();
    for file in [
        dir.join("languages/composition/Uses.ngr"),
        dir.join("copy/languages/composition/Uses.ngr"),
    ] {
        let text = std::fs::read_to_string(&file).unwrap();
        let messages = Session::run(&dir, vec![open(&file, &text)]);
        let found = diagnostics(&messages, &file);
        assert_eq!(found, json!([]), "{}: {found}", file.display());
    }
    // Its own problems are still reported.
    let file = dir.join("copy/languages/composition/Uses.ngr");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace("using Base;", "using Nope;");
    let messages = Session::run(&dir, vec![open(&file, &text)]);
    let found = diagnostics(&messages, &file);
    assert!(found.to_string().contains("unknown module Nope"), "{found}");
}

/// Preparation problems keep Nitrogen's code (here a duplicate named pattern).
#[test]
fn grammar_problems_carry_nitrogen_codes() {
    let dir = scratch("grammar-codes");
    let file = dir.join("Dup.ngr");
    let text = "syntax module Dup\n{\n  token N = ['0'..'9']+;\n  syntax Start = Items:Item*;\n  syntax Item = Value:N;\n  pattern P : Item = <[ 1 ]>;\n  pattern P : Item = <[ 2 ]>;\n}\n";
    std::fs::write(&file, text).unwrap();
    let messages = Session::run(&dir, vec![open(&file, text)]);
    let found = diagnostics(&messages, &file);
    assert_eq!(found[0]["code"], "NGR0164", "{found}");
    assert_eq!(found[0]["message"], "duplicate rule/helper/pattern 'P'");
}

/// Nitrogen's named-pattern XML example reports in Nitride what Nitrogen's
/// PR 92 reports. Reference, at TovarishN/Nitrogen f725bd3 (PR 92's merge):
/// `dotnet run --project Nitrogen.Cli -c Release -- check examples/XmlPatterns/sample.xml`
///   sample.xml(6,5): warning XML1001: A password is stored directly inside credentials; use a secret-ref instead. example-only-password
///   sample.xml(16,15): warning XML1003: An API key is embedded in a service definition; reference it instead.
///   sample.xml(17,5): warning XML1003: An API key is embedded in a service definition; reference it instead.
///   sample.xml(19,3): warning XML1002: A vault stores a plaintext secret: <password>nested-example</password>
#[test]
fn xml_sample_matches_nitrogen() {
    let dir = xml_workspace("xml-nitrogen-parity");
    let document = dir.join("sample.xml");
    let sample = std::fs::read_to_string(lang("xml/sample.xml")).unwrap();
    let messages = Session::run(&dir, vec![open(&document, &sample)]);
    let diagnostics = diagnostics(&messages, &document);
    let mut found: Vec<(String, u64, u64, String, u64)> = diagnostics
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"].is_string())
        .map(|d| {
            let start = &d["range"]["start"];
            (
                d["code"].as_str().unwrap().to_owned(),
                start["line"].as_u64().unwrap() + 1,
                start["character"].as_u64().unwrap() + 1,
                d["message"].as_str().unwrap().to_owned(),
                d["severity"].as_u64().unwrap(),
            )
        })
        .collect();
    found.sort_by_key(|f| (f.1, f.2));
    let key = "An API key is embedded in a service definition; reference it instead.";
    let expected = [
        ("XML1001", 6, 5, "A password is stored directly inside credentials; use a secret-ref instead. example-only-password"),
        ("XML1003", 16, 15, key),
        ("XML1003", 17, 5, key),
        ("XML1002", 19, 3, "A vault stores a plaintext secret: <password>nested-example</password>"),
    ]
    .map(|(code, line, column, message)| (code.to_owned(), line, column, message.to_owned(), 2));
    assert_eq!(found, expected, "{diagnostics}");
}

#[test]
fn tied_extensible_alternatives_are_an_error_not_a_failed_parse() {
    // `nameof(p)` is both a NameOf and a Call.
    let dir = scratch("ambiguous-nameof");
    std::fs::create_dir(dir.join("tied")).unwrap();
    for (name, text) in [
        ("nitride.nproj", "workspace\n{\n  include tied;\n}\n"),
        (
            "tied/Tied.nproj",
            "language Tied\n{\n  extensions .tied;\n  grammar Tied.ngr;\n  start Tied.Start;\n}\n",
        ),
        (
            "tied/Tied.ngr",
            "syntax module Tied\n{\n  token Name = ['a'..'z']+;\n  syntax Start = Name:Name \"=>\" Value:Expr \";\";\n  extensible syntax Expr\n  {\n    | NameOf = \"nameof\" \"(\" Name:Name \")\"\n    | NameExpr = Name:Name\n    | Call = Target:Name \"(\" Value:Expr \")\"\n  }\n}\n",
        ),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let program = dir.join("ambiguous.tied");
    let messages = Session::run(&dir, vec![open(&program, "n => nameof(p);")]);
    let diagnostics = diagnostics(&messages, &program);
    let errors = diagnostics.as_array().unwrap();
    assert_eq!(errors.len(), 1, "{diagnostics}");
    assert_eq!(errors[0]["severity"], 1);
    assert_eq!(errors[0]["range"]["start"], json!({"line":0,"character":5}));
    assert_eq!(errors[0]["range"]["end"], json!({"line":0,"character":14}));
    assert!(
        errors[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("ambiguous parse: "),
        "{diagnostics}"
    );
}
