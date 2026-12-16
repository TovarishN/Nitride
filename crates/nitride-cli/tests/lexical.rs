//! The engine fixture's `lexical` language: lexical blocks with counted runs and
//! bounded holes parse alike in the flat interpreter, the shared interpreter
//! and the generated parser, across strict, edited and recovering snapshots.
use nitride_cli::lexical::{LANGUAGE, PARSER};
use nitride_core::*;

const SAMPLE: &str = include_str!("../../nitride-engine-fixture/lexical/sample.lexical");

/// Rule name and span of every node, in node order.
fn shape(tree: &SyntaxTree<'_>) -> Vec<(&'static str, [u32; 2])> {
    tree.nodes
        .iter()
        .map(|n| (LANGUAGE.rules[n.rule as usize].name, n.span))
        .collect()
}

/// Rule names and source text of the nodes, in source order (outer first).
fn texts<'s>(tree: &SyntaxTree<'_>, source: &'s str) -> Vec<(&'static str, &'s str)> {
    let mut nodes: Vec<_> = tree.nodes.iter().collect();
    nodes.sort_by_key(|n| (n.span[0], std::cmp::Reverse(n.span[1])));
    nodes
        .into_iter()
        .map(|n| {
            let name = LANGUAGE.rules[n.rule as usize].name;
            (
                name.strip_prefix("Lexical.").unwrap_or(name),
                &source[n.span[0] as usize..n.span[1] as usize],
            )
        })
        .collect()
}

const STRICT: SnapshotMode = SnapshotMode::Strict(ParseOptions {
    strict_comments: false,
    token_children: false,
    alias_nodes: false,
    conditional_symbols: &[],
});

fn generated(source: &str, mode: SnapshotMode) -> SyntaxTree<'static> {
    parse_snapshot_generated(&PARSER, source, Limits::default(), mode)
        .unwrap()
        .materialize()
        .unwrap()
}

fn shared(source: &str, mode: SnapshotMode) -> SyntaxTree<'static> {
    parse_snapshot(&LANGUAGE, source, Limits::default(), mode)
        .unwrap()
        .materialize()
        .unwrap()
}

#[test]
fn every_parser_agrees_on_the_sample() {
    let flat = parse(&LANGUAGE, SAMPLE, Limits::default()).unwrap();
    assert_eq!(shape(&shared(SAMPLE, STRICT)), shape(&flat));
    assert_eq!(shape(&generated(SAMPLE, STRICT)), shape(&flat));
    let nodes = texts(&flat, SAMPLE);
    let count = |kind: &str| nodes.iter().filter(|(k, _)| *k == kind).count();
    assert_eq!(count("Raw"), 7);
    assert_eq!(count("Raw.Hole"), 8);
    assert_eq!(count("Raw.MultiLine"), 1);
}

#[test]
fn holes_end_at_their_first_top_level_colon_or_brace() {
    let source = "b = $\"\"\"sum {x + 1} and {y:F2} end\"\"\";";
    let nodes = texts(
        &parse(&LANGUAGE, source, Limits::default()).unwrap(),
        source,
    );
    let holes: Vec<_> = nodes
        .iter()
        .filter(|(k, _)| k.starts_with("Raw.") && *k != "Raw.SingleLine")
        .collect();
    assert_eq!(
        holes,
        [
            &("Raw.Text", "sum "),
            &("Raw.Hole", "{x + 1}"),
            &("Raw.CloseTail", "}"),
            &("Raw.Text", " and "),
            &("Raw.Hole", "{y:F2}"),
            &("Raw.FormatTail", ":F2}"),
            &("Raw.Text", "F2"),
            &("Raw.Text", " end"),
        ]
    );
}

#[test]
fn text_read_one_character_at_a_time_keeps_its_span_and_failure() {
    let source = "a = $\"\"\"é😀 \"\" ß{x}ж\"\"\";";
    let flat = parse(&LANGUAGE, source, Limits::default()).unwrap();
    assert_eq!(shape(&shared(source, STRICT)), shape(&flat));
    assert_eq!(shape(&generated(source, STRICT)), shape(&flat));
    let nodes = texts(&flat, source);
    assert!(nodes.contains(&("Raw.Text", "é😀 \"\" ß")), "{nodes:?}");
    assert!(nodes.contains(&("Raw.Text", "ж")), "{nodes:?}");
    for broken in [
        "a = $\"\"\"é😀",
        "a = $\"\"\"é\nß\"\"\";",
        "a = $\"\"\"é } ß\"\"\";",
    ] {
        let shared = parse_snapshot(&LANGUAGE, broken, Limits::default(), STRICT);
        let generated = parse_snapshot_generated(&PARSER, broken, Limits::default(), STRICT);
        let (Err(shared), Err(generated)) = (shared, generated) else {
            panic!("{broken:?} parses")
        };
        assert_eq!(shared.span, generated.span, "{broken:?}");
        assert_eq!(shared.message, generated.message, "{broken:?}");
    }
}

