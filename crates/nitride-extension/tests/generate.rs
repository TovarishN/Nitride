use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A fresh folder, with a space in its name.
fn folder(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("nitride extension {name} {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn engine() -> Value {
    json!({
        "id": "engine-lang",
        "name": "Engine \"Test\"",
        "version": "1.2.3",
        "publisher": "nitride",
        "description": "The engine's own test language.",
        "repository": "https://example.com/engine",
        "license": "MIT",
        "server": {"program": "engine-server", "arguments": ["lsp"]},
        "languages": [{
            "id": "engine",
            "name": "Engine",
            "extensions": [".engine", ".engine2"],
            "lineComment": "//",
            "existing": {"vscode": "enginelike", "zed": "Engine Like"}
        }],
        "settings": {"languageVersion": {"values": ["One", "Two"], "default": "Two"}},
        "zed": {"grammar": {
            "name": "engine",
            "repository": "https://example.com/tree-sitter-engine",
            "rev": "0123456789abcdef0123456789abcdef01234567",
            "queries": "queries"
        }}
    })
}

/// Writes `description` in `folder` and generates into `folder/out`.
fn generate(folder: &Path, description: &Value, more: &[&str]) -> Result<Vec<PathBuf>, String> {
    let queries = folder.join("queries");
    std::fs::create_dir_all(&queries).unwrap();
    std::fs::write(queries.join("highlights.scm"), "(comment) @comment\n").unwrap();
    let path = folder.join("extension.json");
    std::fs::write(&path, description.to_string()).unwrap();
    let mut args = vec![
        path.display().to_string(),
        "--out".to_owned(),
        folder.join("out").display().to_string(),
    ];
    args.extend(more.iter().map(|a| a.to_string()));
    nitride_extension::run(&args)
}

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.as_ref().display()))
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_owned();
                found.insert(name, std::fs::read(path).unwrap());
            }
        }
    }
    found
}

