//! A `csharpN` trivia policy parses C# preprocessed text: directives and
//! inactive sections are trivia, and trees show the authored text.
use nitride_core::*;

/// `Program = Item*; Item = Name ";"; token Name = ['a'..'z']+;`
fn language() -> &'static Language<'static> {
    let rule = |name, expr, lexical| Rule {
        name,
        expr,
        lexical,
        action: Action::None,
        except: &[],
        precedence: 0,
        right_associative: false,
        transparent: false,
        alias: false,
        owner: None,
        reads: 0,
        operand_arms: false,
    };
    Box::leak(Box::new(Language {
        trivia: TriviaPolicy::Preprocessed(&csharp::CSHARP15),
        profile: Profile::SyntaxOnly,
        start: 0,
        source_hash: "preprocessing",
        types: &[],
        handlers: &[],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        operations: &[],
        rules: Box::leak(
            vec![
                rule(
                    "Program",
                    Expr::Repeat {
                        inner: &Expr::Ref(1),
                        min: 0,
                        max: u32::MAX,
                    },
                    false,
                ),
                rule(
                    "Item",
                    Expr::Sequence(&[Expr::Label("Name", &Expr::Ref(2)), Expr::Literal(";")]),
                    false,
                ),
                rule(
                    "Name",
                    Expr::Repeat {
                        inner: &Expr::Class(&[('a', 'z')]),
                        min: 1,
                        max: u32::MAX,
                    },
                    true,
                ),
            ]
            .into_boxed_slice(),
        ),
    }))
}

const STRICT: ParseOptions = ParseOptions {
    strict_comments: true,
    token_children: false,
    alias_nodes: false,
    conditional_symbols: &[],
};

fn items(tree: &SyntaxTree<'_>) -> Vec<String> {
    (0..tree.nodes.len() as u32)
        .filter(|id| tree.nodes[*id as usize].rule == 1)
        .map(|id| tree.text(id).unwrap().to_owned())
        .collect()
}

const SOURCE: &str = "#region r\na;\n#if X // x\nb c d;\n#else\n  c; // é\n#endif\n#endregion\n";

#[test]
fn directives_and_inactive_sections_are_trivia() {
    let tree = parse_with_options(language(), SOURCE, Limits::default(), STRICT).unwrap();
    assert_eq!(tree.source, SOURCE);
    assert_eq!(items(&tree), ["a;", "c;"]);
    let defined = ParseOptions {
        conditional_symbols: &["X"],
        ..STRICT
    };
    // `b c d;` is now active, and no item.
    assert!(parse_with_options(language(), SOURCE, Limits::default(), defined).is_err());
}

#[test]
fn preprocessing_errors_fail_strict_parses_and_are_reported_in_recovery() {
    let source = "#if X\na;\n";
    let error = parse_with_options(language(), source, Limits::default(), STRICT).unwrap_err();
    assert_eq!(
        (error.category, error.message.as_str()),
        ("preprocessing", "Expected #endif.")
    );
    let recovered = parse_recovering(language(), source, Limits::default(), Default::default());
    assert_eq!(recovered.tree.source, source);
    assert_eq!(recovered.diagnostics.len(), 1);
    assert_eq!(recovered.diagnostics[0].message, "Expected #endif.");
}

#[test]
fn snapshots_show_authored_text_and_follow_edits_that_change_sections() {
    let mode = SnapshotMode::Strict(STRICT);
    let source = "#if X\nb;\n#else\nc;\n#endif\na;\n";
    let snapshot = parse_snapshot(language(), source, Limits::default(), mode).unwrap();
    // The root spans its tokens, and shows the directives between them.
    assert_eq!(snapshot.root().text(), "c;\n#endif\na;");
    assert_eq!(items(&snapshot.materialize().unwrap()), ["c;", "a;"]);

    // `#if X` becomes `#if !X`: the other section is active.
    let at = source.find('X').unwrap() as u32;
    let negated = TextEdit {
        range: [at, at],
        replacement: "!".into(),
    };
    let edited = snapshot.edit(&negated, Limits::default()).unwrap();
    let expected = "#if !X\nb;\n#else\nc;\n#endif\na;\n";
    let tree = edited.materialize().unwrap();
    assert_eq!(tree.source, expected);
    assert_eq!(items(&tree), ["b;", "a;"]);
    let fresh = parse_with_options(language(), expected, Limits::default(), STRICT).unwrap();
    let spans = |t: &SyntaxTree<'_>| t.nodes.iter().map(|n| (n.rule, n.span)).collect::<Vec<_>>();
    assert_eq!(spans(&tree), spans(&fresh));

    // Removing `#endif` is a preprocessing error.
    let start = expected.find("#endif").unwrap() as u32;
    let unclosed = TextEdit {
        range: [start, start + 6],
        replacement: String::new(),
    };
    let Err(error) = edited.edit(&unclosed, Limits::default()) else {
        panic!("an unclosed #if parses")
    };
    assert_eq!(error.message, "Expected #endif.");

    // An ordinary edit keeps working.
    let end = expected.len() as u32;
    let appended = TextEdit {
        range: [end, end],
        replacement: "d;\n".into(),
    };
    let tree = edited
        .edit(&appended, Limits::default())
        .unwrap()
        .materialize()
        .unwrap();
    assert_eq!(items(&tree), ["b;", "a;", "d;"]);
}

#[test]
fn recovering_snapshots_report_preprocessing_diagnostics_once() {
    let mode = SnapshotMode::Recovering(RecoveryOptions::default());
    let source = "#if X\na;\n";
    let snapshot = parse_snapshot(language(), source, Limits::default(), mode).unwrap();
    assert_eq!(snapshot.diagnostics().len(), 1);
    let end = source.len() as u32;
    let edited = snapshot
        .edit(
            &TextEdit {
                range: [end, end],
                replacement: "b;\n".into(),
            },
            Limits::default(),
        )
        .unwrap();
    let messages: Vec<_> = edited
        .diagnostics()
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(messages, ["Expected #endif."]);
    let closed = edited
        .edit(
            &TextEdit {
                range: [end + 3, end + 3],
                replacement: "#endif\n".into(),
            },
            Limits::default(),
        )
        .unwrap();
    assert!(closed.diagnostics().is_empty());
}
