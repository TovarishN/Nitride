//! The Zed extension: manifests, and a small WebAssembly component that finds
//! the server.
use crate::{Content, Description, Files};
use std::fmt::Write;
use std::path::Path;

/// Nitride's own extension pins the Zed API.
const LOCK: &str = include_str!("../../../editors/zed/Cargo.lock");

pub(crate) fn files(description: &Description, base: &Path) -> Result<Files, String> {
    let mut files = Files::new();
    let mut add = |name: &str, text: String| files.insert(name.to_owned(), Content::Text(text));
    add("extension.toml", manifest(description)?);
    add("Cargo.toml", cargo(description));
    add("Cargo.lock", lock(description));
    add(
        "src/lib.rs",
        include_str!("../templates/zed/lib.rs").to_owned(),
    );
    add("src/description.rs", constants(description));
    add("README.md", readme(description));
    let queries = match &description.zed.grammar {
        Some(grammar) => queries(&base.join(&grammar.queries))?,
        None => Vec::new(),
    };
    for language in &description.languages {
        let folder = format!("languages/{}", language.id);
        add(
            &format!("{folder}/config.toml"),
            config(description, language),
        );
        for (name, text) in &queries {
            add(&format!("{folder}/{name}"), text.clone());
        }
    }
    Ok(files)
}

/// A TOML string. JSON's escapes are TOML's, except that TOML wants DEL escaped.
fn toml(text: &str) -> String {
    serde_json::to_string(text)
        .unwrap()
        .replace('\u{7f}', "\\u007f")
}

fn list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<_> = items.into_iter().map(toml).collect();
    format!("[{}]", items.join(", "))
}

fn manifest(description: &Description) -> Result<String, String> {
    let id = &description.id;
    let mut text = String::new();
    for (key, value) in [
        ("id", id),
        ("name", &description.name),
        ("version", &description.version),
        ("description", &description.description),
        ("repository", &description.repository),
    ] {
        writeln!(text, "{key} = {}", toml(value)).unwrap();
    }
    writeln!(text, "schema_version = 1").unwrap();
    writeln!(text, "authors = {}", list([&*description.publisher])).unwrap();
    let mut registrations: Vec<(&str, Option<&str>)> = Vec::new();
    let mut register = |name, identifier: Option<_>| {
        if let Some((_, previous)) = registrations.iter_mut().find(|(key, _)| *key == name) {
            if let Some(identifier) = identifier {
                if previous.is_some_and(|id| id != identifier) {
                    return Err(format!(
                        "Zed language {name:?} has conflicting language IDs"
                    ));
                }
                *previous = Some(identifier);
            }
        } else {
            registrations.push((name, identifier));
        }
        Ok(())
    };
    for language in &description.languages {
        let identifier = language.existing.vscode.as_deref().unwrap_or(&language.id);
        register(language.name.as_str(), Some(identifier))?;
        if let Some(name) = &language.existing.zed {
            register(name.as_str(), Some(identifier))?;
        }
    }
    for language in &description.server.attach_to {
        if let Some(name) = &language.zed {
            register(name.as_str(), language.vscode.as_deref())?;
        }
    }
    write!(
        text,
        "\n[language_servers.{id}]\nname = {}\nlanguages = {}\n\n[language_servers.{id}.language_ids]\n",
        toml(&description.name),
        list(registrations.iter().map(|(name, _)| *name))
    )
    .unwrap();
    for (name, identifier) in registrations {
        if let Some(identifier) = identifier {
            writeln!(text, "{} = {}", toml(name), toml(identifier)).unwrap();
        }
    }
    if let Some(grammar) = &description.zed.grammar {
        write!(
            text,
            "\n[grammars.{}]\nrepository = {}\nrev = {}\n",
            grammar.name,
            toml(&grammar.repository),
            toml(&grammar.rev)
        )
        .unwrap();
    }
    Ok(text)
}

