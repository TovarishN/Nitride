mod support;
use serde_json::json;
use support::*;

fn setup(name: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let dir = scratch(name);
    let portable = repo().join("languages/portable");
    manifest(
        &dir,
        "nitride.nproj",
        "Portable",
        ".portable",
        &[portable.join("Portable.ngr")],
        "Portable.Program",
        Some(&portable.join("Portable.ncatalog")),
    );
    let first = dir.join("declarations.portable");
    let second = dir.join("main.portable");
    std::fs::write(&first, "let x : Scalar = 6;").unwrap();
    std::fs::write(&second, "x * 7;").unwrap();
    std::fs::write(dir.join("unlisted.portable"), "let x : Scalar = 1;").unwrap();
    std::fs::write(
        dir.join("nitride.program.json"),
        r#"{"files":["declarations.portable","main.portable"]}"#,
    )
    .unwrap();
    (dir, first, second)
}

#[test]
fn ordered_program_uses_unsaved_declarations() {
    let (dir, first, second) = setup("ordered-program");
    let messages = Session::run(
        &dir,
        vec![
            open(&first, "let y : Scalar = 6;"),
            open(&second, "x * 7;"),
            change(&first, 2, "let x : Scalar = 6;"),
        ],
    );
    assert_eq!(diagnostics(&messages, &second), json!([]));
    let observed = all_diagnostics(&messages, &second);
    assert!(
        observed
            .iter()
            .any(|d| d.as_array().is_some_and(|a| !a.is_empty()))
    );
}

#[test]
fn semantic_requests_use_original_file_locations() {
    let (dir, first, second) = setup("program-navigation");
    let source = "/*😀*/ x * 7;";
    let at = |id, method, character| {
        request(
            id,
            method,
            json!({
                "textDocument":{"uri":uri(&second)},
                "position":{"line":0,"character":character}
            }),
        )
    };
    let messages = Session::run(
        &dir,
        vec![
            open(&first, "let x : Scalar = 6;"),
            open(&second, source),
            at(10, "textDocument/definition", 7),
            at(11, "textDocument/hover", 7),
            change(&second, 2, "/*😀*/ x"),
            at(12, "textDocument/completion", 8),
            change(&first, 2, "let y : Scalar = 6;"),
            at(13, "textDocument/definition", 7),
        ],
    );
    assert_eq!(
        response(&messages, 10)["result"],
        json!({
            "uri":uri(&first),"range":{"start":{"line":0,"character":4},"end":{"line":0,"character":5}}
        })
    );
    assert!(
        response(&messages, 11)["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Scalar")
    );
    let items = response(&messages, 12)["result"].as_array().unwrap();
    let x = items
        .iter()
        .find(|item| item["label"] == "x")
        .expect("x completion");
    assert_eq!(
        x["textEdit"]["range"],
        json!({"start":{"line":0,"character":7},"end":{"line":0,"character":8}})
    );
    assert_eq!(response(&messages, 13)["result"], serde_json::Value::Null);
}

#[test]
fn closed_member_changes_and_reordering_invalidate_results() {
    let (dir, first, second) = setup("program-reorder");
    let config = dir.join("nitride.program.json");
    let messages = Session::run(
        &dir,
        vec![
            open(&second, "x * 7;"),
            open(
                &config,
                r#"{"files":["main.portable","declarations.portable"]}"#,
            ),
            change(
                &config,
                2,
                r#"{"files":["declarations.portable","main.portable"]}"#,
            ),
            open(&first, "let y : Scalar = 6;"),
            notification(
                "textDocument/didClose",
                json!({"textDocument":{"uri":uri(&first)}}),
            ),
        ],
    );
    let states = all_diagnostics(&messages, &second);
    assert_eq!(
        states,
        vec![
            json!([]),
            states[1].clone(),
            json!([]),
            states[3].clone(),
            json!([])
        ]
    );
    assert!(!states[1].as_array().unwrap().is_empty());
    assert!(!states[3].as_array().unwrap().is_empty());
}

