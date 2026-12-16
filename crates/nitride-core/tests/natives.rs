//! Functions a program supplies to grammars: scans, boundaries and
//! preprocessors, found by name in a table the caller passes.
use nitride_core::boundary::{Remembered, Text};
use nitride_core::natives::{NativeBoundary, NativeScan, Natives, Preprocessor};
use nitride_core::preprocess::Preprocessed;
use nitride_core::*;

fn word_end(text: &dyn Text, start: usize) -> Option<usize> {
    let mut at = start;
    while text.get(at).is_some_and(|c| c.is_ascii_lowercase()) {
        at += 1;
    }
    (at > start).then_some(at)
}

/// The offset of the next `}`, which the bounded group must reach.
fn brace(source: &str, start: usize) -> Option<usize> {
    source[start..].find('}').map(|at| start + at)
}

/// Masks every line that starts with `%`.
fn percent(source: &str, _: &[&str]) -> Preprocessed {
    let mut masked = String::new();
    for line in source.split_inclusive('\n') {
        match line.strip_prefix('%') {
            Some(rest) => {
                masked.push(' ');
                masked.extend(rest.chars().map(|c| if c == '\n' { c } else { ' ' }));
            }
            None => masked.push_str(line),
        }
    }
    Preprocessed {
        masked: (masked != source).then_some(masked),
        ..Preprocessed::default()
    }
}

static SCANS: [NativeScan; 1] = [NativeScan {
    name: "Test.Word",
    path: "test::word_end",
    find: word_end,
}];
static BOUNDARIES: [NativeBoundary; 1] = [NativeBoundary {
    name: "Test.Brace",
    path: "test::brace",
    find: brace,
}];
static PERCENT: Preprocessor = Preprocessor {
    name: "percent",
    path: "test::PERCENT",
    run: percent,
};
static OTHER: Preprocessor = Preprocessor {
    name: "other",
    path: "test::OTHER",
    run: percent,
};
const NATIVES: Natives = Natives {
    scans: &SCANS,
    boundaries: &BOUNDARIES,
    trivia: &[&PERCENT, &OTHER],
};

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

fn language(trivia: TriviaPolicy, rules: Vec<Rule<'static>>) -> &'static Language<'static> {
    Box::leak(Box::new(Language {
        trivia,
        profile: Profile::SyntaxOnly,
        rules: Vec::leak(rules),
        start: 0,
        types: &[],
        operations: &[],
        handlers: &[],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "natives",
    }))
}

fn snapshot(
    language: &'static Language<'static>,
    source: &str,
) -> Result<BorrowedParseSnapshot<'static>, Diagnostic> {
    let mode = SnapshotMode::Strict(ParseOptions::default());
    parse_borrowed_snapshot(language, source, Limits::default(), mode)
}

const LETTERS: Expr<'static> = Expr::Repeat {
    inner: &Expr::Class(&[('a', 'z')]),
    min: 1,
    max: u32::MAX,
};

#[test]
fn lookups_find_entries_by_name() {
    assert_eq!(NATIVES.scan("Test.Word").unwrap().path, "test::word_end");
    assert_eq!(NATIVES.boundary("Test.Brace").unwrap().path, "test::brace");
    assert_eq!(NATIVES.trivia("percent").unwrap().name(), "percent");
    assert!(NATIVES.scan("Test.Brace").is_none());
    assert!(NATIVES.boundary("Test.Word").is_none());
    assert_eq!(NATIVES.trivia_names(), "nitrogen, json, percent, other");
}

#[test]
fn none_has_only_the_plain_policies() {
    assert_eq!(
        Natives::NONE.trivia("nitrogen"),
        Some(TriviaPolicy::Nitrogen)
    );
    assert_eq!(Natives::NONE.trivia("json"), Some(TriviaPolicy::Json));
    assert_eq!(Natives::NONE.trivia("percent"), None);
    assert_eq!(Natives::NONE.trivia_names(), "nitrogen, json");
    assert!(Natives::NONE.scan("Test.Word").is_none());
}

#[test]
fn policies_compare_by_name() {
    let percent = NATIVES.trivia("percent").unwrap();
    assert_eq!(percent, NATIVES.trivia("percent").unwrap());
    assert_ne!(percent, NATIVES.trivia("other").unwrap());
    assert_ne!(percent, TriviaPolicy::Nitrogen);
}

