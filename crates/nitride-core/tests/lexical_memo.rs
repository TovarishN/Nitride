//! A rule whose body is a lexical block is memoized: an alternative that
//! parses the same block again at the same position, as `"""…"""u8` does
//! after the plain raw string, replays the first result, and the replay
//! observes what the first recognition read, so incremental reuse stays exact.
use nitride_core::*;

const QUOTED: u16 = 1;
const SUFFIXED: u16 = 2;
const PLAIN: u16 = 3;
const SEQUENTIAL: u16 = 5;
const REST: u16 = 6;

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

/// `Root = Item*`, `Item = Suffixed / Plain`, where `Quoted` is a lexical
/// block (`capture(q, '"', 1) [a-z]* run('"', exact, q) !" !"`), `Suffixed` is a
/// lexical block `parse(Quoted) "u8"` and `Plain = Value:Quoted`. With
/// `start` = `SEQUENTIAL`, the root is `Suffixed* Plain* Rest?` instead, where
/// `Rest` is the literal `"ab" !cd"`.
fn language_from(start: u16) -> &'static Language<'static> {
    let rules = vec![
        rule(
            "Root",
            false,
            Expr::Repeat {
                inner: &Expr::Ref(4),
                min: 0,
                max: u32::MAX,
            },
        ),
        rule(
            "Quoted",
            false,
            Expr::Lexical(&Expr::Sequence(&[
                Expr::Capture {
                    slot: 0,
                    character: '"',
                    minimum: 1,
                },
                Expr::Repeat {
                    inner: &Expr::Class(&[('a', 'z')]),
                    min: 0,
                    max: u32::MAX,
                },
                Expr::Run {
                    slot: 0,
                    character: '"',
                    mode: RunMode::Exact,
                },
                Expr::Predicate {
                    positive: false,
                    inner: &Expr::Literal(" !"),
                },
            ])),
        ),
        rule(
            "Suffixed",
            false,
            Expr::Lexical(&Expr::Sequence(&[
                Expr::Label("Value", &Expr::Ref(QUOTED)),
                Expr::Literal("u8"),
            ])),
        ),
        rule("Plain", false, Expr::Label("Value", &Expr::Ref(QUOTED))),
        rule(
            "Item",
            false,
            Expr::Choice(&[Expr::Ref(SUFFIXED), Expr::Ref(PLAIN)]),
        ),
        rule(
            "Sequential",
            false,
            Expr::Sequence(&[
                Expr::Repeat {
                    inner: &Expr::Ref(SUFFIXED),
                    min: 0,
                    max: u32::MAX,
                },
                Expr::Repeat {
                    inner: &Expr::Ref(PLAIN),
                    min: 0,
                    max: u32::MAX,
                },
                Expr::Repeat {
                    inner: &Expr::Ref(REST),
                    min: 0,
                    max: 1,
                },
            ]),
        ),
        rule("Rest", false, Expr::Literal(r#""ab" !cd""#)),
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
        source_hash: "lexical-memo-test",
    }))
}

fn language() -> &'static Language<'static> {
    language_from(0)
}

fn snapshot(text: &str) -> Result<ParseSnapshot, Diagnostic> {
    parse_snapshot(
        language(),
        text,
        Limits::default(),
        SnapshotMode::Strict(ParseOptions::default()),
    )
}

fn shape(tree: &SyntaxTree) -> Vec<(u16, [u32; 2], u32)> {
    tree.nodes
        .iter()
        .map(|n| (n.rule, n.span, n.child_count))
        .collect()
}

