//! Preparation of `scan(B)` tests: a call of `scan` naming a boundary lowers
//! to a zero-width scan of its finder, and misuse is reported at its source.
use serde_json::Value;

const ARROW: &str = "CSNitrogen.Syntax.LambdaBoundary.FindArrow";

fn prepare(members: &str) -> Result<Value, nitride_prepare::PrepareError> {
    let text = format!(
        "syntax module Test {{\n boundary Arrow = {ARROW};\n boundary Hole = CSNitrogen.Syntax.InterpolatedStringBoundary.FindHoleEnd;\n token Name = ['a'..'z']+;\n syntax Value = Name;\n {members}\n}}"
    );
    nitride_prepare::prepare_sources(
        &[nitride_prepare::Source {
            path: "grammar.ngr".into(),
            text,
        }],
        "{\"types\":[],\"operations\":[],\"statements\":{}}",
        "Test.Start",
        "syntax",
    )
}

fn start(prepared: &Value) -> String {
    prepared["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Test.Start")
        .expect("no start rule")["expr"]
        .to_string()
}

#[test]
fn a_scan_lowers_to_its_finder() {
    let prepared = prepare("syntax Start = scan(Arrow) Value;").unwrap();
    let text = start(&prepared);
    assert!(
        text.contains(&format!(r#"{{"boundary":"{ARROW}","kind":"scan"}}"#)),
        "{text}"
    );
}

#[test]
fn a_negated_scan_is_a_negative_predicate() {
    let prepared = prepare("syntax Start = !scan(Arrow) Value;").unwrap();
    let text = start(&prepared);
    assert!(
        text.contains(&format!(
            r#"{{"inner":{{"boundary":"{ARROW}","kind":"scan"}},"kind":"predicate","positive":false}}"#
        )),
        "{text}"
    );
}

#[test]
fn an_existing_scan_function_keeps_its_meaning() {
    let prepared =
        prepare("function scan(r: Grammar.Rule): Grammar.Rule = r;\n syntax Start = scan(Value);")
            .unwrap();
    let text = start(&prepared);
    assert!(!text.contains("scan"), "{text}");
    assert!(text.contains(r#""name":"Test.Value""#), "{text}");
}

#[test]
fn misuse_is_reported() {
    for (members, message) in [
        (
            "syntax Start = scan(Missing) Value;",
            "unknown boundary 'Missing'",
        ),
        (
            "syntax Start = scan(Value) Value;",
            "unknown boundary 'Value'",
        ),
        (
            "token Start = scan(Arrow) \"x\";",
            "scan tests require syntax rules",
        ),
        (
            "syntax Start = lexical { match scan(Arrow) \"x\"; };",
            "scan tests are not supported inside a lexical block",
        ),
        (
            "syntax Start = scan(Hole) Value;",
            "scan finder CSNitrogen.Syntax.InterpolatedStringBoundary.FindHoleEnd is not provided by this program",
        ),
        (
            "function g(): Grammar.Rule = scan(Arrow);\n syntax Start = g();",
            // A function body keeps the call, whose argument is no value.
            "'Arrow' is not a parameter, a let, a variable or a rule",
        ),
    ] {
        let error = prepare(members).expect_err(members).to_string();
        assert!(error.contains(message), "{members}: {error}");
    }
}