#[test]
fn attaches_without_registering_the_companion_language() {
    let root = folder("attach");
    let mut description = engine();
    description["server"]["attachTo"] = json!([{"vscode":"ngr", "zed":"Nitride Grammar"}]);
    generate(&root, &description, &[]).unwrap();
    let out = root.join("out");
    let package: Value = serde_json::from_str(&read(out.join("vscode/package.json"))).unwrap();
    assert_eq!(
        package["contributes"]["languages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        package["activationEvents"],
        json!(["onLanguage:enginelike", "onLanguage:ngr"])
    );
    let client: Value =
        serde_json::from_str(&read(out.join("vscode/src/description.json"))).unwrap();
    assert_eq!(client["languages"], json!(["enginelike", "ngr"]));
    let manifest = read(out.join("zed/extension.toml"));
    assert!(manifest.contains("languages = [\"Engine\", \"Engine Like\", \"Nitride Grammar\"]"));
    assert!(manifest.contains("\"Nitride Grammar\" = \"ngr\""));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn writes_both_extensions() {
    let root = folder("both");
    let out = root.join("out");
    let written = generate(&root, &engine(), &[]).unwrap();
    assert_eq!(written, [out.join("vscode"), out.join("zed")]);

    let client = read(out.join("vscode/src/extension.ts"));
    assert!(client.contains("createFileSystemWatcher('**/*')"));
    let package: Value = serde_json::from_str(&read(out.join("vscode/package.json"))).unwrap();
    assert_eq!(package["name"], "engine-lang");
    assert_eq!(package["displayName"], "Engine \"Test\"");
    assert_eq!(package["version"], "1.2.3");
    // The file types join the editor's own language, and so its colours.
    let languages = &package["contributes"]["languages"];
    assert_eq!(languages[0]["id"], "enginelike");
    assert_eq!(languages[0]["extensions"], json!([".engine", ".engine2"]));
    // VS Code starts an extension by itself only for languages it configures.
    assert_eq!(
        package["activationEvents"],
        json!(["onLanguage:enginelike"])
    );
    let settings = &package["contributes"]["configuration"]["properties"];
    let version = &settings["engine-lang.languageVersion"];
    assert_eq!(version["enum"], json!(["One", "Two"]));
    assert_eq!(version["default"], "Two");
    assert_eq!(settings["engine-lang.server.path"]["default"], "");
    let lock: Value = serde_json::from_str(&read(out.join("vscode/package-lock.json"))).unwrap();
    assert_eq!(lock["packages"][""]["name"], "engine-lang");
    assert_eq!(
        lock["packages"][""]["dependencies"],
        package["dependencies"]
    );

    let manifest = read(out.join("zed/extension.toml"));
    for line in [
        "id = \"engine-lang\"",
        "name = \"Engine \\\"Test\\\"\"",
        "languages = [\"Engine\", \"Engine Like\"]",
        "rev = \"0123456789abcdef0123456789abcdef01234567\"",
    ] {
        assert!(manifest.contains(line), "{line} in\n{manifest}");
    }
    let config = read(out.join("zed/languages/engine/config.toml"));
    assert!(
        config.contains("path_suffixes = [\"engine\", \"engine2\"]"),
        "{config}"
    );
    assert!(config.contains("line_comments = [\"// \"]"), "{config}");
    let query = out.join("zed/languages/engine/highlights.scm");
    assert_eq!(read(query), "(comment) @comment\n");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn one_editor_and_a_bundled_server() {
    let root = folder("server");
    let program = root.join("built program");
    std::fs::write(&program, "the server").unwrap();
    let program = program.to_str().unwrap();
    let options = ["--editor", "vscode", "--server", program, "--platform"];
    let written = generate(
        &root,
        &engine(),
        &[&options[..], &["win32-x64"][..]].concat(),
    )
    .unwrap();
    let out = root.join("out/vscode");
    assert_eq!(written, std::slice::from_ref(&out));
    assert!(!root.join("out/zed").exists());
    assert_eq!(read(out.join("server/engine-server.exe")), "the server");
    let package: Value = serde_json::from_str(&read(out.join("package.json"))).unwrap();
    let script = package["scripts"]["package"].as_str().unwrap();
    assert!(script.ends_with("--target win32-x64"), "{script}");

    // Another platform leaves no second server behind.
    generate(
        &root,
        &engine(),
        &[&options[..], &["darwin-arm64"][..]].concat(),
    )
    .unwrap();
    let servers: Vec<_> = files(&out.join("server")).into_keys().collect();
    assert_eq!(servers, [PathBuf::from("engine-server")]);

    let error = generate(&root, &engine(), &options[..4]).unwrap_err();
    assert!(error.contains("--platform"), "{error}");
    let error = generate(&root, &engine(), &["--editor", "vim"]).unwrap_err();
    assert!(error.contains("vim"), "{error}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_unknown_key_is_named() {
    let root = folder("unknown");
    let mut description = engine();
    description["server"]["programme"] = json!("x");
    let error = generate(&root, &description, &[]).unwrap_err();
    assert!(
        error.contains("programme") && error.contains("extension.json"),
        "{error}"
    );
    assert!(!root.join("out").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_value_that_cannot_work_is_named() {
    let root = folder("values");
    for (pointer, value) in [
        ("/id", json!("../up")),
        ("/version", json!("1.2")),
        ("/server/program", json!("bin/server")),
        ("/languages", json!([])),
        ("/languages/0/id", json!("a/b")),
        ("/languages/0/extensions/0", json!("engine")),
        ("/settings/languageVersion/default", json!("Three")),
        ("/zed/grammar/rev", json!("main")),
        ("/zed/grammar/queries", json!("missing")),
    ] {
        let mut description = engine();
        *description.pointer_mut(pointer).unwrap() = value;
        let error = generate(&root, &description, &[]).unwrap_err();
        let key = pointer.split('/').rfind(|p| p.parse::<u8>().is_err());
        assert!(error.contains(key.unwrap()), "{pointer}: {error}");
        assert!(!root.join("out").exists(), "{pointer}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn refuses_a_folder_it_did_not_create() {
    let root = folder("foreign");
    let foreign = root.join("out/zed");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("notes.txt"), "mine").unwrap();
    let error = generate(&root, &engine(), &[]).unwrap_err();
    assert!(error.contains("zed"), "{error}");
    assert_eq!(files(&root.join("out")).len(), 1);

    std::fs::remove_dir_all(&foreign).unwrap();
    generate(&root, &engine(), &[]).unwrap();
    // Its own folder is rewritten; what a build added stays.
    let built = root.join("out/vscode/node_modules");
    std::fs::create_dir_all(&built).unwrap();
    std::fs::write(built.join("kept.js"), "").unwrap();
    generate(&root, &engine(), &[]).unwrap();
    assert!(built.join("kept.js").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_same_input_writes_the_same_bytes() {
    let (first, second) = (folder("same a"), folder("same b"));
    generate(&first, &engine(), &[]).unwrap();
    generate(&second, &engine(), &[]).unwrap();
    generate(&second, &engine(), &[]).unwrap();
    assert_eq!(files(&first.join("out")), files(&second.join("out")));
    std::fs::remove_dir_all(first).unwrap();
    std::fs::remove_dir_all(second).unwrap();
}

#[test]
fn the_guide_shows_a_valid_description() {
    let guide = read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/guides/extensions.md"
    ));
    let example = guide.split("```json\n").nth(1).unwrap();
    let example = example.split("```").next().unwrap();
    let root = folder("guide");
    generate(&root, &serde_json::from_str(example).unwrap(), &[]).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn zed_coalesces_identical_registrations_and_rejects_conflicts() {
    let dir = folder("zed-language-registration");
    let mut description = engine();
    description["server"]["attachTo"] = json!([
        {"vscode": "enginelike", "zed": "Engine Like"},
        {"zed": "Engine"}
    ]);
    generate(&dir, &description, &[]).unwrap();
    let client: Value =
        serde_json::from_str(&read(dir.join("out/vscode/src/description.json"))).unwrap();
    assert_eq!(client["languages"], json!(["enginelike"]));
    let manifest = read(dir.join("out/zed/extension.toml"));
    assert_eq!(manifest.matches("\"Engine Like\" = ").count(), 1);
    assert!(manifest.contains("languages = [\"Engine\", \"Engine Like\"]"));
    description["server"]["attachTo"][0]["vscode"] = json!("another-id");
    let error = generate(&dir, &description, &["--editor", "zed"]).unwrap_err();
    assert!(error.contains("conflicting language IDs"), "{error}");
    assert_eq!(read(dir.join("out/zed/extension.toml")), manifest);
}
