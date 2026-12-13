//! Tied extensible alternatives are kept as Nitrogen's Ambiguous node.
use nitride_core::*;

fn rule(
    name: &'static str,
    expr: Expr<'static>,
    precedence: u32,
    owner: Option<u16>,
) -> Rule<'static> {
    Rule {
        name,
        lexical: false,
        expr,
        except: &[],
        precedence,
        right_associative: false,
        transparent: false,
        alias: false,
        owner,
        reads: 0,
        operand_arms: false,
        action: Action::None,
    }
}

/// `Expr` with prefixes `Name = 'a'`, and two equally ranked infixes
/// `Plus = Expr '+' Expr` and `Add = Expr '+' Expr`; `tied_prefix` adds
/// `Other = 'a'` as a second prefix.
fn language(tied_prefix: bool, profile: Profile) -> &'static Language<'static> {
    let infix: &'static [Expr<'static>] = &[Expr::Ref(0), Expr::Literal("+"), Expr::Ref(0)];
    let prefixes: &'static [u16] = if tied_prefix { &[1, 4] } else { &[1] };
    Box::leak(Box::new(Language {
        trivia: TriviaPolicy::Nitrogen,
        profile,
        start: 0,
        rules: Box::leak(
            vec![
                rule(
                    "Expr",
                    Expr::Pratt {
                        prefixes,
                        infixes: &[2, 3],
                        memoize: true,
                    },
                    0,
                    None,
                ),
                rule("Name", Expr::Literal("a"), 0, None),
                rule("Plus", Expr::Sequence(infix), 1, Some(0)),
                rule("Add", Expr::Sequence(infix), 1, Some(0)),
                rule("Other", Expr::Literal("a"), 0, None),
            ]
            .into_boxed_slice(),
        ),
        types: &[],
        operations: &[],
        handlers: &[],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "test",
    }))
}

/// Each node as (rule, span, children), from the root in preorder.
fn shape(language: &Language<'_>, tree: &SyntaxTree<'_>) -> Vec<(String, [u32; 2], usize)> {
    let mut out = Vec::new();
    let mut stack = vec![tree.root];
    while let Some(id) = stack.pop() {
        let node = tree.nodes[id as usize];
        let name = language.rules[node.rule as usize].name;
        let name = if tree.is_ambiguity(id) {
            format!("?{name}")
        } else {
            name.to_string()
        };
        out.push((name, node.span, node.child_count as usize));
        stack.extend(tree.children(id).iter().rev().map(|e| e.node));
    }
    out
}

#[test]
fn tied_infixes_parse_with_one_ambiguous_node_and_diagnostic() {
    let language = language(false, Profile::SyntaxOnly);
    let tree = parse(language, "a + a", Limits::default()).unwrap();
    assert!(tree.is_ambiguity(tree.root));
    assert_eq!(
        shape(language, &tree),
        [
            ("?Expr".into(), [0, 5], 2),
            ("Plus".into(), [0, 5], 2),
            ("Name".into(), [0, 1], 0),
            ("Name".into(), [4, 5], 0),
            ("Add".into(), [0, 5], 2),
            ("Name".into(), [0, 1], 0),
            ("Name".into(), [4, 5], 0),
        ]
    );
    let diagnostics = tree.ambiguity_diagnostics();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].span, [0, 5]);
    assert_eq!(diagnostics[0].message, "ambiguous parse: Plus or Add");
}

#[test]
fn an_ambiguous_operand_continues_the_loop() {
    let language = language(true, Profile::SyntaxOnly);
    let tree = parse(language, "a", Limits::default()).unwrap();
    assert_eq!(shape(language, &tree)[0], ("?Expr".into(), [0, 1], 2));
    // The ambiguous prefix is the left operand of each tied infix.
    let tree = parse(language, "a + a", Limits::default()).unwrap();
    assert_eq!(tree.ambiguity_diagnostics().len(), 3);
}

#[test]
fn snapshots_build_the_same_tree_and_report_ambiguity() {
    for tied_prefix in [false, true] {
        let language = language(tied_prefix, Profile::SyntaxOnly);
        for text in ["a", "a + a", "a + a + a"] {
            let flat = parse(language, text, Limits::default()).unwrap();
            for mode in [
                SnapshotMode::Strict(ParseOptions::default()),
                SnapshotMode::Recovering(RecoveryOptions::default()),
            ] {
                let snapshot =
                    parse_borrowed_snapshot(language, text, Limits::default(), mode).unwrap();
                let tree = snapshot.materialize().unwrap();
                assert_eq!(shape(language, &tree), shape(language, &flat), "{text}");
                assert_eq!(
                    snapshot.diagnostics(),
                    flat.ambiguity_diagnostics(),
                    "{text}"
                );
            }
        }
    }
}

#[test]
fn edits_keep_and_drop_ambiguity_diagnostics() {
    let language = language(false, Profile::SyntaxOnly);
    let mode = SnapshotMode::Strict(ParseOptions::default());
    let plain = parse_borrowed_snapshot(language, "a", Limits::default(), mode).unwrap();
    assert!(plain.diagnostics().is_empty());
    // An edit far from an ambiguity it reuses still reports it.
    let tied = plain
        .edit(
            &TextEdit {
                range: [1, 1],
                replacement: " + a".into(),
            },
            Limits::default(),
        )
        .unwrap();
    assert_eq!(tied.diagnostics().len(), 1);
    let longer = tied
        .edit(
            &TextEdit {
                range: [0, 0],
                replacement: "  ".into(),
            },
            Limits::default(),
        )
        .unwrap();
    assert_eq!(longer.diagnostics().len(), 1);
    assert_eq!(longer.diagnostics()[0].span, [2, 7]);
    let gone = longer
        .edit(
            &TextEdit {
                range: [3, 7],
                replacement: "".into(),
            },
            Limits::default(),
        )
        .unwrap();
    assert!(gone.diagnostics().is_empty(), "{:?}", gone.diagnostics());
}

#[test]
fn semantics_do_not_admit_an_ambiguous_tree() {
    let language = language(false, Profile::Typed);
    let tree = parse(language, "a + a", Limits::default()).unwrap();
    let errors = compile(language, &tree, Limits::default()).err().unwrap();
    assert_eq!(errors[0].category, "ambiguity");
}
