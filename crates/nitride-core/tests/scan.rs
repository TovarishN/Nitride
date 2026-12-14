//! `scan(B)` tests: a zero-width test whose finder's reads count as the
//! enclosing rule's, so incremental reuse stays exact.
use nitride_core::boundary::Text;
use nitride_core::*;
use std::cell::Cell;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

/// Skips letters and spaces; finds a following `=>`.
fn arrow(text: &dyn Text, start: usize) -> Option<usize> {
    CALLS.with(|calls| calls.set(calls.get() + 1));
    let mut at = start;
    while let Some(c) = text.get(at) {
        match c {
            'a'..='z' | ' ' => at += 1,
            '=' if text.get(at + 1) == Some('>') => return Some(at + 2),
            _ => return None,
        }
    }
    None
}

const SCAN: Expr<'static> = Expr::Scan {
    boundary: "Test.Arrow",
    find: arrow,
};
const NAME: u16 = 1;
const LAMBDA: u16 = 5;
const CALL: u16 = 6;

fn rule(name: &'static str, lexical: bool, expr: Expr<'static>) -> Rule<'static> {
    Rule {
        name,
        expr,
        precedence: 0,
        owner: None,
        lexical,
        except: &[],
        right_associative: false,
        transparent: false,
        alias: false,
        reads: 0,
        operand_arms: false,
        action: Action::None,
    }
}

/// `Line = Word* Tail?`, where `Word = !scan(Arrow) Name`, and `Item =
/// Lambda / Call`, where `Lambda = scan(Arrow) Name "=>" Name`.
fn language(start: u16) -> &'static Language<'static> {
    let rules = vec![
        rule("Root", false, Expr::Ref(3)),
        rule(
            "Name",
            true,
            Expr::Repeat {
                inner: &Expr::Class(&[('a', 'z')]),
                min: 1,
                max: u32::MAX,
            },
        ),
        rule(
            "Word",
            false,
            Expr::Sequence(&[
                Expr::Predicate {
                    positive: false,
                    inner: &SCAN,
                },
                Expr::Ref(NAME),
            ]),
        ),
        rule(
            "Line",
            false,
            Expr::Sequence(&[
                Expr::Repeat {
                    inner: &Expr::Ref(2),
                    min: 0,
                    max: u32::MAX,
                },
                Expr::Repeat {
                    inner: &Expr::Ref(4),
                    min: 0,
                    max: 1,
                },
            ]),
        ),
        rule(
            "Tail",
            false,
            Expr::Sequence(&[Expr::Ref(NAME), Expr::Literal("=>"), Expr::Ref(NAME)]),
        ),
        rule(
            "Lambda",
            false,
            Expr::Sequence(&[SCAN, Expr::Ref(NAME), Expr::Literal("=>"), Expr::Ref(NAME)]),
        ),
        rule(
            "Call",
            false,
            Expr::Sequence(&[
                Expr::Ref(NAME),
                Expr::Literal("("),
                Expr::Ref(NAME),
                Expr::Literal(")"),
            ]),
        ),
        rule(
            "Item",
            false,
            Expr::Choice(&[Expr::Ref(LAMBDA), Expr::Ref(CALL)]),
        ),
    ];
    Box::leak(Box::new(Language {
        trivia: TriviaPolicy::Nitrogen,
        profile: Profile::SyntaxOnly,
        rules: Box::leak(rules.into_boxed_slice()),
        start,
        types: &[],
        operations: &[],
        handlers: &[],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "scan-test",
    }))
}

fn shape(tree: &SyntaxTree) -> Vec<(u16, [u32; 2], u32)> {
    tree.nodes
        .iter()
        .map(|n| (n.rule, n.span, n.child_count))
        .collect()
}

fn rules(tree: &SyntaxTree) -> Vec<u16> {
    tree.nodes.iter().map(|n| n.rule).collect()
}

#[test]
fn a_passing_scan_consumes_nothing_and_adds_no_node() {
    let tree = parse(language(7), "a => b", Limits::default()).unwrap();
    let lambda = tree
        .nodes
        .iter()
        .find(|n| n.rule == LAMBDA)
        .expect("lambda");
    assert_eq!(lambda.span, [0, 6]);
    assert!(!rules(&tree).contains(&CALL));
}

#[test]
fn a_failing_scan_rejects_the_alternative_before_it_parses() {
    CALLS.with(|calls| calls.set(0));
    let tree = parse(language(7), "f(x)", Limits::default()).unwrap();
    assert!(rules(&tree).contains(&CALL));
    assert!(!rules(&tree).contains(&LAMBDA));
    assert_eq!(CALLS.with(Cell::get), 1);
}

#[test]
fn a_negated_scan_matches_where_the_finder_finds_no_end() {
    let words = parse(language(0), "a b", Limits::default()).unwrap();
    assert_eq!(rules(&words).iter().filter(|&&r| r == 2).count(), 2);
    let tail = parse(language(0), "a => b", Limits::default()).unwrap();
    assert!(!rules(&tail).contains(&2));
    assert!(rules(&tail).contains(&4));
}

/// A node whose scan read past its own end is not reused after an edit there.
#[test]
fn incremental_output_matches_a_fresh_parse_when_an_edit_changes_what_a_scan_read() {
    for (start, old, edit, new) in [
        (0, "a b", ([1, 2], " => "), "a => b"),
        (0, "a => b", ([1, 5], " "), "a b"),
        (0, "a b c", ([3, 4], " => "), "a b => c"),
        (7, "a => b", ([2, 4], "("), "a ( b"),
        (7, "f(x)", ([1, 2], " => "), "f => x)"),
    ] {
        let language = language(start);
        let snapshot = parse_snapshot(
            language,
            old,
            Limits::default(),
            SnapshotMode::Strict(ParseOptions::default()),
        );
        let Ok(snapshot) = snapshot else { continue };
        let edited = snapshot.edit(
            &TextEdit {
                range: edit.0,
                replacement: edit.1.into(),
            },
            Limits::default(),
        );
        let full = parse(language, new, Limits::default());
        match (edited, full) {
            (Ok(edited), Ok(full)) => {
                assert_eq!(
                    shape(&edited.materialize().unwrap()),
                    shape(&full),
                    "{old} -> {new}"
                )
            }
            (edited, full) => assert_eq!(edited.is_err(), full.is_err(), "{old} -> {new}"),
        }
    }
}

/// After several edits the text is in pieces; the scan reads across them.
#[test]
fn a_scan_reads_across_the_pieces_of_an_edited_text() {
    let language = language(0);
    let mut text = String::from("xz w yy");
    let mut snapshot = parse_snapshot(
        language,
        &text,
        Limits::default(),
        SnapshotMode::Strict(ParseOptions::default()),
    )
    .unwrap();
    // The second edit puts the arrow in its own piece: the first word's scan
    // reads from the original text through it. The third removes it again.
    for (range, replacement) in [([0, 1], "z"), ([2, 5], " => "), ([2, 6], " w ")] {
        text.replace_range(range[0] as usize..range[1] as usize, replacement);
        snapshot = snapshot
            .edit(
                &TextEdit {
                    range,
                    replacement: replacement.into(),
                },
                Limits::default(),
            )
            .unwrap_or_else(|e| panic!("{text}: {e:?}"));
        let full = parse(language, &text, Limits::default()).unwrap();
        assert_eq!(
            shape(&snapshot.materialize().unwrap()),
            shape(&full),
            "{text}"
        );
    }
    assert_eq!(text, "zz w yy");
}
