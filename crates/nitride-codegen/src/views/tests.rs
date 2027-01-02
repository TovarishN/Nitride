use super::*;
use nitride_core::{Language, Limits, ParseOptions, SyntaxTree, parse_with_options};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Shapes<'v> {
    rules: &'v [Value],
    ids: HashMap<&'v str, usize>,
}
impl<'v> Shapes<'v> {
    fn new(data: &'v Value) -> Self {
        let rules = data["rules"].as_array().unwrap();
        let ids = (rules.iter().enumerate())
            .map(|(i, r)| (r["name"].as_str().unwrap(), i))
            .collect();
        Self { rules, ids }
    }
    /// Whether a node of rule `found` can be where `expected` is referenced.
    fn stands_for(&self, found: usize, expected: usize) -> bool {
        if self.rules[expected]["expr"]["kind"] != "pratt" {
            return found == expected;
        }
        let e = &self.rules[expected]["expr"];
        (e["prefixes"].as_array().unwrap().iter())
            .chain(e["infixes"].as_array().unwrap())
            .any(|alternative| {
                let alternative = self.ids[alternative.as_str().unwrap()];
                found == alternative
                    || self.rules[alternative]["transparent"] == true
                        && shape(&self.rules[alternative]["expr"], &self.ids)
                            .unwrap()
                            .all()
                            .rules
                            .iter()
                            .any(|r| self.stands_for(found, *r))
            })
    }
    /// Checks every node of `tree` against its rule's shape.
    fn check(&self, tree: &SyntaxTree<'_>) -> usize {
        for (id, node) in tree.nodes.iter().enumerate() {
            let rule = &self.rules[node.rule as usize];
            let edges = tree.children(id as u32);
            if rule["lexical"] == true {
                assert!(edges.is_empty(), "{}", rule["name"]);
                continue;
            }
            let shape = shape(&rule["expr"], &self.ids).unwrap();
            for edge in edges {
                let label = tree.label(edge);
                assert!(
                    label.is_empty() || shape.fields.iter().any(|(name, _)| name == label),
                    "{} has an unknown field {label}",
                    rule["name"]
                );
            }
            for (label, nodes) in std::iter::once((&String::new(), &shape.open))
                .chain(shape.fields.iter().map(|f| (&f.0, &f.1)))
            {
                let found: Vec<_> = (edges.iter())
                    .filter(|e| tree.label(e) == label)
                    .map(|e| tree.nodes[e.node as usize].rule as usize)
                    .collect();
                assert!(
                    (nodes.min..=nodes.max).contains(&(found.len() as u32))
                        && found
                            .iter()
                            .all(|f| nodes.rules.iter().any(|r| self.stands_for(*f, *r))),
                    "{}.{label}: found {found:?}, expected {nodes:?}",
                    rule["name"]
                );
            }
        }
        tree.nodes.len()
    }
}

