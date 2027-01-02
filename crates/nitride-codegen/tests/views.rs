use nitride_core::{Limits, ParseOptions};
use nitride_engine_fixture::views::tree::{self, Tree, views::*, words};
use serde_json::{Value, json};

const SAMPLE: &str = include_str!("../../nitride-engine-fixture/views/sample.views");

fn parse(source: &str) -> Tree {
    tree::parse(source, Limits::default(), ParseOptions::default())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
}
/// The one item of `source`, which must be this variant.
macro_rules! item {
    ($tree:expr, $variant:ident) => {
        match $tree.root().items().next() {
            Some(Item::$variant(item)) => item,
            other => panic!("{other:?}"),
        }
    };
}

#[test]
fn required_optional_and_repeated_fields() {
    let tree = parse("let a = 1;");
    let item = item!(tree, Let);
    assert_eq!((item.name().text(), item.name().span()), ("a", [4, 5]));
    assert!(item.visible().is_none());
    assert!(matches!(item.value(), Expr::Num(n) if n.value().text() == "1"));

    let tree = parse("let priv a = 1;");
    assert_eq!(item!(tree, Let).visible().unwrap().text(), "priv");

    for (source, expected) in [("same a;", &["a"][..]), ("same a, b;", &["a", "b"])] {
        let tree = parse(source);
        let values: Vec<_> = item!(tree, Same).value().map(|v| v.text()).collect();
        assert_eq!(values, expected);
    }
    let tree = parse("group a, b [3 c];");
    let group = item!(tree, Group);
    assert_eq!(group.list().count(), 2);
    let entry: Vec<_> = group.entry().collect();
    assert!(matches!(
        entry[..],
        [GroupEntry::Number(n), GroupEntry::Name(c)] if n.text() == "3" && c.text() == "c"
    ));
    let tree = parse("group;");
    assert_eq!(item!(tree, Group).list().count(), 0);
    assert_eq!(item!(tree, Group).entry().count(), 0);
}

#[test]
fn fields_over_rules_and_words() {
    let tree = parse("mixed a none on;");
    let mixed = item!(tree, Mixed);
    assert!(matches!(mixed.either(), MixedEither::Name(n) if n.text() == "a"));
    assert!(mixed.maybe().is_none());
    let tree = parse("mixed 2 b off;");
    let mixed = item!(tree, Mixed);
    assert!(matches!(mixed.either(), MixedEither::Number(_)));
    assert_eq!(mixed.maybe().unwrap().text(), "b");
}

#[test]
fn names_rust_or_the_views_use_get_an_underscore() {
    let tree = parse("option a b c;");
    let option = item!(tree, Option);
    assert_eq!(option.type_().text(), "a");
    assert_eq!(option.text_().text(), "b");
    assert_eq!(option.id_().text(), "c");
    assert_eq!(option.text(), "option a b c;");
}

#[test]
fn a_choice_is_what_was_parsed() {
    let tree = parse("use f();");
    assert!(matches!(item!(tree, Use).target(), Target::Call(c) if c.function().text() == "f"));
    let tree = parse("use a.b;");
    assert!(matches!(
        item!(tree, Use).target(),
        Target::Callable(Callable::Member(m)) if m.base().text() == "a" && m.name().text() == "b"
    ));
    let tree = parse("<k>");
    let pair: words::Pair<'_> = item!(tree, Pair);
    assert_eq!(pair.key().text(), "k");
}

#[test]
fn categories_and_transparent_alternatives() {
    let tree = parse("let a = -(b + <c>) + nil;");
    let Expr::Add(add) = item!(tree, Let).value() else {
        panic!()
    };
    // The word has no element to stand for it.
    assert!(matches!(add.right(), Expr::Plain(p) if p.text() == "nil"));
    let Expr::Negate(negate) = add.left() else {
        panic!()
    };
    let Expr::Paren(paren) = negate.operand() else {
        panic!()
    };
    let Expr::Add(inner) = paren.inner() else {
        panic!()
    };
    assert!(matches!(inner.left(), Expr::Ref(Ref::Name(n)) if n.text() == "b"));
    assert!(matches!(inner.right(), Expr::Pair(p) if p.key().text() == "c"));
}

