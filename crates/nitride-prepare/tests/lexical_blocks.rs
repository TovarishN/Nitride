//! Preparation of `lexical { … }` bodies: counted runs, inline syntax, text
//! leaves and bounded groups lower to the prepared model, and misuse is
//! reported at its source.
use nitride_core::natives::{NativeBoundary, Natives};
use serde_json::Value;

/// Functions a program supplies; preparing a grammar never calls them.
const NATIVES: Natives = Natives {
    boundaries: &[NativeBoundary {
        name: "Test.Host.FindHoleEnd",
        path: "find_hole_end",
        find: |_, _| None,
    }],
    ..Natives::NONE
};

fn syntax(body: &str) -> Result<Value, nitride_prepare::PrepareError> {
    let text = format!(
        "syntax module Test {{\n boundary Hole = Test.Host.FindHoleEnd;\n token Name = ['a'..'z']+;\n token Plain = [^ '\"' '{{' '}}'];\n syntax Value = Name;\n syntax Start = {body};\n}}"
    );
    let source = nitride_prepare::Source {
        path: "grammar.ngr".into(),
        text,
    };
    nitride_prepare::catalog(&[])
        .unwrap()
        .prepare_all_in(&[source], "Test.Start", "syntax", &NATIVES)
        .map(|prepared| prepared.data)
        .map_err(|errors| errors.into_iter().next().unwrap())
}

fn rule<'v>(prepared: &'v Value, name: &str) -> &'v Value {
    prepared["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name)
        .unwrap_or_else(|| panic!("no rule {name}"))
}

#[test]
fn a_block_lowers_to_slots_nodes_text_and_a_bounded_group() {
    let prepared = syntax(
        "lexical { fragment Piece = Plain / run('\"', shorter, q); inline syntax Hole = run('{', exact, b) bounded(Hole) { V:parse(Value) } run('}', exact, b); match capture(b, '$', 1) capture(q, '\"', 3) (Hole / text(Piece+))* run('\"', exact, q); }",
    )
    .unwrap();
    let start = rule(&prepared, "Test.Start");
    assert_eq!(start["expr"]["kind"], "lexical");
    let text = start["expr"].to_string();
    assert!(
        text.contains(r#""kind":"capture","min":1,"slot":0"#),
        "{text}"
    );
    assert!(
        text.contains(r#""kind":"run","mode":"shorter","slot":1"#),
        "{text}"
    );
    assert!(text.contains(r#""kind":"node""#) && text.contains(r#""rule":"Test.Start.Hole""#));
    assert!(text.contains(r#""rule":"Test.Start.Text""#), "{text}");
    assert!(text.contains(r#""boundary":"Test.Host.FindHoleEnd""#));
    assert!(
        text.contains(r#""kind":"ref","name":"Test.Value""#),
        "{text}"
    );
    assert_eq!(rule(&prepared, "Test.Start.Text")["lexical"], true);
    assert_eq!(rule(&prepared, "Test.Start.Hole")["lexical"], false);
}

#[test]
fn misuse_is_reported() {
    for (body, message) in [
        (
            "lexical { match run('\"', exact, q); }",
            "width q is not captured",
        ),
        (
            "lexical { match capture(q, '\"', 3) Name capture(r, '\"', 1); }",
            "width r is not captured",
        ),
        (
            "lexical { match capture(q, '\"', 0); }",
            "a capture's minimum is a positive integer",
        ),
        (
            "lexical { fragment A = B; fragment B = A; match capture(q, '\"', 1) A; }",
            "refers to itself",
        ),
        (
            "lexical { match capture(q, '\"', 1) text(parse(Value)); }",
            "parse cannot appear inside text",
        ),
        (
            "lexical { match capture(q, '\"', 1) bounded(Missing) { parse(Value) }; }",
            "unknown boundary Missing",
        ),
        ("Name text(Name)", "appear only in a lexical block"),
        (
            "Name / lexical { match capture(q, '\"', 1); }",
            "whole body",
        ),
        (
            "lexical { inline syntax Text = Name; match capture(q, '\"', 1) Text; }",
            "collide",
        ),
    ] {
        let error = syntax(body).expect_err(body);
        assert!(error.message.contains(message), "{body}: {}", error.message);
    }
}

#[test]
fn a_boundary_must_be_built_in() {
    let error = nitride_prepare::prepare_sources(
        &[nitride_prepare::Source {
            path: "grammar.ngr".into(),
            text: "syntax module Test { boundary B = My.Host.Find; token N = ['a'..'z']+; syntax V = N; syntax Start = lexical { match bounded(B) { parse(V) }; }; }".into(),
        }],
        "{\"types\":[],\"operations\":[],\"statements\":{}}",
        "Test.Start",
        "syntax",
    )
    .unwrap_err();
    assert!(
        error.message.contains("is not provided by this program"),
        "{}",
        error.message
    );
}
