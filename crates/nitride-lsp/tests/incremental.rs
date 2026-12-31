mod support;
use nitride_lsp::{analysis, document::Document, lines::LineIndex, registry::Registry};
use serde_json::json;
use support::*;

#[test]
fn edit_offsets_reject_surrogate_splits_and_out_of_range_positions() {
    let lines = LineIndex::new("a😀b\r\nx");
    assert_eq!(lines.checked_offset(0, 1), Some(1));
    assert_eq!(lines.checked_offset(0, 2), None);
    assert_eq!(lines.checked_offset(0, 3), Some(5));
    assert_eq!(lines.checked_offset(0, 4), Some(6));
    assert_eq!(lines.checked_offset(0, 5), None);
    assert_eq!(lines.checked_offset(1, 0), Some(8));
    assert_eq!(lines.checked_offset(2, 0), None);
}

#[test]
fn document_changes_are_ordered_transactional_and_versioned() {
    let mut doc = Document {
        text: "a😀b\r\nx".into(),
        version: 1,
    };
    assert!(doc.apply(
        2,
        &json!([
            {"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"text":"é"},
            {"range":{"start":{"line":0,"character":2},"end":{"line":1,"character":1}},"text":"!"}
        ])
    ));
    assert_eq!(doc.text, "aé!");
    assert_eq!(doc.version, 2);
    assert!(!doc.apply(
        3,
        &json!([
            {"text":"😀"},
            {"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}},"text":"bad"}
        ])
    ));
    assert_eq!(doc.text, "aé!");
    assert_eq!(doc.version, 2);
    assert!(!doc.apply(2, &json!([{"text":"stale"}])));
    assert!(doc.apply(4, &json!([{"text":"whole"}])));
    assert_eq!(doc.text, "whole");
}

#[test]
fn incremental_analysis_matches_fresh_checks_and_reuses_untouched_syntax() {
    let dir = scratch("incremental-analysis");
    manifest(
        &dir,
        "nitride.nproj",
        "Portable",
        ".portable",
        &[repo().join("languages/portable/Portable.ngr")],
        "Portable.Program",
        Some(&repo().join("languages/portable/Portable.ncatalog")),
    );
    let mut registry = Registry::default();
    registry.reload(std::slice::from_ref(&dir), &|_| None);
    let path = dir.join("sample.portable");
    let mut source = "1 + 2;\n".repeat(200);
    let mut previous = analysis::analyze(&registry, &path, &source, &|_| None).unwrap();
    assert!(previous.snapshot.is_some());
    for replacement in ["3", "", "4"] {
        let at = source.find("+").unwrap() + 2;
        let end = source[at..].find(';').unwrap() + at;
        source.replace_range(at..end, replacement);
        let next =
            analysis::analyze_incremental(&registry, &path, &source, &|_| None, Some(&previous))
                .unwrap();
        let fresh = analysis::analyze(&registry, &path, &source, &|_| None).unwrap();
        assert_eq!(next.problems, fresh.problems);
        assert_eq!(next.values, fresh.values);
        assert!(next.snapshot.as_ref().unwrap().stats().reused_subtrees > 0);
        assert_eq!(
            next.tree.as_ref().unwrap().nodes.len(),
            fresh.tree.as_ref().unwrap().nodes.len()
        );
        previous = next;
    }
}

#[test]
fn reload_invalidates_cached_language_without_invalidating_old_readers() {
    let dir = scratch("incremental-reload");
    let grammar = dir.join("Test.ngr");
    std::fs::write(&grammar, "syntax module Test { syntax Program = Items:Item*; syntax Item = Value:Number \";\"; token Number = ['0'..'9']+; }").unwrap();
    manifest(
        &dir,
        "nitride.nproj",
        "Test",
        ".test",
        std::slice::from_ref(&grammar),
        "Test.Program",
        None,
    );
    let mut registry = Registry::default();
    registry.reload(std::slice::from_ref(&dir), &|_| None);
    let path = dir.join("sample.test");
    let previous = analysis::analyze(&registry, &path, "1;2;3;", &|_| None).unwrap();
    let old_owner = registry.languages()[0]
        .current
        .as_ref()
        .unwrap()
        .language
        .clone();
    let weak = std::sync::Arc::downgrade(&old_owner);
    drop(old_owner);
    std::fs::write(&grammar, "syntax module Test { syntax Program = Items:Item*; syntax Item = Value:Number \";\"; token Number = ['0'..'9']+; } // reloaded").unwrap();
    registry.reload(&[dir], &|_| None);
    let next =
        analysis::analyze_incremental(&registry, &path, "1;2;4;", &|_| None, Some(&previous))
            .unwrap();
    assert_eq!(next.snapshot.as_ref().unwrap().stats().reused_subtrees, 0);
    assert_eq!(
        previous
            .snapshot
            .as_ref()
            .unwrap()
            .with_tree(|tree| tree.source.to_string())
            .unwrap(),
        "1;2;3;"
    );
    drop(previous);
    assert!(weak.upgrade().is_none());
}

#[test]
fn wire_ranged_changes_update_hints_and_stale_changes_do_not_overwrite_them() {
    let dir = scratch("incremental-wire");
    manifest(
        &dir,
        "nitride.nproj",
        "Portable",
        ".portable",
        &[repo().join("languages/portable/Portable.ngr")],
        "Portable.Program",
        Some(&repo().join("languages/portable/Portable.ncatalog")),
    );
    let path = dir.join("sample.portable");
    let messages = Session::run(
        &dir,
        vec![
            open(&path, "1 + 2;"),
            notification(
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri(&path),"version":2},"contentChanges":[{"range":{"start":{"line":0,"character":4},"end":{"line":0,"character":5}},"text":"3"}]}),
            ),
            change(&path, 1, "broken"),
            request(
                7,
                "textDocument/inlayHint",
                json!({"textDocument":{"uri":uri(&path)},"range":{"start":{"line":0,"character":0},"end":{"line":1,"character":0}}}),
            ),
        ],
    );
    assert_eq!(diagnostics(&messages, &path), json!([]));
    assert!(response(&messages, 7)["result"].to_string().contains("= 4"));
}