#[test]
fn casts_from_the_untyped_tree() {
    let tree = parse("use a.b;");
    let syntax = tree.syntax();
    let wrapper = syntax.children(syntax.root)[0].node;
    let inner = syntax.children(wrapper)[0].node;
    let Some(Item::Use(from_wrapper)) = Item::cast(&tree, wrapper) else {
        panic!()
    };
    let Some(Item::Use(from_inner)) = Item::cast(&tree, inner) else {
        panic!()
    };
    assert_eq!((from_wrapper.id(), from_inner.id()), (inner, inner));
    assert!(Use::cast(&tree, inner).is_some());
    assert!(Use::cast(&tree, wrapper).is_none());
    assert!(Let::cast(&tree, inner).is_none());
    assert!(Use::cast(&tree, u32::MAX).is_none());
    // Every choice takes back its own number, through nested choices too.
    let target = from_inner.target();
    let again = Target::cast(&tree, target.id()).unwrap();
    assert!(matches!(again, Target::Callable(Callable::Member(_))));
    assert_eq!(again.id(), target.id());
    assert_eq!(format!("{from_inner:?}"), "Views.Use [0..8]");
}

#[test]
fn empty_and_multibyte_sources() {
    assert_eq!(parse("").root().items().count(), 0);
    let source = "/* ünï */ let é = ü; // ö";
    let tree = parse(source);
    let item = item!(tree, Let);
    assert_eq!(item.name().text(), "é");
    let [start, end] = item.span();
    assert_eq!(&source[start as usize..end as usize], "let é = ü;");
    assert_eq!(item.text(), "let é = ü;");
}

#[test]
fn an_ambiguous_or_invalid_source_is_an_error() {
    let parse = |source| {
        tree::parse(source, Limits::default(), ParseOptions::default())
            .map(|_| ())
            .unwrap_err()
    };
    assert_eq!(parse("let a = tie b;")[0].category, "ambiguity");
    assert_eq!(parse("let a = ;")[0].category, "syntax");
}

/// Reads every field of a few views over the whole sample.
#[test]
fn the_sample_reads_through() {
    let tree = parse(SAMPLE);
    assert!(tree.root().items().count() > 10);
    assert!(!format!("{:?}", tree.root().items()).is_empty());
    let engine = nitride_engine_fixture::engine::tree::parse(
        nitride_engine_fixture::SAMPLE,
        Limits::default(),
        ParseOptions::default(),
    );
    assert!(engine.is_ok(), "{engine:?}");
}

fn language(rules: Value) -> String {
    let rules: Vec<_> = (rules.as_object().unwrap().iter())
        .map(|(name, expr)| json!({"name":name,"lexical":expr["kind"]=="any","expr":expr}))
        .collect();
    json!({"start":"M.Start","rules":rules}).to_string()
}

#[test]
fn clashing_and_unusable_names_are_errors() {
    let word = json!({"kind":"any"});
    let field =
        |name: &str| json!({"kind":"label","label":name,"inner":{"kind":"ref","name":"M.W"}});
    let error = |rules| nitride_codegen::views(&language(rules)).unwrap_err();
    // Two fields that are one method.
    let two = json!({"kind":"sequence","items":[field("Type"), field("type")]});
    let message = error(json!({"M.W":word,"M.Start":two}));
    assert!(
        message.contains("field M.Start.Type and field M.Start.type"),
        "{message}"
    );
    // A field's enum and a rule.
    let either = json!({"kind":"label","label":"End","inner":{"kind":"choice","items":[
        {"kind":"ref","name":"M.W"},{"kind":"ref","name":"M.V"}]}});
    let message = error(json!({"M.W":word,"M.V":word,"M.Start":either,"M.StartEnd":field("A")}));
    assert!(
        message.contains("field M.Start.End") && message.contains("rule M.StartEnd"),
        "{message}"
    );
    // Equal names from two grammar modules in one choice.
    let same = json!({"kind":"choice","items":[
        {"kind":"ref","name":"M.W"},{"kind":"ref","name":"N.W"}]});
    let message = error(json!({"M.W":word,"N.W":word,"M.Start":same}));
    assert!(
        message.contains("M.W") && message.contains("N.W"),
        "{message}"
    );
    // A rule Rust cannot name.
    let message = error(json!({"M.W":word,"M.Self":field("A"),"M.Start":field("A")}));
    assert!(message.contains("rule M.Self"), "{message}");
}

#[test]
fn word_only_and_unlabeled_children_are_documented() {
    let project = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nitride-engine-fixture/views/Views.nproj"
    );
    let data = nitride_prepare::prepare_project(std::path::Path::new(project))
        .unwrap()
        .data
        .to_string();
    let views = nitride_codegen::views(&data).unwrap();
    assert!(views.contains("`State` holds only words"));
    assert!(views.contains("which no method reads: `Words.Name`"));
    assert!(!views.contains("fn state("));
    // The tables never mention views.
    assert!(
        !nitride_codegen::generate(&data)
            .unwrap()
            .contains("mod tree")
    );
}