#[test]
fn invalid_group_reports_configuration_error() {
    let (dir, _, second) = setup("program-invalid");
    let config = dir.join("nitride.program.json");
    let messages = Session::run(
        &dir,
        vec![
            open(&second, "x * 7;"),
            open(&config, r#"{"files":["main.portable","main.portable"]}"#),
        ],
    );
    assert!(
        !diagnostics(&messages, &config)
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        !diagnostics(&messages, &second)
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn invalid_closed_configuration_is_reported() {
    let (dir, _, second) = setup("program-invalid-closed");
    let config = dir.join("nitride.program.json");
    std::fs::write(&config, r#"{"files":["../outside.portable"]}"#).unwrap();
    let messages = Session::run(&dir, vec![open(&second, "x * 7;")]);
    assert!(
        !diagnostics(&messages, &config)
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn references_project_local_utf16_ranges_and_respect_shadowing() {
    let (dir, first, second) = setup("program-references");
    let first_text = "let x : Scalar = 6;\r\nx + 1;";
    let second_text = "/*😀*/ x + x;\r\nlet x : Scalar = 7;\r\nx;";
    let at = |id, method, include| {
        request(
            id,
            method,
            json!({
                "textDocument":{"uri":uri(&second)},
                "position":{"line":0,"character":7},
                "context":{"includeDeclaration":include}
            }),
        )
    };
    let messages = Session::run(
        &dir,
        vec![
            open(&first, first_text),
            open(&second, second_text),
            at(10, "textDocument/references", true),
            at(11, "textDocument/references", false),
            at(12, "textDocument/documentHighlight", true),
        ],
    );
    let range = |line, start| json!({"start":{"line":line,"character":start},"end":{"line":line,"character":start+1}});
    let refs = vec![
        json!({"uri":uri(&first),"range":range(0,4)}),
        json!({"uri":uri(&first),"range":range(1,0)}),
        json!({"uri":uri(&second),"range":range(0,7)}),
        json!({"uri":uri(&second),"range":range(0,11)}),
    ];
    assert_eq!(response(&messages, 10)["result"], json!(refs));
    assert_eq!(response(&messages, 11)["result"], json!(refs[1..]));
    assert_eq!(
        response(&messages, 12)["result"],
        json!([
            {"range":range(0,7),"kind":2}, {"range":range(0,11),"kind":2}
        ])
    );
}

#[test]
fn grouped_rename_checks_all_members_and_binding_identity() {
    let (dir, first, second) = setup("group-rename");
    let at = |id, method, name: &str| {
        request(
            id,
            method,
            json!({
                "textDocument":{"uri":uri(&second)},
                "position":{"line":0,"character":7},
                "newName":name,
            }),
        )
    };
    let messages = Session::run(
        &dir,
        vec![
            open(&first, "let x : Scalar = 6;\r\nlet other : Scalar = 1;"),
            open(&second, "/*😀*/ x * 7;\r\nx + other;"),
            at(10, "textDocument/prepareRename", ""),
            at(11, "textDocument/rename", "total"),
            at(12, "textDocument/rename", "other"),
            at(13, "textDocument/rename", "let"),
            change(&first, 2, "let x : Scalar = 6; /*"),
            at(14, "textDocument/rename", "total"),
        ],
    );
    assert_eq!(response(&messages, 10)["result"]["placeholder"], "x");
    let changes = &response(&messages, 11)["result"]["changes"];
    assert_eq!(changes[uri(&first)].as_array().unwrap().len(), 1);
    let uses = changes[uri(&second)].as_array().unwrap();
    assert_eq!(uses.len(), 2);
    assert!(
        uses.iter()
            .any(|e| e["range"]["start"] == json!({"line":0,"character":7}))
    );
    for id in [12, 13, 14] {
        assert_eq!(
            response(&messages, id)["result"],
            serde_json::Value::Null,
            "{id}"
        );
    }
}

#[test]
fn grouped_value_hints_follow_revision_and_stay_file_local() {
    let (dir, first, second) = setup("group-hints");
    let hints = |id| {
        request(
            id,
            "textDocument/inlayHint",
            json!({
                "textDocument":{"uri":uri(&second)},
                "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":99}}
            }),
        )
    };
    let messages = Session::run(
        &dir,
        vec![
            open(&first, "let x : Scalar = 6;"),
            open(&second, "/*😀*/ x * 7;"),
            hints(10),
            change(&first, 2, "let x : Scalar = 2;"),
            hints(11),
            change(&first, 3, "let y : Scalar = 2;"),
            hints(12),
        ],
    );
    let first_hints = &response(&messages, 10)["result"];
    assert_eq!(first_hints[0]["label"], "= 42");
    assert_eq!(first_hints[0]["position"], json!({"line":0,"character":12}));
    assert_eq!(response(&messages, 11)["result"][0]["label"], "= 14");
    assert_eq!(response(&messages, 12)["result"], json!([]));
}

#[test]
fn grouped_runtime_input_hints_are_never_fabricated() {
    let dir = scratch("runtime-input-hints");
    let controller = repo().join("examples/gravity-controller/language");
    manifest(
        &dir,
        "nitride.nproj",
        "GravityController",
        ".control",
        &[controller.join("Gravity.ngr")],
        "GravityController.Program",
        Some(&controller.join("Gravity.ncatalog")),
    );
    let first = dir.join("config.control");
    let second = dir.join("control.control");
    let config = "let negativeLimit : Torque = negate(limit);";
    let main = "lower(negativeLimit, upper(limit, spring(stiffness, error(target, position))));";
    std::fs::write(&first, config).unwrap();
    std::fs::write(&second, main).unwrap();
    std::fs::write(
        dir.join("nitride.program.json"),
        r#"{"files":["config.control","control.control"]}"#,
    )
    .unwrap();
    let messages = Session::run(
        &dir,
        vec![
            open(&first, config),
            open(&second, main),
            request(
                10,
                "textDocument/inlayHint",
                json!({
                    "textDocument":{"uri":uri(&second)},
                    "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":100}}
                }),
            ),
        ],
    );
    assert_eq!(diagnostics(&messages, &second), json!([]));
    assert_eq!(response(&messages, 10)["result"], json!([]));
}