#[test]
fn trivia_policy_changes_reload_editor_languages_and_invalidate_snapshots() {
    let dir = scratch("incremental-trivia");
    manifest(
        &dir,
        "nitride.nproj",
        "Json",
        ".json",
        &[repo().join("languages/json/Json.ngr")],
        "Json.Document",
        None,
    );
    let mut registry = Registry::default();
    registry.reload(std::slice::from_ref(&dir), &|_| None);
    let path = dir.join("sample.json");
    let source = "[1, /* comment */ 2]";
    let previous = analysis::analyze(&registry, &path, source, &|_| None).unwrap();
    assert!(previous.problems.is_empty());
    let project = language_file(&dir, "Json");
    let text = std::fs::read_to_string(&project)
        .unwrap()
        .replace("start Json.Document;", "start Json.Document; trivia json;");
    std::fs::write(project, text).unwrap();
    registry.reload(&[dir], &|_| None);
    let next = analysis::analyze_incremental(&registry, &path, source, &|_| None, Some(&previous))
        .unwrap();
    assert!(!next.problems.is_empty());
    assert_eq!(next.snapshot.as_ref().unwrap().stats().reused_subtrees, 0);
}

#[test]
fn calendar_duration_edits_preserve_navigation_and_update_native_hints() {
    let dir = scratch("calendar-incremental");
    manifest(
        &dir,
        "nitride.nproj",
        "Calendar",
        ".calendar",
        &[repo().join("languages/calendar/Calendar.ngr")],
        "Calendar.Program",
        Some(&repo().join("languages/calendar/Calendar.ncatalog")),
    );
    let path = dir.join("sample.calendar");
    let messages = Session::run(
        &dir,
        vec![
            open(&path, "let sprint = 2 weeks; sprint in days;"),
            notification(
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri(&path),"version":2},"contentChanges":[{"range":{"start":{"line":0,"character":13},"end":{"line":0,"character":14}},"text":"3"}]}),
            ),
            request(
                7,
                "textDocument/inlayHint",
                json!({"textDocument":{"uri":uri(&path)},"range":{"start":{"line":0,"character":0},"end":{"line":1,"character":0}}}),
            ),
            request(
                8,
                "textDocument/definition",
                json!({"textDocument":{"uri":uri(&path)},"position":{"line":0,"character":24}}),
            ),
        ],
    );
    assert_eq!(diagnostics(&messages, &path), json!([]));
    assert!(
        response(&messages, 7)["result"]
            .to_string()
            .contains("= 21")
    );
    assert!(
        response(&messages, 8)["result"]
            .to_string()
            .contains("range")
    );
}