fn parse<'g>(language: &'g Language<'g>, source: &str) -> SyntaxTree<'g> {
    let options = ParseOptions {
        alias_nodes: true,
        ..Default::default()
    };
    parse_with_options(language, source, Limits::default(), options)
        .unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn shapes_fit_every_sample_tree() {
    for (project, sample) in [
        ("languages/json/project.json", "languages/json/sample.json"),
        (
            "languages/inference/project.json",
            "languages/inference/sample.inferred",
        ),
        (
            "languages/functions/project.json",
            "languages/functions/sample.functions",
        ),
        (
            "languages/calls/project.json",
            "languages/calls/sample.calls",
        ),
        (
            "languages/rewrites/project.json",
            "languages/rewrites/sample.rewrites",
        ),
        (
            "languages/power/project.json",
            "languages/power/sample.powercalc",
        ),
        (
            "languages/grammar/project.json",
            "languages/grammar/sample.nitridegrammar",
        ),
        (
            "languages/grammar/project.json",
            "languages/grammar/Grammar.ngr",
        ),
        (
            "languages/grammar/project.json",
            "languages/rewrites/Rewrites.ngr",
        ),
        (
            "languages/catalog/project.json",
            "languages/calendar/Calendar.ncatalog",
        ),
        (
            "languages/project/NitrideProject.nproj",
            "languages/testing/NitrideTests.nproj",
        ),
        (
            "languages/dates/project.json",
            "languages/dates/sample.dates",
        ),
        (
            "languages/calendar/project.json",
            "languages/calendar/sample.calendar",
        ),
        (
            "languages/context/project.json",
            "languages/context/sample.context",
        ),
        (
            "languages/portable/project.json",
            "languages/portable/sample.portable",
        ),
        (
            "languages/composition/project.json",
            "languages/composition/sample.composed",
        ),
        ("languages/xml/project.json", "languages/xml/sample.xml"),
        (
            "languages/namespaces/project.json",
            "languages/namespaces/sample.namespaces",
        ),
    ] {
        let prepared = nitride_prepare::prepare_project(&root().join(project)).unwrap();
        let loaded = crate::LoadedLanguage::load(&prepared.data.to_string()).unwrap();
        let source = std::fs::read_to_string(root().join(sample)).unwrap();
        println!("{sample}");
        assert!(Shapes::new(&prepared.data).check(&parse(loaded.language(), &source)) > 1);
    }
}

#[test]
fn shapes_fit_the_engine_fixtures() {
    use nitride_engine_fixture as fixture;
    let directory = root().join("crates/nitride-engine-fixture");
    for (project, sample, language) in [
        (
            "language/Engine.nproj",
            "language/sample.engine",
            &fixture::engine::LANGUAGE,
        ),
        (
            "lexical/project.json",
            "lexical/sample.lexical",
            &fixture::lexical::LANGUAGE,
        ),
        (
            "views/Views.nproj",
            "views/sample.views",
            &fixture::views::LANGUAGE,
        ),
    ] {
        let prepared = nitride_prepare::prepare_project_in(
            &directory.join(project),
            &nitride_prepare::DiskProjectReader,
            &fixture::NATIVES,
        )
        .unwrap();
        let source = std::fs::read_to_string(directory.join(sample)).unwrap();
        assert!(Shapes::new(&prepared.data).check(&parse(language, &source)) > 1);
    }
}

#[test]
fn counts() {
    let word = serde_json::json!({"kind":"ref","name":"W"});
    let lit = serde_json::json!({"kind":"literal","text":"x"});
    let label =
        |name: &str, inner: &Value| serde_json::json!({"kind":"label","label":name,"inner":inner});
    let seq = |items: &[&Value]| serde_json::json!({"kind":"sequence","items":items});
    let or = |items: &[&Value]| serde_json::json!({"kind":"choice","items":items});
    let opt = |inner: &Value| serde_json::json!({"kind":"repeat","min":0,"max":1,"inner":inner});
    let ids = HashMap::from([("W", 0)]);
    let count = |e: &Value| -> Vec<(String, u32, u32)> {
        let shape = shape(e, &ids).unwrap();
        (shape.fields.into_iter())
            .map(|(name, n)| (name, n.min, n.max))
            .collect()
    };
    let a = label("A", &word);
    let b = label("B", &word);
    assert_eq!(count(&label("A", &lit)), [("A".into(), 0, 0)]);
    assert_eq!(
        count(&label("A", &or(&[&word, &lit]))),
        [("A".into(), 0, 1)]
    );
    assert_eq!(
        count(&seq(&[&a, &opt(&seq(&[&lit, &a]))])),
        [("A".into(), 1, 2)]
    );
    assert_eq!(
        count(&label("A", &opt(&seq(&[&word, &word])))),
        [("A".into(), 0, 2)]
    );
    assert_eq!(
        count(&or(&[&a, &b])),
        [("A".into(), 0, 1), ("B".into(), 0, 1)]
    );
    assert_eq!(count(&or(&[&a, &a])), [("A".into(), 1, 1)]);
    // The outer label wins.
    assert_eq!(count(&label("C", &seq(&[&a, &b]))), [("C".into(), 2, 2)]);
    let many =
        serde_json::json!({"kind":"repeat","min":1,"max":i32::MAX,"inner":seq(&[&a, &a, &a])});
    assert_eq!(count(&many), [("A".into(), 3, u32::MAX)]);
    assert!(shape(&serde_json::json!({"kind":"new"}), &ids).is_err());
}
