//! The VS Code extension: a small TypeScript client, with the server inside.
use crate::{Content, Description, Files, Options};
use serde_json::{Map, Value, json};

/// Nitride's own extension pins the client library and the build tools.
const PACKAGE: &str = include_str!("../../../editors/vscode/package.json");
const LOCK: &str = include_str!("../../../editors/vscode/package-lock.json");

pub(crate) fn files(description: &Description, options: &Options) -> Result<Files, String> {
    let text = |value: Value| Content::Text(format!("{value:#}\n"));
    let mut files = Files::from(
        [
            (
                "src/extension.ts",
                include_str!("../templates/vscode/src/extension.ts"),
            ),
            (
                "src/server.ts",
                include_str!("../templates/vscode/src/server.ts"),
            ),
            (
                "src/server.test.ts",
                include_str!("../templates/vscode/src/server.test.ts"),
            ),
            (
                "tsconfig.json",
                include_str!("../templates/vscode/tsconfig.json"),
            ),
            (
                ".vscodeignore",
                include_str!("../templates/vscode/vscodeignore"),
            ),
        ]
        .map(|(name, body)| (name.to_owned(), Content::Text(body.to_owned()))),
    );
    let package = package(description, options);
    let mut lock: Value = serde_json::from_str(LOCK).unwrap();
    for key in ["name", "version"] {
        lock[key] = package[key].clone();
    }
    for key in ["name", "version", "license"] {
        lock["packages"][""][key] = package[key].clone();
    }
    files.insert("package-lock.json".into(), text(lock));
    files.insert("package.json".into(), text(package));
    files.insert("src/description.json".into(), text(client(description)));
    for language in &description.languages {
        if language.existing.vscode.is_none() {
            files.insert(
                format!("languages/{}.json", language.id),
                text(configuration(language)),
            );
        }
    }
    files.insert("README.md".into(), Content::Text(readme(description)));
    if let Some((server, platform)) = &options.server {
        let suffix = match platform.starts_with("win32") {
            true => ".exe",
            false => "",
        };
        let name = format!("server/{}{suffix}", description.server.program);
        files.insert(name, Content::Copy(server.clone()));
    }
    Ok(files)
}

fn package(description: &Description, options: &Options) -> Value {
    let pinned: Value = serde_json::from_str(PACKAGE).unwrap();
    let id = &description.id;
    let languages: Vec<Value> = description
        .languages
        .iter()
        .map(|language| match &language.existing.vscode {
            Some(existing) => json!({"id": existing, "extensions": language.extensions}),
            None => json!({
                "id": language.id,
                "aliases": [language.name],
                "extensions": language.extensions,
                "configuration": format!("./languages/{}.json", language.id),
            }),
        })
        .collect();
    // VS Code starts the extension by itself only for languages it configures.
    let existing = description.languages.iter();
    let activation = unique_languages(
        existing.filter_map(|l| l.existing.vscode.as_ref()).chain(
            description
                .server
                .attach_to
                .iter()
                .filter_map(|l| l.vscode.as_ref()),
        ),
    )
    .into_iter()
    .map(|name| format!("onLanguage:{name}"))
    .collect::<Vec<_>>();
    let mut properties = Map::new();
    properties.insert(
        format!("{id}.server.path"),
        json!({
            "type": "string",
            "default": "",
            "description": format!(
                "The server program. Empty starts the one inside the extension, or {} from PATH.",
                description.server.program
            ),
        }),
    );
    if let Some(choice) = &description.settings.language_version {
        properties.insert(
            format!("{id}.languageVersion"),
            json!({
                "type": "string",
                "enum": choice.values,
                "default": choice.default,
                "description": "The language version of files whose name does not choose one.",
            }),
        );
    }
    let mut package = "vsce package --no-dependencies".to_owned();
    if let Some((_, platform)) = &options.server {
        package += &format!(" --target {platform}");
    }
    json!({
        "name": id,
        "displayName": description.name,
        "description": description.description,
        "version": description.version,
        "publisher": description.publisher,
        "license": description.license,
        "repository": {"type": "git", "url": description.repository},
        "categories": ["Programming Languages"],
        "engines": pinned["engines"],
        "main": "./out/extension.js",
        "activationEvents": activation,
        "contributes": {
            "languages": languages,
            "configuration": {"title": description.name, "properties": properties},
        },
        "scripts": {
            "compile": pinned["scripts"]["compile"],
            "test": "esbuild src/server.test.ts --bundle --platform=node --target=node20 --format=cjs --outdir=out/test && node --test out/test/server.test.js",
            "package": package,
        },
        "dependencies": pinned["dependencies"],
        "devDependencies": pinned["devDependencies"],
    })
}

/// What the client code reads.
fn client(description: &Description) -> Value {
    let languages = unique_languages(
        description
            .languages
            .iter()
            .map(|l| l.existing.vscode.as_ref().unwrap_or(&l.id))
            .chain(
                description
                    .server
                    .attach_to
                    .iter()
                    .filter_map(|l| l.vscode.as_ref()),
            ),
    );
    json!({
        "id": description.id,
        "name": description.name,
        "program": description.server.program,
        "arguments": description.server.arguments,
        "languages": languages,
    })
}

fn unique_languages<'a>(names: impl Iterator<Item = &'a String>) -> Vec<&'a String> {
    let mut seen = std::collections::BTreeSet::new();
    names.filter(|name| seen.insert(*name)).collect()
}

fn configuration(language: &crate::Language) -> Value {
    let mut comments = Map::new();
    if let Some(line) = &language.line_comment {
        comments.insert("lineComment".into(), json!(line));
    }
    if let Some(block) = &language.block_comment {
        comments.insert("blockComment".into(), json!(block));
    }
    let pairs = json!([["{", "}"], ["[", "]"], ["(", ")"]]);
    let quoted = json!([["{", "}"], ["[", "]"], ["(", ")"], ["\"", "\""]]);
    json!({
        "comments": comments,
        "brackets": pairs,
        "autoClosingPairs": quoted,
        "surroundingPairs": quoted,
    })
}

fn readme(description: &Description) -> String {
    let (id, program) = (&description.id, &description.server.program);
    let mut installing = format!(
        "The extension starts the program set in `{id}.server.path`, else the one it contains, else `{program}` from PATH.\n"
    );
    if description.settings.language_version.is_some() {
        installing += &format!("`{id}.languageVersion` selects the language version.\n");
    }
    description.readme(&installing)
}
