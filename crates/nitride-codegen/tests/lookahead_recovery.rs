//! Recovery repairs through a positive lookahead that checks the whole
//! construct ahead, as CSNitrogen's C# 12+ class bodies do. One damaged
//! member must not make its class unenterable, cascade through the rest of
//! the file or drop later declarations.
use nitride_codegen::LoadedLanguage;
use nitride_core::*;

fn load(text: &str) -> &'static Language<'static> {
    let prepared = nitride_prepare::prepare_sources(
        &[nitride_prepare::Source {
            path: "test.ngr".into(),
            text: text.into(),
        }],
        "{\"types\":[],\"operations\":[],\"statements\":{}}",
        "L.File",
        "syntax",
    )
    .unwrap();
    // Leaked, so its tables live as long as a snapshot requires.
    let loaded: &'static LoadedLanguage = Box::leak(Box::new(
        LoadedLanguage::load(&prepared.to_string()).unwrap(),
    ));
    loaded.language()
}

/// Classes check their braced body before collecting members; statements at
/// file level can absorb fragments of a class body, as C# 9 top-level
/// statements do.
const GRAMMAR: &str = r#"
syntax module L
{
    token Name = ['a'..'z']+;
    token Number = ['0'..'9']+;
    syntax File = Items:Item*;
    syntax Item = Namespace / Class / Statement;
    syntax Namespace = "namespace" Name:Name "{" Members:Class* "}";
    syntax Class = "class" Name:Name &("{" Member* "}") "{" Members:Member* "}";
    syntax Member = Name:Name "=" Value:Number ";";
    syntax Statement = Value:Number ";";
}
"#;

const DAMAGED: &str = "namespace n {
  class a { x = 1; y = ; z = 3; }
  class b { x = 1; y = 2; }
  class c { x = 1; }
}
";

/// The source text of every node of rule `name`.
fn texts<'s>(
    language: &Language<'_>,
    tree: &SyntaxTree<'_>,
    source: &'s str,
    name: &str,
) -> Vec<&'s str> {
    let mut nodes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| language.rules[n.rule as usize].name == name)
        .collect();
    nodes.sort_by_key(|n| n.span[0]);
    nodes
        .iter()
        .map(|n| &source[n.span[0] as usize..n.span[1] as usize])
        .collect()
}

fn check(language: &Language<'_>, tree: &SyntaxTree<'_>, diagnostics: &[Diagnostic]) {
    let damaged = DAMAGED.find("y = ;").unwrap() as u32..DAMAGED.find(" z = 3").unwrap() as u32 + 1;
    assert!(!diagnostics.is_empty());
    for d in diagnostics {
        assert!(
            damaged.contains(&d.span[0]) && damaged.contains(&d.span[1]),
            "{d:?} outside the damaged member"
        );
    }
    assert_eq!(texts(language, tree, DAMAGED, "L.Namespace").len(), 1);
    let classes = texts(language, tree, DAMAGED, "L.Class");
    assert_eq!(
        classes,
        [
            "class a { x = 1; y = ; z = 3; }",
            "class b { x = 1; y = 2; }",
            "class c { x = 1; }"
        ]
    );
    assert!(texts(language, tree, DAMAGED, "L.Statement").is_empty());
    assert!(texts(language, tree, DAMAGED, "L.Member").contains(&"z = 3;"));
}

#[test]
fn flat_recovery_enters_a_class_whose_body_lookahead_fails() {
    let language = load(GRAMMAR);
    let recovered = parse_recovering(
        language,
        DAMAGED,
        Limits::default(),
        RecoveryOptions::default(),
    );
    check(language, &recovered.tree, &recovered.diagnostics);
}

#[test]
fn shared_recovery_enters_a_class_whose_body_lookahead_fails() {
    let language = load(GRAMMAR);
    let snapshot = parse_snapshot(
        language,
        DAMAGED,
        Limits::default(),
        SnapshotMode::Recovering(RecoveryOptions::default()),
    )
    .unwrap();
    check(
        language,
        &snapshot.materialize().unwrap(),
        snapshot.diagnostics(),
    );
}

#[test]
fn an_absent_construct_is_not_assumed() {
    // With no body at all, the lookahead's construct does not begin, so
    // recovery does not assume it and invents no class.
    let language = load(GRAMMAR);
    let source = "class a x = 1; }\n";
    let recovered = parse_recovering(
        language,
        source,
        Limits::default(),
        RecoveryOptions::default(),
    );
    assert!(!recovered.diagnostics.is_empty());
    assert!(texts(language, &recovered.tree, source, "L.Class").is_empty());
}