fn cargo(description: &Description) -> String {
    format!(
        "[package]\nname = {}\nversion = {}\nedition = \"2021\"\nlicense = {}\npublish = false\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nzed_extension_api = \"0.7.0\"\n\n# Zed builds this apart from any workspace around it.\n[workspace]\n",
        toml(&description.id),
        toml(&description.version),
        toml(&description.license)
    )
}

/// Cargo's lock file keeps packages in order of their names.
fn lock(description: &Description) -> String {
    let mut blocks = LOCK.split("[[package]]\n").map(str::trim_end);
    let header = blocks.next().unwrap();
    let mut packages: Vec<String> = blocks
        .map(|block| match block.contains("name = \"nitride-zed\"") {
            true => format!(
                "name = {}\nversion = {}\ndependencies = [\n \"zed_extension_api\",\n]",
                toml(&description.id),
                toml(&description.version)
            ),
            false => block.to_owned(),
        })
        .collect();
    packages.sort_by_key(|block| block.lines().next().unwrap().to_owned());
    let mut text = header.to_owned();
    for package in packages {
        write!(text, "\n\n[[package]]\n{package}").unwrap();
    }
    text + "\n"
}

fn constants(description: &Description) -> String {
    format!(
        "//! Generated from the extension's description.\npub const ID: &str = {:?};\npub const PROGRAM: &str = {:?};\npub const ARGUMENTS: &[&str] = &{:?};\n",
        description.id, description.server.program, description.server.arguments
    )
}

fn config(description: &Description, language: &crate::Language) -> String {
    let mut text = format!("name = {}\n", toml(&language.name));
    if let Some(grammar) = &description.zed.grammar {
        writeln!(text, "grammar = {}", toml(&grammar.name)).unwrap();
    }
    let suffixes = language.extensions.iter().map(|e| &e[1..]);
    writeln!(text, "path_suffixes = {}", list(suffixes)).unwrap();
    if let Some(line) = &language.line_comment {
        writeln!(text, "line_comments = {}", list([&*format!("{line} ")])).unwrap();
    }
    if let Some([start, end]) = &language.block_comment {
        writeln!(text, "block_comment = {}", list([start.as_str(), end])).unwrap();
    }
    text += "brackets = [\n";
    for (start, end, newline) in [("{", "}", true), ("[", "]", true), ("(", ")", true)] {
        writeln!(
            text,
            "  {{ start = {start:?}, end = {end:?}, close = true, newline = {newline} }},"
        )
        .unwrap();
    }
    text + "  { start = \"\\\"\", end = \"\\\"\", close = true, newline = false, not_in = [\"string\", \"comment\"] },\n]\n"
}

/// The `.scm` files of `folder`, by name.
fn queries(folder: &Path) -> Result<Vec<(String, String)>, String> {
    let error = |e: std::io::Error| format!("grammar: queries {}: {e}", folder.display());
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(error)? {
        let path = entry.map_err(error)?.path();
        if path.extension().is_some_and(|e| e == "scm") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            found.push((name, std::fs::read_to_string(&path).map_err(error)?));
        }
    }
    if found.is_empty() {
        return Err(format!(
            "grammar: queries {} has no .scm file",
            folder.display()
        ));
    }
    found.sort();
    Ok(found)
}

fn readme(description: &Description) -> String {
    let (id, program) = (&description.id, &description.server.program);
    let mut installing = format!(
        "In Zed, run `zed: install dev extension` and choose this folder. The extension starts\n`{program}` from PATH, or the program in Zed's settings:\n\n```json\n{{\n  \"lsp\": {{\n    \"{id}\": {{\n      \"binary\": {{ \"path\": \"/path/to/{program}\" }}"
    );
    if let Some(choice) = &description.settings.language_version {
        write!(
            installing,
            ",\n      \"initialization_options\": {{ \"languageVersion\": {} }}",
            toml(&choice.default)
        )
        .unwrap();
    }
    installing += "\n    }\n  }\n}\n```\n";
    description.readme(&installing)
}