#[test]
fn a_block_parsed_again_at_the_same_position_is_replayed() {
    let snapshot = snapshot(r#""ab" """cd"""u8 """ef""""#).unwrap();
    let tree = snapshot.materialize().unwrap();
    let spans = |rule| {
        tree.nodes
            .iter()
            .filter(|n| n.rule == rule)
            .map(|n| n.span)
            .collect::<Vec<_>>()
    };
    assert_eq!(spans(PLAIN), [[0, 4], [16, 24]]);
    assert_eq!(spans(SUFFIXED), [[5, 15]]);
    assert_eq!(spans(QUOTED), [[0, 4], [5, 13], [16, 24]]);
    // `Suffixed` fails after `Quoted` matched at 0 and 16; `Plain` replays it.
    assert!(snapshot.stats().memo_hits >= 2, "{:?}", snapshot.stats());
    assert_eq!(
        shape(&tree),
        shape(&parse(language(), r#""ab" """cd"""u8 """ef""""#, Limits::default()).unwrap())
    );
}

#[test]
fn a_failed_block_is_replayed_as_the_same_failure() {
    let Err(strict) = snapshot(r#""ab" "cd"#) else {
        panic!("an unclosed quote parses")
    };
    let full = parse(language(), r#""ab" "cd"#, Limits::default()).unwrap_err();
    assert_eq!(strict.span, full.span);
    assert_eq!(strict.message, full.message);
}

#[test]
fn incremental_output_matches_a_fresh_parse_when_an_edit_changes_a_memoized_block() {
    for (old, edit, new) in [
        (r#""ab" "cd""#, ([9, 9], "u8"), r#""ab" "cd"u8"#),
        (r#""ab" "cd"u8"#, ([9, 11], ""), r#""ab" "cd""#),
        (r#""ab"u8 "cd""#, ([2, 3], "x"), r#""ax"u8 "cd""#),
        (r#""ab" "cd""#, ([0, 1], r#"""""#), r#"""""ab" "cd""#),
        (r#""ab" "cd""#, ([3, 4], r#""""u8"#), r#""ab""""u8 "cd""#),
        (r#""""ab"""u8"#, ([6, 8], r#"""#), r#""""ab"u8"#),
    ] {
        let snapshot = snapshot(old).unwrap();
        let edited = snapshot.edit(
            &TextEdit {
                range: edit.0,
                replacement: edit.1.into(),
            },
            Limits::default(),
        );
        let full = parse(language(), new, Limits::default());
        match (edited, full) {
            (Ok(edited), Ok(full)) => assert_eq!(
                shape(&edited.materialize().unwrap()),
                shape(&full),
                "{old} -> {new}"
            ),
            (edited, full) => assert_eq!(edited.is_err(), full.is_err(), "{old} -> {new}"),
        }
    }
}

#[test]
fn a_recovering_parse_replays_blocks_as_a_strict_one_does() {
    let text = r#""ab" "cd"u8 "ef"#;
    let recovered = parse_snapshot(
        language(),
        text,
        Limits::default(),
        SnapshotMode::Recovering(RecoveryOptions::default()),
    )
    .unwrap();
    let tree = recovered.materialize().unwrap();
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.rule == SUFFIXED && n.span == [5, 11])
    );
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.rule == PLAIN && n.span == [0, 4])
    );
}

/// The block first matches inside a failed `Suffixed*` iteration, and `Plain*`
/// replays it in an element of its own: that element must record what the
/// match read, including its lookahead past the close, or an edit there would
/// reuse it.
#[test]
fn a_replay_in_another_element_records_what_the_match_read() {
    let language = language_from(SEQUENTIAL);
    for (old, edit, new) in [
        (r#""ab""#, ([4, 4], r#"""#), r#""ab"""#),
        (r#""ab" "cd""#, ([4, 4], r#"""#), r#""ab"" "cd""#),
        (r#""ab""#, ([4, 4], "u8"), r#""ab"u8"#),
        (r#""ab" "cd""#, ([5, 6], "!"), r#""ab" !cd""#),
    ] {
        let snapshot = parse_snapshot(
            language,
            old,
            Limits::default(),
            SnapshotMode::Strict(ParseOptions::default()),
        )
        .unwrap();
        let edited = snapshot.edit(
            &TextEdit {
                range: edit.0,
                replacement: edit.1.into(),
            },
            Limits::default(),
        );
        let full = parse(language, new, Limits::default());
        match (edited, full) {
            (Ok(edited), Ok(full)) => assert_eq!(
                shape(&edited.materialize().unwrap()),
                shape(&full),
                "{old} -> {new}"
            ),
            (edited, full) => assert_eq!(edited.is_err(), full.is_err(), "{old} -> {new}"),
        }
    }
}
