//! Host functions from outside Nitride: the Engine language names functions only
//! its fixture crate has.
use nitride_codegen::{LoadedLanguage, generate_in};
use nitride_core::natives::{NativeBoundary, NativeScan, Natives};
use nitride_core::*;
use nitride_prepare::{DiskProjectReader, prepare_project_in};
use std::path::{Path, PathBuf};

const FIXTURE: Natives = nitride_engine_fixture::NATIVES;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nitride-engine-fixture/language")
}
fn prepare(natives: &Natives) -> Result<String, String> {
    prepare_project_in(&folder().join("Engine.nproj"), &DiskProjectReader, natives)
        .map(|prepared| prepared.data.to_string())
        .map_err(|e| e.to_string())
}
fn loaded() -> &'static LoadedLanguage {
    let language = LoadedLanguage::load_in(&prepare(&FIXTURE).unwrap(), &FIXTURE).unwrap();
    Box::leak(Box::new(language))
}
/// Each node's rule, span and child count.
fn shape(tree: &SyntaxTree, language: &Language) -> Vec<(String, [u32; 2], u32)> {
    tree.nodes
        .iter()
        .map(|n| {
            let name = language.rules[n.rule as usize].name.to_owned();
            (name, n.span, n.child_count)
        })
        .collect()
}

#[test]
fn a_generated_parser_calls_the_native_path() {
    let generated = generate_in(&prepare(&FIXTURE).unwrap(), &FIXTURE).unwrap();
    assert!(generated.contains("find:nitride_engine_fixture::natives::find_arrow"));
    assert!(generated.contains("c.scan(nitride_engine_fixture::natives::find_arrow)"));
    assert!(generated.contains("find:nitride_engine_fixture::natives::find_hole_end"));
    assert!(
        generated.contains("TriviaPolicy::Preprocessed(&nitride_engine_fixture::natives::ENGINE)")
    );
}

#[test]
fn the_sample_uses_every_native_function() {
    let language = loaded().language();
    let source = nitride_engine_fixture::SAMPLE;
    let tree = parse(language, source, Limits::default()).unwrap_or_else(|e| panic!("{e:?}"));
    let shape = shape(&tree, language);
    for rule in [
        "Lambda",
        "Interpolated",
        "Index",
        "Await",
        "Query",
        "GenericName",
        "CastExpr",
    ] {
        assert!(
            shape
                .iter()
                .any(|(name, _, _)| name == &format!("Engine.{rule}")),
            "{rule}"
        );
    }
}

#[test]
fn directives_are_masked_and_spans_kept() {
    let language = loaded().language();
    let source = "#if A\ntype A { }\n#endif\ntype B { }\n";
    let at = source.find("type B").unwrap() as u32;
    let types = |symbols| {
        let options = ParseOptions {
            conditional_symbols: symbols,
            ..ParseOptions::default()
        };
        let tree = parse_with_options(language, source, Limits::default(), options).unwrap();
        shape(&tree, language)
            .into_iter()
            .filter(|(name, _, _)| name == "Engine.Type")
            .map(|(_, span, _)| span)
            .collect::<Vec<_>>()
    };
    assert_eq!(types(&[]), [[at, at + 10]]);
    assert_eq!(types(&["A"]), [[6, 16], [at, at + 10]]);
    let open = parse(language, "#if A\n", Limits::default()).unwrap_err();
    assert_eq!((open.category, open.span), ("preprocessing", [0, 5]));
}

#[test]
fn an_unknown_function_lists_what_is_available() {
    let without_scans = Natives {
        scans: &[],
        ..FIXTURE
    };
    let error = prepare(&without_scans).unwrap_err();
    assert!(error.contains("Engine.ngr:"), "{error}");
    assert!(
        error.ends_with(
            "scan finder Engine.Fixture.FindArrow is not provided by this program (available: none)"
        ),
        "{error}"
    );

    let other_scan = Natives {
        scans: &[NativeScan {
            name: "Other.Scan",
            path: "other::scan",
            find: |_, _| None,
        }],
        ..FIXTURE
    };
    let error = prepare(&other_scan).unwrap_err();
    assert!(error.ends_with("(available: Other.Scan)"), "{error}");

    let other_boundary = Natives {
        boundaries: &[NativeBoundary {
            name: "Other.Boundary",
            path: "other::boundary",
            find: |_, _| None,
        }],
        ..FIXTURE
    };
    let error = prepare(&other_boundary).unwrap_err();
    assert!(
        error.ends_with(
            "boundary finder Engine.Fixture.FindHoleEnd is not provided by this program (available: Other.Boundary)"
        ),
        "{error}"
    );

    let without_trivia = Natives {
        trivia: &[],
        ..FIXTURE
    };
    let error = prepare(&without_trivia).unwrap_err();
    assert!(error.contains("Engine.nproj:"), "{error}");
    assert!(
        error.ends_with("unknown trivia policy; expected nitrogen, json"),
        "{error}"
    );
}

#[test]
fn prepared_data_needs_its_functions_when_it_is_loaded() {
    let data = prepare(&FIXTURE).unwrap();
    let error = LoadedLanguage::load_in(&data, &Natives::NONE)
        .err()
        .unwrap();
    assert!(error.contains("Engine.Fixture.Find"), "{error}");
}

#[test]
fn loaded_and_generated_languages_build_the_same_tree() {
    use nitride_engine_fixture::engine;
    let loaded = loaded().language();
    let sample = nitride_engine_fixture::SAMPLE;
    // A damaged copy too: recovery reads past what a strict parse does.
    let damaged = sample.replacen("=> a < b", "=> a <", 1);
    assert_ne!(sample, damaged);
    let modes = [
        (sample, SnapshotMode::Strict(ParseOptions::default())),
        (
            damaged.as_str(),
            SnapshotMode::Recovering(RecoveryOptions::default()),
        ),
    ];
    for (source, mode) in modes {
        let read = parse_snapshot(loaded, source, Limits::default(), mode).unwrap();
        let compiled =
            parse_snapshot_generated(&engine::PARSER, source, Limits::default(), mode).unwrap();
        let expected = shape(&read.materialize().unwrap(), loaded);
        assert_eq!(
            shape(&compiled.materialize().unwrap(), &engine::LANGUAGE),
            expected
        );
        assert_eq!(read.diagnostics(), compiled.diagnostics());
        assert_eq!(read.diagnostics().is_empty(), source == sample);
    }
}

/// Every Pratt point is memoized, including points whose candidates begin
/// differently: alternatives that share a prefix of such points (members that
/// begin with a type name) re-parse it from the memo.
#[test]
fn every_pratt_point_is_memoized() {
    let generated = generate_in(&prepare(&FIXTURE).unwrap(), &FIXTURE).unwrap();
    assert!(generated.contains("memoize:true"));
    assert!(!generated.contains("memoize:false"));
}

#[test]
fn loaded_and_generated_tables_are_equal() {
    assert_eq!(
        format!("{:?}", loaded().language()),
        format!("{:?}", nitride_engine_fixture::engine::LANGUAGE)
    );
}