#[test]
fn widths_decide_what_closes_and_what_is_content() {
    let accepts = |source: &str| parse(&LANGUAGE, source, Limits::default()).is_ok();
    // Three quotes close a three-quote literal; two are content.
    assert!(accepts("a = $\"\"\"x \"\" y\"\"\";"));
    // Four quotes do not close it.
    assert!(!accepts("a = $\"\"\"x\"\"\"\";"));
    assert!(accepts("a = $\"\"\"\"x\"\"\"\";"));
    // One `$`: a single brace opens a hole and two braces are invalid.
    assert!(!accepts("a = $\"\"\"{{x}}\"\"\";"));
    // Two `$`: a single brace is content and two open the hole.
    assert!(accepts("a = $$\"\"\"{x}{{x}}\"\"\";"));
    // A hole's close is the leading width of a longer run.
    assert!(accepts("a = $$\"\"\"{{x}}}\"\"\";"));
    // A multi-line literal's closing line holds only its quotes.
    assert!(accepts("a = $\"\"\"\n  x\n  \"\"\";"));
    assert!(!accepts("a = $\"\"\"\n  x \"\"\";"));
}

#[test]
fn edits_that_change_widths_or_holes_reparse_like_a_fresh_parse() {
    // Each edit inserts text at the first difference.
    for (from, to) in [
        ("a = $\"\"\"x {y} z\"\"\";", "a = $\"\"\"x {yy} z\"\"\";"),
        ("a = $\"\"\"x {y} z\"\"\";", "a = $\"\"\"x {y:q} z\"\"\";"),
        ("a = $\"\"\"x {y} z\"\"\";", "a = $\"\"\"x {y + 1} z\"\"\";"),
        // Three quotes are content in a four-quote literal.
        (
            "a = $\"\"\"\"x\"\" z\"\"\"\"; b = 1;",
            "a = $\"\"\"\"x\"\"\" z\"\"\"\"; b = 1;",
        ),
        // These no longer parse: a run too long to close or to be content.
        ("a = $\"\"\"x {y} z\"\"\";", "a = $\"\"\"x {y}} z\"\"\";"),
        ("a = $$\"\"\"x {y} z\"\"\";", "a = $$\"\"\"x {{y} z\"\"\";"),
        (
            "a = $\"\"\"x \"\" z\"\"\"; b = 1;",
            "a = $\"\"\"x \"\"\" z\"\"\"; b = 1;",
        ),
        ("a = $\"\"\"x\"\"\"; b = 1;", "a = $\"\"\"x\"\"\"\"; b = 1;"),
    ] {
        let at = from
            .bytes()
            .zip(to.bytes())
            .position(|(a, b)| a != b)
            .unwrap();
        let edit = TextEdit {
            range: [at as u32; 2],
            replacement: to[at..at + to.len() - from.len()].into(),
        };
        assert_eq!(
            format!("{}{}{}", &from[..at], edit.replacement, &from[at..]),
            to
        );
        let fresh = parse(&LANGUAGE, to, Limits::default());
        for base in [
            parse_snapshot_generated(&PARSER, from, Limits::default(), STRICT).unwrap(),
            parse_snapshot(&LANGUAGE, from, Limits::default(), STRICT).unwrap(),
        ] {
            let edited = base.edit(&edit, Limits::default());
            match &fresh {
                Ok(full) => assert_eq!(
                    shape(&edited.unwrap().materialize().unwrap()),
                    shape(full),
                    "{to}"
                ),
                Err(_) => assert!(edited.is_err(), "{to} parsed after an edit but not fresh"),
            }
        }
    }
}

#[test]
fn a_malformed_literal_recovers_and_keeps_later_assignments() {
    let source = "a = $\"\"\"open {x\nb = 2;\nc = $\"\"\"ok {y}\"\"\";\n";
    let recovering = SnapshotMode::Recovering(RecoveryOptions::default());
    let flat = parse_recovering(
        &LANGUAGE,
        source,
        Limits::default(),
        RecoveryOptions::default(),
    );
    assert!(!flat.diagnostics.is_empty());
    assert_eq!(shape(&generated(source, recovering)), shape(&flat.tree));
    assert_eq!(shape(&shared(source, recovering)), shape(&flat.tree));
    let nodes = texts(&flat.tree, source);
    assert!(nodes.contains(&("Raw", "$\"\"\"ok {y}\"\"\"")), "{nodes:?}");
    assert!(nodes.contains(&("Assignment", "b = 2;")), "{nodes:?}");
}
