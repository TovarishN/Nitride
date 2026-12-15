use nitride_core::*;

type NormalNode = (u16, [u32; 2], Vec<(String, u32)>);
fn normalized(tree: &SyntaxTree) -> Vec<NormalNode> {
    tree.nodes
        .iter()
        .enumerate()
        .map(|(id, n)| {
            (
                n.rule,
                n.span,
                tree.children(id as u32)
                    .iter()
                    .map(|e| (tree.label(e).to_owned(), e.node))
                    .collect(),
            )
        })
        .collect()
}
fn compare(source: &str, options: ParseOptions, limits: Limits) -> Option<ParseSnapshot> {
    let old = parse_snapshot(
        &nitride_cli::csharp4::LANGUAGE,
        source,
        limits,
        SnapshotMode::Strict(options),
    );
    let new = parse_snapshot_compiled(
        &nitride_cli::csharp4::LEXERS,
        source,
        limits,
        SnapshotMode::Strict(options),
    );
    match (old, new) {
        (Ok(a), Ok(b)) => {
            assert_eq!(
                normalized(&a.materialize().unwrap()),
                normalized(&b.materialize().unwrap()),
                "{source}"
            );
            Some(b)
        }
        (Err(a), Err(b)) => {
            assert_eq!(a, b, "{source}");
            None
        }
        _ => panic!("compiled acceptance mismatch: {source}"),
    }
}
#[test]
fn compiled_csharp_lexers_activate_and_preserve_modes_unicode_and_exclusions() {
    for source in [
        "class C { int F(int value) { return value + 123; } }",
        "class @class { string é = @\"a\"\"b\"; char x = '\\u0041'; }",
        "class 𐐀 { double value = 1.2e-3; string text = \"é😀\"; }",
        "class \\u0043 { int from; }",
        "class class {}",
        "class C {/*",
    ] {
        for bits in 0..8 {
            let options = ParseOptions {
                strict_comments: bits & 1 != 0,
                token_children: bits & 2 != 0,
                alias_nodes: bits & 4 != 0,
                conditional_symbols: &[],
            };
            if let Some(snapshot) = compare(source, options, Limits::default()) {
                if options.token_children {
                    assert_eq!(snapshot.stats().native_lexical_calls, 0);
                } else {
                    assert!(snapshot.stats().native_lexical_calls > 0);
                }
            }
        }
    }
}
#[test]
fn compiled_parse_preserves_budget_errors() {
    let source = "class C { int F() { return a + 1; } }";
    for work in [0, 1, 20, 80, 300, 1000, 5000] {
        compare(
            source,
            ParseOptions::default(),
            Limits {
                work,
                parser_work_per_byte: 0,
                ..Limits::default()
            },
        );
    }
    for frames in [0, 1, 8, 16, 32, 64, 128] {
        compare(
            source,
            ParseOptions::default(),
            Limits {
                parser_frames: frames,
                ..Limits::default()
            },
        );
    }
}
#[test]
fn compiled_parse_matches_frozen_csharp_corpus() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/csharp4-reference.json")).unwrap();
    for case in cases.as_array().unwrap() {
        compare(
            case["source"].as_str().unwrap(),
            ParseOptions::default(),
            Limits::default(),
        );
    }
}
#[test]
fn compiled_snapshot_edits_recheck_lexical_boundaries() {
    let source = "class C { int identifier; }";
    let snapshot = parse_snapshot_compiled(
        &nitride_cli::csharp4::LEXERS,
        source,
        Limits::default(),
        SnapshotMode::Strict(ParseOptions::default()),
    )
    .unwrap();
    let start = source.find("identifier").unwrap() as u32;
    let edit = TextEdit {
        range: [start, start + 10],
        replacement: "éclair".into(),
    };
    let next = snapshot.edit(&edit, Limits::default()).unwrap();
    let fresh = compare(
        "class C { int éclair; }",
        ParseOptions::default(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        normalized(&next.materialize().unwrap()),
        normalized(&fresh.materialize().unwrap())
    );
    assert_eq!(next.stats().native_lexical_calls, 0);
    assert_eq!(snapshot.materialize().unwrap().source, source);
}

#[test]
fn compiled_ascii_runs_preserve_long_string_boundaries_and_limits() {
    for length in [7, 8, 31, 32, 33, 63, 64, 65, 129] {
        for suffix in ["", "é😀", "\\n", "\\u0041"] {
            let source = format!(
                "class C {{ string s = \"{}{suffix}\"; }}",
                "a".repeat(length)
            );
            for work in [0, 50, 200, 500, 1000, 2000, 10000] {
                compare(
                    &source,
                    ParseOptions::default(),
                    Limits {
                        work,
                        parser_work_per_byte: 0,
                        ..Limits::default()
                    },
                );
            }
            for frames in [0, 8, 16, 32, 64, 128] {
                compare(
                    &source,
                    ParseOptions::default(),
                    Limits {
                        parser_frames: frames,
                        ..Limits::default()
                    },
                );
            }
        }
    }
}

#[test]
fn edits_inside_ascii_runs_invalidate_the_entire_lexical_fact() {
    let source = format!("class C {{ string s = \"{}\"; }}", "a".repeat(128));
    let snapshot = parse_snapshot_compiled(
        &nitride_cli::csharp4::LEXERS,
        &source,
        Limits::default(),
        SnapshotMode::Strict(ParseOptions::default()),
    )
    .unwrap();
    let at = source.find('"').unwrap() + 64;
    for replacement in ["é😀", "\\n", "aaaaaaaa"] {
        let edit = TextEdit {
            range: [at as u32, at as u32 + 1],
            replacement: replacement.into(),
        };
        let mut changed = source.clone();
        changed.replace_range(at..at + 1, replacement);
        let edited = snapshot.edit(&edit, Limits::default()).unwrap();
        let fresh = compare(&changed, ParseOptions::default(), Limits::default()).unwrap();
        assert_eq!(
            normalized(&edited.materialize().unwrap()),
            normalized(&fresh.materialize().unwrap())
        );
        assert_eq!(edited.stats().native_lexical_calls, 0);
        assert_eq!(snapshot.materialize().unwrap().source, source);
    }
}

#[test]
fn native_depth_facts_do_not_reject_lower_budget_interpreted_edits() {
    use nitride_core::lexical::{CompiledLexers, LexicalContext};
    fn scan(c: &mut LexicalContext<'_>, d: u32) -> Option<bool> {
        c.enter(d)?;
        c.step(d + 1)?;
        let start = c.position();
        for level in 0..=32 {
            c.step(d + 2 + level)?;
        }
        if c.literal("z") {
            return Some(true);
        }
        c.restore(start);
        for text in ["b", "c", "a"] {
            c.step(d + 2)?;
            if c.literal(text) {
                return Some(true);
            }
            c.restore(start);
        }
        Some(false)
    }
    fn rule(name: &'static str, expr: Expr<'static>, lexical: bool) -> Rule<'static> {
        Rule {
            name,
            expr,
            lexical,
            except: &[],
            precedence: 0,
            right_associative: false,
            transparent: false,
            alias: false,
            owner: None,
            reads: 0,
            operand_arms: false,
            action: Action::None,
        }
    }
    let mut deep = Expr::Literal("z");
    for _ in 0..32 {
        deep = Expr::Label("nested", Box::leak(Box::new(deep)));
    }
    let language = Box::leak(Box::new(Language {
        trivia: nitride_core::TriviaPolicy::Nitrogen,
        profile: Profile::SyntaxOnly,
        start: 0,
        types: &[],
        operations: &[],
        handlers: &[],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "native-depth-test",
        rules: Box::leak(
            vec![
                rule(
                    "Root",
                    Expr::Repeat {
                        inner: &Expr::Ref(1),
                        min: 1,
                        max: u32::MAX,
                    },
                    false,
                ),
                rule(
                    "Item",
                    Expr::Sequence(&[Expr::Ref(2), Expr::Literal(";")]),
                    false,
                ),
                rule(
                    "Token",
                    Expr::Choice(Box::leak(
                        vec![
                            deep,
                            Expr::Literal("b"),
                            Expr::Literal("c"),
                            Expr::Literal("a"),
                        ]
                        .into_boxed_slice(),
                    )),
                    true,
                ),
            ]
            .into_boxed_slice(),
        ),
    }));
    let lexers = Box::leak(Box::new(CompiledLexers::new(
        language,
        &[None, None, Some(scan)],
    )));
    let original = parse_snapshot_compiled(
        lexers,
        "a;a;a;",
        Limits::default(),
        SnapshotMode::Strict(ParseOptions::default()),
    )
    .unwrap();
    assert!(original.stats().native_lexical_calls > 0);
    let limits = Limits {
        parser_frames: 20,
        ..Limits::default()
    };
    let fresh = parse_snapshot(
        language,
        "a;a;b;",
        limits,
        SnapshotMode::Strict(ParseOptions::default()),
    )
    .unwrap();
    let next = original
        .edit(
            &TextEdit {
                range: [4, 5],
                replacement: "b".into(),
            },
            limits,
        )
        .unwrap();
    assert_eq!(
        normalized(&fresh.materialize().unwrap()),
        normalized(&next.materialize().unwrap())
    );
    assert_eq!(next.stats().full_parse_fallbacks, 0);
}