#[test]
fn empty_changes_advance_version_and_keep_same_version_updates_stale() {
    let mut document = Document {
        text: "1;".into(),
        version: 1,
    };
    assert!(document.apply(2, &json!([])));
    assert_eq!(document.version, 2);
    assert_eq!(document.text, "1;");
    assert!(!document.apply(2, &json!([{"text":"stale"}])));
}

#[test]
fn background_and_synchronous_protocol_outputs_match() {
    use serde_json::Value;
    use std::time::Duration;
    let dir = scratch("background-protocol-parity");
    manifest(
        &dir,
        "nitride.nproj",
        "Portable",
        ".portable",
        &[repo().join("languages/portable/Portable.ngr")],
        "Portable.Program",
        Some(&repo().join("languages/portable/Portable.ncatalog")),
    );
    let path = dir.join("x.portable");
    for (initial, edited, expected) in [
        ("let x: Scalar=2; x+3;", None, Some("= 5")),
        ("let x: Scalar=;", None, None),
        (
            "let x: Scalar=;",
            Some("let x: Scalar=7; x+3;"),
            Some("= 10"),
        ),
    ] {
        let source = edited.unwrap_or(initial);
        let offset = source.find("x+3").unwrap_or(4);
        let document = json!({"textDocument":{"uri":uri(&path)}});
        let position =
            json!({"textDocument":{"uri":uri(&path)},"position":{"line":0,"character":offset}});
        let span =
            json!({"start":{"line":0,"character":0},"end":{"line":0,"character":source.len()}});
        let mut input = frame(&initialize(1, &dir));
        input.extend(frame(&notification("initialized", json!({}))));
        input.extend(frame(&open(&path, initial)));
        if let Some(edited) = edited {
            input.extend(frame(&change(&path, 2, edited)));
        }
        for (id, method, params) in [
            (2, "textDocument/semanticTokens/full", document.clone()),
            (3, "textDocument/documentSymbol", document.clone()),
            (4, "textDocument/hover", position.clone()),
            (5, "textDocument/definition", position.clone()),
            (
                6,
                "textDocument/inlayHint",
                json!({"textDocument":{"uri":uri(&path)},"range":span}),
            ),
            (
                7,
                "textDocument/formatting",
                json!({"textDocument":{"uri":uri(&path)},"options":{"tabSize":2,"insertSpaces":true}}),
            ),
            (8, "textDocument/foldingRange", document.clone()),
            (
                9,
                "textDocument/selectionRange",
                json!({"textDocument":{"uri":uri(&path)},"positions":[{"line":0,"character":0}]}),
            ),
            (
                10,
                "textDocument/codeAction",
                json!({"textDocument":{"uri":uri(&path)},"range":span,"context":{"diagnostics":[]}}),
            ),
            (11, "textDocument/completion", position.clone()),
            (12, "textDocument/signatureHelp", position),
        ] {
            input.extend(frame(&request(id, method, params)));
        }
        input.extend(frame(&request(9999, "shutdown", Value::Null)));
        input.extend(frame(&notification("exit", Value::Null)));
        let synchronous = Session::raw_with(input.clone(), Duration::ZERO);
        let background = Session::raw_with(input, Duration::from_millis(20));
        for id in 2..=12 {
            assert_eq!(
                response(&background, id),
                response(&synchronous, id),
                "request {id}, source {source}"
            );
        }
        assert_eq!(
            diagnostics(&background, &path),
            diagnostics(&synchronous, &path)
        );
        if let Some(label) = expected {
            assert!(
                response(&background, 6)["result"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|h| h["label"] == label)
            );
            assert_eq!(diagnostics(&background, &path), json!([]));
        } else {
            assert!(
                !diagnostics(&background, &path)
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        }
    }
}

#[track_caller]
fn semantic_workspace(module: &str, profile: &str) -> (Registry, std::path::PathBuf) {
    let dir = scratch(&format!(
        "{profile}-{}",
        std::panic::Location::caller().line()
    ));
    let inputs = repo().join("languages").join(profile);
    manifest(
        &dir,
        "nitride.nproj",
        module,
        &format!(".{profile}"),
        &[inputs.join(format!("{module}.ngr"))],
        &format!("{module}.Program"),
        Some(&inputs.join(format!("{module}.ncatalog"))),
    );
    let mut registry = Registry::default();
    registry.reload(std::slice::from_ref(&dir), &|_| None);
    (registry, dir.join(format!("sample.{profile}")))
}

fn declaration(
    analysis: &analysis::Analysis,
    name: &str,
    occurrence: usize,
) -> nitride_core::DeclarationIdentity {
    analysis
        .snapshot
        .as_ref()
        .unwrap()
        .with_semantic_facts(|facts| {
            let mut found: Vec<_> = facts
                .unwrap()
                .declarations()
                .filter(|decl| {
                    let [start, end] = decl.name_span.map(|n| n as usize);
                    &analysis.lines.text()[start..end] == name
                })
                .cloned()
                .collect();
            found.sort_by_key(|decl| decl.name_span);
            found[occurrence].clone()
        })
}

fn reference(
    analysis: &analysis::Analysis,
    context: &str,
    spelling: &str,
) -> Option<nitride_core::DeclarationId> {
    let text = analysis.lines.text();
    let at = (text.find(context).unwrap() + context.find(spelling).unwrap()) as u32;
    analysis
        .snapshot
        .as_ref()
        .unwrap()
        .with_semantic_facts(|facts| {
            facts
                .unwrap()
                .references()
                .find(|reference| reference.span[0] == at)
                .unwrap()
                .target
        })
}

fn reuse(analysis: &analysis::Analysis) -> nitride_core::SemanticReuse {
    analysis
        .snapshot
        .as_ref()
        .unwrap()
        .with_semantic_facts(|facts| facts.unwrap().reuse())
}

fn check_full_oracle(analysis: &analysis::Analysis) {
    use nitride_core::{Limits, RecoveredAnalysis};
    let snapshot = analysis.snapshot.as_ref().unwrap();
    let observe = |analysis: RecoveredAnalysis<'_>| {
        let program = analysis.program.map(|program| {
            format!(
                "{:?}",
                (
                    program.nodes,
                    program.args,
                    program.statements,
                    program.bindings,
                    program.builtin_bindings,
                    program.origin_spans,
                    program.origin_ranges,
                    program.origin_rewrites,
                    program.text,
                )
            )
        });
        (analysis.diagnostics, program)
    };
    let cold = snapshot
        .with_analyzed(Limits::default(), |_, checked| observe(checked))
        .unwrap();
    let cached = snapshot
        .with_editor_analysis_timed(Limits::default(), |_, checked, _| observe(checked))
        .unwrap();
    assert_eq!(cold, cached);
}

