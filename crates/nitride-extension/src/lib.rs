//! Writes VS Code and Zed extensions for a language server, from one JSON
//! description. See `docs/guides/extensions.md`.
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

mod vscode;
mod zed;

pub const USAGE: &str = "usage: nitride extension <description.json> --out <folder> [--editor vscode|zed] [--server <program> --platform <id>]";

/// Lists the files written, so the next run can replace them. A folder without
/// it belongs to someone else.
const MARKER: &str = ".nitride-extension";

/// The platforms a VSIX can be packaged for.
const PLATFORMS: &[&str] = &[
    "win32-x64",
    "win32-arm64",
    "linux-x64",
    "linux-arm64",
    "linux-armhf",
    "alpine-x64",
    "alpine-arm64",
    "darwin-x64",
    "darwin-arm64",
];

/// What `description.json` says.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Description {
    /// The extension's and the server's identifier, and the settings' prefix.
    pub id: String,
    pub name: String,
    pub version: String,
    /// The VS Code publisher, and Zed's author.
    pub publisher: String,
    pub description: String,
    pub repository: String,
    pub license: String,
    /// The licence text to ship, relative to the description.
    pub license_file: Option<String>,
    pub server: Server,
    pub languages: Vec<Language>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub zed: Zed,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Server {
    /// The program's name on PATH, without `.exe`.
    pub program: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    /// Also receive buffers for languages registered by another extension.
    #[serde(default)]
    pub attach_to: Vec<Existing>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Language {
    pub id: String,
    pub name: String,
    /// With the dot.
    pub extensions: Vec<String>,
    pub line_comment: Option<String>,
    pub block_comment: Option<[String; 2]>,
    /// Languages the editors already have for these files.
    #[serde(default)]
    pub existing: Existing,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Existing {
    /// A VS Code language identifier. The file types join it.
    pub vscode: Option<String>,
    /// A Zed language name. The server runs on it too.
    pub zed: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Settings {
    /// Sent to the server as the `languageVersion` initialization option.
    pub language_version: Option<Choice>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Choice {
    pub values: Vec<String>,
    pub default: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Zed {
    pub grammar: Option<Grammar>,
}

/// A pinned Tree-sitter grammar.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Grammar {
    /// The name the parser itself uses, such as `c_sharp`.
    pub name: String,
    pub repository: String,
    /// A full commit hash.
    pub rev: String,
    /// The folder of `.scm` files, relative to the description.
    pub queries: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    VsCode,
    Zed,
}

#[derive(Debug, Default)]
pub struct Options {
    /// One editor, or both.
    pub editor: Option<Editor>,
    /// The server to bundle for VS Code, and its platform.
    pub server: Option<(PathBuf, String)>,
}

/// One generated file.
enum Content {
    Text(String),
    /// Copied with its permissions.
    Copy(PathBuf),
}

type Files = BTreeMap<String, Content>;

impl Description {
    pub fn parse(text: &str) -> Result<Self, String> {
        let description: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        description.check()?;
        Ok(description)
    }

    /// Everything here ends up in file names, manifests or source code.
    fn check(&self) -> Result<(), String> {
        let identifier = |key: &str, text: &str| {
            let starts = text.starts_with(|c: char| c.is_ascii_lowercase());
            let rest = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            match starts && text.chars().all(rest) {
                true => Ok(()),
                false => Err(format!(
                    "{key}: {text:?} must be lower-case letters, digits and hyphens, starting with a letter"
                )),
            }
        };
        identifier("id", &self.id)?;
        let parts: Vec<_> = self.version.split('.').collect();
        if parts.len() != 3 || parts.iter().any(|p| p.parse::<u32>().is_err()) {
            return Err(format!(
                "version: {:?} must be MAJOR.MINOR.PATCH",
                self.version
            ));
        }
        let program = &self.server.program;
        if program.is_empty() || !program.chars().all(file_character) || program.starts_with('.') {
            return Err(format!(
                "program: {program:?} must be a program's name, without a folder"
            ));
        }
        if self.languages.is_empty() {
            return Err("languages: name at least one language".into());
        }
        let mut seen = BTreeSet::new();
        for language in &self.languages {
            identifier("languages: id", &language.id)?;
            if !seen.insert(&language.id) {
                return Err(format!("languages: id {:?} appears twice", language.id));
            }
            if language.extensions.is_empty() {
                return Err(format!("extensions: {:?} has none", language.id));
            }
            for extension in &language.extensions {
                let name = extension.strip_prefix('.').unwrap_or_default();
                if name.is_empty() || !name.chars().all(file_character) {
                    return Err(format!(
                        "extensions: {extension:?} must be a dot followed by the file type"
                    ));
                }
            }
        }
        if let Some(choice) = &self.settings.language_version
            && !choice.values.contains(&choice.default)
        {
            return Err(format!(
                "languageVersion: default {:?} is not one of the values",
                choice.default
            ));
        }
        if let Some(grammar) = &self.zed.grammar {
            let commit = grammar.rev.len() == 40;
            if !commit || !grammar.rev.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!(
                    "grammar: rev {:?} must be a full commit hash",
                    grammar.rev
                ));
            }
            let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
            if grammar.name.is_empty() || !grammar.name.chars().all(name) {
                return Err(format!(
                    "grammar: name {:?} must be letters, digits and underscores",
                    grammar.name
                ));
            }
        }
        Ok(())
    }

    /// The README both extensions start from.
    fn readme(&self, installing: &str) -> String {
        let mut text = format!("# {}\n\n{}\n\n{installing}", self.name, self.description);
        if let Some(choice) = &self.settings.language_version {
            text += &format!(
                "\nLanguage versions: {}. The default is {}.\n",
                choice.values.join(", "),
                choice.default
            );
        }
        text + "\nGenerated by `nitride extension`.\n"
    }
}

fn file_character(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_.+".contains(c)
}

/// Writes the extensions into `out/vscode` and `out/zed` and returns those
/// folders. `base` is where the description's relative paths start.
pub fn generate(
    description: &Description,
    base: &Path,
    out: &Path,
    options: &Options,
) -> Result<Vec<PathBuf>, String> {
    if let Some((_, platform)) = &options.server
        && !PLATFORMS.contains(&platform.as_str())
    {
        return Err(format!(
            "--platform {platform}: expected one of {}",
            PLATFORMS.join(", ")
        ));
    }
    let wanted = |editor| options.editor.is_none_or(|only| only == editor);
    let mut extensions = Vec::new();
    if wanted(Editor::VsCode) {
        extensions.push((out.join("vscode"), vscode::files(description, options)?));
    }
    if wanted(Editor::Zed) {
        extensions.push((out.join("zed"), zed::files(description, base)?));
    }
    // Check everything before writing anything.
    let mut previous = Vec::new();
    for (folder, files) in &mut extensions {
        if let Some(license) = &description.license_file {
            let path = base.join(license);
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("licenseFile: {}: {e}", path.display()))?;
            files.insert("LICENSE".into(), Content::Text(text));
        }
        for content in files.values() {
            if let Content::Copy(from) = content
                && !from.is_file()
            {
                return Err(format!("{}: no such file", from.display()));
            }
        }
        previous.push(written_before(folder)?);
    }
    for ((folder, files), previous) in extensions.iter().zip(previous) {
        write(folder, files, &previous).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    Ok(extensions.into_iter().map(|(folder, _)| folder).collect())
}

/// The files the last run wrote to `folder`.
fn written_before(folder: &Path) -> Result<Vec<String>, String> {
    let Ok(mut entries) = std::fs::read_dir(folder) else {
        return match folder.exists() {
            true => Err(format!("{} is not a folder", folder.display())),
            false => Ok(Vec::new()),
        };
    };
    match std::fs::read_to_string(folder.join(MARKER)) {
        Ok(marker) => Ok(marker.lines().map(str::to_owned).collect()),
        Err(_) if entries.next().is_none() => Ok(Vec::new()),
        Err(_) => Err(format!(
            "{} was not made by this command; choose another --out folder or remove it",
            folder.display()
        )),
    }
}

fn write(folder: &Path, files: &Files, previous: &[String]) -> std::io::Result<()> {
    for name in previous {
        let path = Path::new(name);
        let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
        if inside && !files.contains_key(name) {
            match std::fs::remove_file(folder.join(path)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    std::fs::create_dir_all(folder)?;
    let names: Vec<_> = files.keys().map(String::as_str).collect();
    std::fs::write(folder.join(MARKER), names.join("\n") + "\n")?;
    for (name, content) in files {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap())?;
        match content {
            Content::Text(text) => std::fs::write(path, text)?,
            Content::Copy(from) => {
                std::fs::copy(from, path)?;
            }
        }
    }
    Ok(())
}

/// The command line after `nitride extension`.
pub fn run(args: &[String]) -> Result<Vec<PathBuf>, String> {
    let (mut description, mut out, mut server, mut platform) = (None, None, None, None);
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(value()?)),
            "--server" => server = Some(PathBuf::from(value()?)),
            "--platform" => platform = Some(value()?.clone()),
            "--editor" => {
                options.editor = Some(match value()?.as_str() {
                    "vscode" => Editor::VsCode,
                    "zed" => Editor::Zed,
                    other => return Err(format!("--editor {other}: expected vscode or zed")),
                })
            }
            flag if flag.starts_with('-') => return Err(format!("{flag}: unknown\n{USAGE}")),
            path if description.is_none() => description = Some(PathBuf::from(path)),
            _ => return Err(USAGE.into()),
        }
    }
    options.server = match (server, platform) {
        (Some(server), Some(platform)) => Some((server, platform)),
        (None, None) => None,
        _ => return Err("--server and --platform go together".into()),
    };
    let (Some(path), Some(out)) = (description, out) else {
        return Err(USAGE.into());
    };
    let named = |error: String| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|e| named(e.to_string()))?;
    let description = Description::parse(&text).map_err(named)?;
    let base = path.parent().unwrap_or(Path::new(""));
    generate(&description, base, &out, &options)
}
