//! Languages built into the program, for files no workspace language claims.
use crate::manifest::{self, Mode};
use crate::registry::{self, LanguageState};
use nitride_core::natives::Natives;
use nitride_prepare::Source;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// A language the program carries the grammars of.
#[derive(Debug)]
pub struct BuiltinLanguage {
    pub name: &'static str,
    /// Its `.nproj` among [`Builtins::files`].
    pub project: &'static str,
    /// The file name suffixes it serves, in place of its project's.
    pub extensions: &'static [&'static str],
}

/// The languages a program builds in. Each is prepared when a document first
/// needs it.
#[derive(Debug)]
pub struct Builtins {
    pub languages: &'static [BuiltinLanguage],
    /// Their project and grammar files: virtual paths, which the projects'
    /// relative paths resolve against, and texts.
    pub files: &'static [(&'static str, &'static str)],
    /// The suffix whose language the client chooses by name, with the
    /// `languageVersion` initialization option, and the default name.
    pub versioned: Option<(&'static str, &'static str)>,
    /// What their outlines list, where a grammar has no `declares` clauses.
    pub outline: &'static [OutlineRule],
}

/// Outline symbols a rule's nodes introduce.
#[derive(Debug)]
pub struct OutlineRule {
    /// The rule, with its module; languages without it ignore the entry.
    pub rule: &'static str,
    /// The field labels that lead from the node to its names. Several names
    /// (`int a, b;`) are symbols of their own.
    pub name: &'static [&'static str],
    /// The LSP `SymbolKind`.
    pub kind: u32,
}

impl Builtins {
    /// The language the `languageVersion` option names, in any case, with `.`
    /// for `_`, and with or without the letters it starts with: `CSharp7_3` is
    /// `7.3` too. `Err` explains an unknown name.
    pub fn version(&self, name: &str) -> Result<&'static str, String> {
        let plain = |name: &str| name.to_lowercase().replace('.', "_");
        let wanted = plain(name);
        let found = self.languages.iter().find(|language| {
            let name = plain(language.name);
            let number = name.trim_start_matches(char::is_alphabetic);
            wanted == name || !number.is_empty() && wanted == number
        });
        if let Some(language) = found {
            return Ok(language.name);
        }
        let names: Vec<_> = self.languages.iter().map(|l| l.name).collect();
        let default = self.versioned.map_or("the default", |(_, name)| name);
        Err(format!(
            "Unknown language version {name}; using {default}. Available: {}.",
            names.join(", ")
        ))
    }

    fn text(&self, path: &Path) -> Option<String> {
        let path = resolved(path);
        self.files
            .iter()
            .find(|(file, _)| Path::new(file) == path)
            .map(|(_, text)| (*text).to_owned())
    }
}

/// Prepares a built-in project outside the server.
impl nitride_prepare::ProjectReader for Builtins {
    fn read(&self, path: &Path) -> std::io::Result<String> {
        self.text(path).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "no such built-in file")
        })
    }
    fn exists(&self, path: &Path) -> bool {
        self.text(path).is_some()
    }
    fn canonical(&self, path: &Path) -> std::io::Result<PathBuf> {
        self.read(path).map(|_| resolved(path))
    }
}

/// `path` with `.` and `..` resolved by name.
fn resolved(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// A program's built-in languages with those prepared so far.
pub(crate) struct Set {
    builtins: &'static Builtins,
    natives: Natives,
    /// The language of the versioned suffix.
    version: Option<&'static str>,
    states: Vec<OnceLock<LanguageState>>,
}

impl Set {
    pub fn new(
        builtins: &'static Builtins,
        natives: Natives,
        version: Option<&'static str>,
    ) -> Self {
        Self {
            builtins,
            natives,
            version: version.or(builtins.versioned.map(|(_, default)| default)),
            states: builtins.languages.iter().map(|_| OnceLock::new()).collect(),
        }
    }

    /// The language for a file called `name` (in lower case), prepared now if
    /// it has not been.
    pub fn for_name(&self, name: &str) -> Option<&LanguageState> {
        let versioned = self
            .builtins
            .versioned
            .is_some_and(|(suffix, _)| name.ends_with(&suffix.to_lowercase()));
        let index = self.builtins.languages.iter().position(|l| {
            if versioned {
                Some(l.name) == self.version
            } else {
                l.extensions
                    .iter()
                    .any(|e| name.ends_with(&e.to_lowercase()))
            }
        })?;
        Some(self.states[index].get_or_init(|| self.prepare(&self.builtins.languages[index])))
    }

    pub fn extensions(&self) -> impl Iterator<Item = &'static str> {
        self.builtins
            .languages
            .iter()
            .flat_map(|l| l.extensions.iter().copied())
    }

    pub fn loaded(&self) -> Vec<&'static str> {
        let languages = self.builtins.languages.iter().zip(&self.states);
        languages
            .filter(|(_, state)| state.get().is_some())
            .map(|(language, _)| language.name)
            .collect()
    }

    /// Prepares on a thread of its own: the document that needs the language
    /// may be abandoned meanwhile, which must not leave it half prepared.
    fn prepare(&self, language: &BuiltinLanguage) -> LanguageState {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("nitride-prepare".into())
                .stack_size(registry::PREPARE_STACK_BYTES)
                .spawn_scoped(scope, || self.prepare_here(language))
                .expect("start a thread")
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }

    fn prepare_here(&self, language: &BuiltinLanguage) -> LanguageState {
        let manifest = Path::new(language.project);
        let open = |path: &Path| self.builtins.text(path);
        let source = Source {
            path: language.project.to_owned(),
            text: open(manifest).unwrap_or_default(),
        };
        let exists = |path: &Path| open(path).is_some();
        match nitride_prepare::read_language_in(&source, &exists, &self.natives) {
            Ok(project) => {
                let mut entry = manifest::entry(project);
                entry.name = language.name.to_owned();
                entry.extensions = language.extensions.iter().map(|e| (*e).into()).collect();
                let mut state = registry::prepare(entry, manifest, None, &open, &self.natives);
                if let Some(loaded) = state.current.as_mut().and_then(std::sync::Arc::get_mut) {
                    loaded.outline = self.builtins.outline;
                }
                state
            }
            Err(errors) => {
                let entry = manifest::Entry {
                    name: language.name.to_owned(),
                    extensions: vec![],
                    grammars: vec![],
                    libraries: vec![],
                    base_projects: vec![],
                    start: String::new(),
                    catalogs: vec![],
                    bindings: vec![],
                    mode: Mode::Syntax,
                    trivia: Default::default(),
                    format_indent: vec![],
                    start_span: None,
                };
                let mut state = LanguageState::new(entry, manifest);
                state.errors = errors;
                state
            }
        }
    }
}