fn semantic_edit(
    registry: &Registry,
    path: &std::path::Path,
    source: &str,
    previous: Option<&analysis::Analysis>,
) -> analysis::Analysis {
    let next = analysis::analyze_incremental(registry, path, source, &|_| None, previous).unwrap();
    let stats = reuse(&next);
    let fresh = analysis::analyze(registry, path, source, &|_| None).unwrap();
    assert_eq!(next.problems, fresh.problems, "{source}");
    assert_eq!(next.values, fresh.values, "{source}");
    assert_eq!(next.index.definitions, fresh.index.definitions, "{source}");
    assert_eq!(next.index.references, fresh.index.references, "{source}");
    assert_eq!(next.index.builtins, fresh.index.builtins, "{source}");
    assert_eq!(next.index.types, fresh.index.types, "{source}");
    check_full_oracle(&next);
    // Inspect the original edit's counters before the full-oracle check asks
    // the same snapshot to compile again.
    assert_eq!(reuse(&next), stats);
    next
}

#[test]
fn semantic_edits_reuse_untouched_bindings_and_recheck_shadowing_and_overloads() {
    let (registry, path) = semantic_workspace("Inference", "inference");
    let original = "rate x=2;\nlet keep=1;\neither(x)+3;\nvalue(keep)+2;\nvalue(later);";
    let initial = semantic_edit(&registry, &path, original, None);
    let rate = declaration(&initial, "x", 0);
    let keep = declaration(&initial, "keep", 0);
    let shifted = format!("// é 😀\n{original}");
    let first = semantic_edit(&registry, &path, &shifted, Some(&initial));
    assert_eq!(declaration(&first, "x", 0).id, rate.id);
    assert_eq!(declaration(&first, "keep", 0).scope, keep.scope);
    assert_ne!(declaration(&first, "keep", 0).name_span, keep.name_span);
    assert_eq!(reuse(&first).reused_bindings, 3);
    assert_eq!(reuse(&first).reused_overloads, 2);

    let shadowed = shifted.replace("either(x)", "let x=10;\neither(x)");
    let second = semantic_edit(&registry, &path, &shadowed, Some(&first));
    let local = declaration(&second, "x", 1);
    assert_ne!(local.id, rate.id);
    assert_eq!(reference(&second, "either(x)", "x"), Some(local.id));
    assert_eq!(reference(&second, "value(keep)", "keep"), Some(keep.id));
    assert_eq!(reuse(&second).computed_bindings, 1);
    assert_eq!(reuse(&second).reused_bindings, 2);

    let changed = shadowed.replace("let x=10", "let x=duration(10)");
    let third = semantic_edit(&registry, &path, &changed, Some(&second));
    assert_eq!(declaration(&third, "x", 1).id, local.id);
    assert_eq!(reuse(&third).reused_bindings, 3);
    assert_eq!(reuse(&third).computed_overloads, 1);
    assert_eq!(reuse(&third).reused_overloads, 1);
    assert!(
        third
            .problems
            .iter()
            .any(|problem| problem.message == "no exact overload")
    );

    let resolved = changed.replace("value(later)", "let later=42;\nvalue(later)");
    let fourth = semantic_edit(&registry, &path, &resolved, Some(&third));
    assert_eq!(
        reference(&fourth, "value(later)", "later"),
        Some(declaration(&fourth, "later", 0).id)
    );
    assert_eq!(reuse(&fourth).computed_bindings, 1);
    let fifth = semantic_edit(&registry, &path, &changed, Some(&fourth));
    assert_eq!(reference(&fifth, "value(later)", "later"), None);
    assert_eq!(reuse(&fifth).computed_bindings, 1);
    assert_eq!(declaration(&initial, "x", 0).id, rate.id);
}