#[test]
fn a_preprocessor_masks_text_and_keeps_spans() {
    let language = language(
        NATIVES.trivia("percent").unwrap(),
        vec![
            rule("Root", false, Expr::Ref(1)),
            rule("Name", true, LETTERS),
        ],
    );
    let source = "%skip\nname";
    let tree = parse(language, source, Limits::default()).unwrap();
    assert!(tree.nodes.iter().any(|node| node.span == [6, 10]));
    let before = snapshot(language, source).unwrap();
    let edit = TextEdit {
        range: [0, 0],
        replacement: "%more\n".into(),
    };
    let edited = before.edit(&edit, Limits::default()).unwrap();
    assert!(
        edited
            .materialize()
            .unwrap()
            .nodes
            .iter()
            .any(|node| node.span == [12, 16])
    );
}

#[test]
fn bounded_calls_its_own_function() {
    // `{ letters }`, where the group must end exactly where `brace` says.
    let language = language(
        TriviaPolicy::Nitrogen,
        vec![
            rule(
                "Root",
                false,
                Expr::Lexical(&Expr::Sequence(&[
                    Expr::Literal("{"),
                    Expr::Bounded {
                        boundary: "Not.Registered.Anywhere",
                        find: brace,
                        inner: &Expr::Ref(1),
                    },
                    Expr::Literal("}"),
                ])),
            ),
            rule("Name", true, LETTERS),
        ],
    );
    assert!(parse(language, "{abc}", Limits::default()).is_ok());
    assert!(parse(language, "{abc1}", Limits::default()).is_err());
    assert!(snapshot(language, "{abc}").is_ok());
}

/// Any digit, so nothing but the scans tells the alternatives apart.
const DIGIT: Expr<'static> = Expr::Ref(5);

fn digit(text: &dyn Text, start: usize, scan: Remembered, wanted: char) -> Option<usize> {
    text.remember(scan, start, &|| {
        (text.get(start) == Some(wanted)).then_some((start + 1, 0))
    })
    .map(|(end, _)| end)
}
fn one(text: &dyn Text, start: usize) -> Option<usize> {
    digit(text, start, Remembered::new(0, "one"), '1')
}
fn two(text: &dyn Text, start: usize) -> Option<usize> {
    // The slot `one` has too.
    digit(text, start, Remembered::new(0, "two"), '2')
}
fn three(text: &dyn Text, start: usize) -> Option<usize> {
    digit(
        text,
        start,
        Remembered::new(Remembered::SLOTS as u8, "three"),
        '3',
    )
}
fn four(text: &dyn Text, start: usize) -> Option<usize> {
    digit(text, start, Remembered::new(u8::MAX, "four"), '4')
}

/// A scan never gets another scan's answer, even from a slot both use, and one
/// without a slot runs each time.
#[test]
fn a_slot_never_answers_for_another_scan() {
    const fn test(find: nitride_core::boundary::ScanFinder) -> Expr<'static> {
        Expr::Scan {
            boundary: "Test",
            find,
        }
    }
    const ONE: Expr<'static> = test(one);
    const TWO: Expr<'static> = test(two);
    const THREE: Expr<'static> = test(three);
    const FOUR: Expr<'static> = test(four);
    let language = language(
        TriviaPolicy::Nitrogen,
        vec![
            rule(
                "Root",
                false,
                Expr::Choice(&[Expr::Ref(1), Expr::Ref(2), Expr::Ref(3), Expr::Ref(4)]),
            ),
            rule("One", false, Expr::Sequence(&[ONE, DIGIT])),
            rule("Two", false, Expr::Sequence(&[TWO, DIGIT])),
            rule("Three", false, Expr::Sequence(&[THREE, DIGIT])),
            rule("Four", false, Expr::Sequence(&[FOUR, DIGIT])),
            rule("Digit", true, Expr::Class(&[('0', '9')])),
        ],
    );
    for (source, name) in [("1", "One"), ("2", "Two"), ("3", "Three"), ("4", "Four")] {
        let parsed = snapshot(language, source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        let tree = parsed.materialize().unwrap();
        assert!(
            tree.nodes
                .iter()
                .any(|n| language.rules[n.rule as usize].name == name),
            "{source}"
        );
    }
}