#[test]
fn ascii_fusion_keeps_format_escape_unicode_and_limit_behavior() {
    for source in [
        "class C { int from; int value; int F(int x){ return x + 123; } }",
        "class C { int a\u{200d}b; }",
        "class C { int \\u0061; int \\U00000062; }",
        "class 𐐀 { string é = \"😀\"; }",
        "class C { int a; } @",
        "class C { string s = \"\\u0041\"; }",
    ] {
        for bits in 0..8 {
            compare(
                source,
                ParseOptions {
                    strict_comments: bits & 1 != 0,
                    token_children: bits & 2 != 0,
                    alias_nodes: bits & 4 != 0,
                    conditional_symbols: &[],
                },
                Limits::default(),
            );
        }
        for work in [0, 1, 10, 100, 1000, 10000] {
            compare(
                source,
                ParseOptions::default(),
                Limits {
                    work,
                    parser_work_per_byte: 0,
                    ..Default::default()
                },
            );
        }
        for frames in [0, 8, 16, 32, 64, 128] {
            compare(
                source,
                ParseOptions::default(),
                Limits {
                    parser_frames: frames,
                    ..Default::default()
                },
            );
        }
    }
}
#[test]
fn ascii_fusion_read_reach_keeps_comment_boundary_edits_and_old_readers() {
    let source = "class C { int left; int right; }";
    let original = parse_snapshot_compiled(
        &nitride_cli::csharp4::LEXERS,
        source,
        Limits::default(),
        SnapshotMode::Strict(ParseOptions::default()),
    )
    .unwrap();
    let at = source.find("; int").unwrap() + 1;
    let edit = TextEdit {
        range: [at as u32, (at + 1) as u32],
        replacement: "/*é*/".into(),
    };
    let next = original.edit(&edit, Limits::default()).unwrap();
    let mut changed = source.to_owned();
    changed.replace_range(at..at + 1, &edit.replacement);
    let fresh = compare(&changed, ParseOptions::default(), Limits::default()).unwrap();
    assert_eq!(
        normalized(&next.materialize().unwrap()),
        normalized(&fresh.materialize().unwrap())
    );
    assert_eq!(original.materialize().unwrap().source, source);
    assert_eq!(next.stats().native_lexical_calls, 0);
    assert_eq!(next.stats().full_parse_fallbacks, 0);
}