#[test]
fn template_scopes_survive_edits_and_track_local_and_ambiguous_names() {
    let (registry, path) = semantic_workspace("Functions", "functions");
    let original = "def first(x: Scalar)=add(x,1);\ndef second(x: Scalar)=add(x,2);\ncall first(2); call second(3);";
    let initial = semantic_edit(&registry, &path, original, None);
    let template = declaration(&initial, "first", 0);
    let first_parameter = declaration(&initial, "x", 0);
    let second_parameter = declaration(&initial, "x", 1);
    assert_ne!(first_parameter.scope, second_parameter.scope);
    initial
        .snapshot
        .as_ref()
        .unwrap()
        .with_semantic_facts(|facts| {
            assert_eq!(
                facts.unwrap().template_scope(template.id),
                Some(first_parameter.scope)
            );
        });
    let shifted = format!("// shift 😀\n{original}");
    let first = semantic_edit(&registry, &path, &shifted, Some(&initial));
    assert_eq!(reuse(&first).reused_bindings, 4);
    assert_eq!(declaration(&first, "x", 0).id, first_parameter.id);
    assert_eq!(declaration(&first, "x", 1).scope, second_parameter.scope);

    let renamed = shifted.replacen("first(x:", "first(y:", 1);
    let second = semantic_edit(&registry, &path, &renamed, Some(&first));
    assert_eq!(declaration(&second, "first", 0).id, template.id);
    assert_eq!(declaration(&second, "y", 0).scope, first_parameter.scope);
    assert_ne!(declaration(&second, "y", 0).id, first_parameter.id);
    assert_eq!(reference(&second, "add(x,1)", "x"), None);
    assert_eq!(
        reference(&second, "add(x,2)", "x"),
        Some(second_parameter.id)
    );
    assert_eq!(reuse(&second).computed_bindings, 1);

    let ambiguous = renamed.replace("call first", "alias first;\ncall first");
    let third = semantic_edit(&registry, &path, &ambiguous, Some(&second));
    assert_eq!(reference(&third, "call first", "first"), None);
    assert_eq!(reuse(&third).computed_bindings, 1);
}

#[test]
fn editor_binding_cache_rechecks_builtin_shadowing() {
    let (registry, path) = semantic_workspace("Calls", "calls");
    let original = "neg(3); sum(2,3);";
    let initial = semantic_edit(&registry, &path, original, None);
    assert_eq!(initial.index.builtins.len(), 2);

    let source = format!("function neg=2;\n{original}");
    let shadowed = semantic_edit(&registry, &path, &source, Some(&initial));
    assert_eq!(
        reference(&shadowed, "neg(3)", "neg"),
        Some(declaration(&shadowed, "neg", 0).id)
    );
    assert_eq!(shadowed.index.builtins.len(), 1);
    assert_eq!(reuse(&shadowed).computed_bindings, 1);
    assert_eq!(reuse(&shadowed).reused_bindings, 1);

    let restored = semantic_edit(&registry, &path, original, Some(&shadowed));
    assert_eq!(restored.index.builtins.len(), 2);
    assert_eq!(reuse(&restored).computed_bindings, 1);
}

#[test]
fn cancelled_editor_check_does_not_publish_semantic_facts() {
    use nitride_core::{CancellationToken, Limits, TextEdit, with_cancellation};
    let (registry, path) = semantic_workspace("Inference", "inference");
    let first = semantic_edit(&registry, &path, "let x=2; value(x);", None);
    let id = declaration(&first, "x", 0).id;
    let snapshot = first.snapshot.as_ref().unwrap();
    let next = snapshot
        .edit(
            &TextEdit {
                range: [6, 7],
                replacement: "3".into(),
            },
            Limits::default(),
        )
        .unwrap();
    let token = CancellationToken::new();
    let interrupted = with_cancellation(&token, || {
        next.with_editor_analysis_timed(Limits::default(), |_, _, _| token.cancel())
    });
    assert!(interrupted.is_err());
    next.with_semantic_facts(|facts| assert!(facts.is_none()));
    assert_eq!(declaration(&first, "x", 0).id, id);

    next.with_editor_analysis_timed(Limits::default(), |_, _, _| ())
        .unwrap();
    next.with_semantic_facts(|facts| {
        assert_eq!(facts.unwrap().declarations().next().unwrap().id, id)
    });
}

#[test]
fn damaged_edit_sequences_preserve_later_declarations_and_restore_answers() {
    let (registry, path) = semantic_workspace("Portable", "portable");
    let original = "let first : Scalar = 1;\nfirst + 2;\nlet later : Scalar = 3;\nlater * 4;";
    let initial = analysis::analyze(&registry, &path, original, &|_| None).unwrap();
    let mut previous = analysis::analyze(&registry, &path, original, &|_| None).unwrap();
    let missing = original.replacen("first + 2;", "first + 2", 1);
    let truncated = original.replacen("first + 2;", "duration(", 1);
    let pasted = original.replacen("let later", "@@@ ;\nlet later", 1);
    for source in [
        missing.as_str(),
        original,
        truncated.as_str(),
        original,
        pasted.as_str(),
        original,
    ] {
        let next =
            analysis::analyze_incremental(&registry, &path, source, &|_| None, Some(&previous))
                .unwrap();
        let fresh = analysis::analyze(&registry, &path, source, &|_| None).unwrap();
        assert_eq!(next.problems, fresh.problems, "{source}");
        assert_eq!(next.repairs, fresh.repairs, "{source}");
        assert_eq!(next.index.definitions, fresh.index.definitions, "{source}");
        assert_eq!(next.index.references, fresh.index.references, "{source}");
        assert_eq!(next.index.types, fresh.index.types, "{source}");
        assert_eq!(next.values, fresh.values, "{source}");
        assert!(
            next.declarations.iter().any(|d| d.name == "later"),
            "{source}"
        );
        if source == original {
            assert_eq!(next.problems, initial.problems);
            assert_eq!(next.values, initial.values);
            assert_eq!(next.index.references, initial.index.references);
        }
        previous = next;
    }
}