/// Runs of plain ASCII characters in `text(…)` are matched together. Other
/// characters of the class are matched one by one, so a text of them is the
/// reference: it costs the same and stops at the same budget.
#[test]
fn plain_character_runs_cost_what_single_characters_do() {
    use nitride_core::lexical::{CompiledLexers, LexicalContext};
    fn plain(c: &mut LexicalContext<'_>, d: u32) -> Option<bool> {
        c.enter(d)?;
        c.step(d + 1)?;
        Some(c.class([1 << 10, 1 << (b'~' - 64)], &[], true))
    }
    fn newline(c: &mut LexicalContext<'_>, d: u32) -> Option<bool> {
        c.enter(d)?;
        c.step(d + 1)?;
        Some(c.class([1 << 10, 0], &[], false))
    }
    const fn rule(name: &'static str, expr: Expr<'static>, lexical: bool) -> Rule<'static> {
        Rule {
            name,
            expr,
            lexical,
            except: &[],
            precedence: 0,
            right_associative: false,
            transparent: false,
            alias: false,
            owner: None,
            reads: 0,
            operand_arms: false,
            action: Action::None,
        }
    }
    static LANGUAGE: Language = Language {
        trivia: TriviaPolicy::Nitrogen,
        profile: Profile::SyntaxOnly,
        start: 0,
        types: &[],
        operations: &[],
        handlers: &[],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "plain-run-test",
        rules: &[
            rule(
                "Root",
                Expr::Lexical(&Expr::Sequence(&[
                    Expr::Literal("~"),
                    Expr::Text {
                        rule: 3,
                        inner: &Expr::Repeat {
                            inner: &Expr::Choice(&[Expr::Ref(1), Expr::Ref(2)]),
                            min: 1,
                            max: 40,
                        },
                    },
                    Expr::Literal("~"),
                ])),
                false,
            ),
            rule("Plain", Expr::NotClass(&[('\n', '\n'), ('~', '~')]), true),
            rule("NewLine", Expr::Class(&[('\n', '\n')]), true),
            rule("Text", Expr::Any, true),
        ],
    };
    static LEXERS: CompiledLexers =
        CompiledLexers::new(&LANGUAGE, &[None, Some(plain), Some(newline), None]);
    let parse = |source: &str, limits: Limits| {
        parse_snapshot_compiled(
            &LEXERS,
            source,
            limits,
            SnapshotMode::Strict(ParseOptions::default()),
        )
    };
    // Forty characters are the most the repeat takes.
    for shape in [
        "x",
        "xx",
        "\nx",
        "xxxxxxxx",
        "xxx\nxxxx\n\nx",
        &"x".repeat(40),
        &"x".repeat(41),
    ] {
        let runs = format!("~{shape}~");
        let singles = runs.replace('x', "é");
        let budgets = (0..400).map(|work| Limits {
            work,
            parser_work_per_byte: 0,
            ..Limits::default()
        });
        for limits in budgets.chain([Limits::default()]) {
            match (parse(&runs, limits), parse(&singles, limits)) {
                (Ok(a), Ok(b)) => {
                    let (a, b) = (a.stats(), b.stats());
                    assert_eq!(a.work, b.work, "{shape:?}");
                    assert_eq!(a.native_lexical_calls, b.native_lexical_calls, "{shape:?}");
                    assert_eq!(a.native_lexical_work, b.native_lexical_work, "{shape:?}");
                }
                (Err(a), Err(b)) => assert_eq!(a.message, b.message, "{shape:?}"),
                (a, b) => panic!("{shape:?}: {:?} but {:?}", a.err(), b.err()),
            }
        }
        assert_eq!(parse(&runs, Limits::default()).is_ok(), shape.len() <= 40);
    }
    // An edit inside a run is seen.
    let snapshot = parse("~xxxxxxxx~", Limits::default()).unwrap();
    for (replacement, valid) in [("y", true), ("\n", true), ("~", false)] {
        let edit = TextEdit {
            range: [5, 6],
            replacement: replacement.into(),
        };
        assert_eq!(snapshot.edit(&edit, Limits::default()).is_ok(), valid);
    }
}
