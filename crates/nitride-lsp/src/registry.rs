//! Workspace languages, prepared at runtime from their grammars and reloaded
//! when a grammar, catalog or manifest changes.
use crate::manifest::{self, Entry, ManifestError, Mode};
use crate::roles::Role;
use crate::{Builtins, builtin};
use nitride_codegen::LoadedLanguage;
use nitride_core::natives::Natives;
use nitride_prepare::{PrepareError, Prepared, Source};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Loaded {
    pub language: Arc<LoadedLanguage>,
    pub prepared: Prepared,
    /// Each binding to a WebAssembly component, from the language's `.nbind`
    /// files (prepared data's form), with the component's path.
    pub components: Vec<(serde_json::Value, PathBuf)>,
    /// Each (rule, literal)'s palette role.
    pub roles: Arc<HashMap<(u16, String), Role>>,
    /// A built-in language's outline, see [`crate::Builtins::outline`].
    pub outline: &'static [crate::OutlineRule],
    pub documentation: HashMap<String, String>,
}

#[derive(Clone)]
pub struct LanguageState {
    pub entry: Entry,
    pub manifest: PathBuf,
    /// The last language that prepared, kept while a later edit is broken.
    pub current: Option<Arc<Loaded>>,
    /// Why the latest inputs did not prepare (empty when `current` is theirs).
    pub errors: Vec<PrepareError>,
    pub warnings: Vec<PrepareError>,
    /// Declared by a signed grammar (`manifest` is that file), not a manifest.
    pub signed: bool,
    inputs: u64,
}

impl LanguageState {
    /// A language that has not been prepared.
    pub(crate) fn new(entry: Entry, manifest: &Path) -> Self {
        Self {
            entry,
            manifest: manifest.to_owned(),
            current: None,
            errors: vec![],
            warnings: vec![],
            signed: false,
            inputs: 0,
        }
    }
}

#[derive(Clone)]
pub struct ManifestState {
    pub path: PathBuf,
    pub errors: Vec<ManifestError>,
}

#[derive(Clone)]
pub struct Registry {
    natives: Natives,
    pub(crate) workspace_manifest: Option<PathBuf>,
    pub(crate) program_cache: Arc<std::sync::Mutex<Option<Arc<crate::program::ProgramData>>>>,
    /// Shared by copies, so a language one of them prepares serves all.
    builtins: Option<Arc<builtin::Set>>,
    pub(crate) value_evaluator: Option<crate::ValueEvaluator>,
    languages: Vec<LanguageState>,
    manifests: Vec<ManifestState>,
    /// The language files each `nitride.nproj` last included, kept while it
    /// does not parse.
    included: HashMap<PathBuf, Vec<PathBuf>>,
    /// Declared files survive missing inputs and mid-edit project syntax,
    /// independently of whether a language has successfully resolved.
    input_references: HashMap<PathBuf, Vec<PathBuf>>,
}

impl Default for Registry {
    /// No languages, and none built in.
    fn default() -> Self {
        Self::new(nitride_core::natives::Natives::NONE, None, None)
    }
}

impl Registry {
    /// No workspace languages yet. Grammars may name the functions of
    /// `natives`; `version` is the built-in language of the versioned suffix,
    /// by default the one `builtins` names.
    pub fn new(
        natives: Natives,
        builtins: Option<&'static Builtins>,
        version: Option<&'static str>,
    ) -> Self {
        Self {
            natives,
            builtins: builtins.map(|b| Arc::new(builtin::Set::new(b, natives, version))),
            value_evaluator: None,
            languages: vec![],
            workspace_manifest: None,
            program_cache: Default::default(),
            manifests: vec![],
            included: HashMap::new(),
            input_references: HashMap::new(),
        }
    }

    pub(crate) fn natives(&self) -> &Natives {
        &self.natives
    }

    /// The built-in languages prepared so far.
    pub fn loaded_builtins(&self) -> Vec<&'static str> {
        self.builtins.as_ref().map_or_else(Vec::new, |b| b.loaded())
    }

    /// Every suffix a workspace or built-in language claims.
    pub(crate) fn extensions(&self) -> Vec<&str> {
        let workspace = self.languages.iter().flat_map(|l| &l.entry.extensions);
        let mut found: Vec<&str> = workspace.map(String::as_str).collect();
        if let Some(builtins) = &self.builtins {
            for extension in builtins.extensions() {
                found.push(extension);
            }
        }
        found
    }

    pub fn languages(&self) -> &[LanguageState] {
        &self.languages
    }

    pub fn manifests(&self) -> &[ManifestState] {
        &self.manifests
    }

    /// Re-reads every folder's manifest and re-prepares languages whose
    /// inputs changed. `open` supplies editor buffers, which win over disk.
    /// Returns whether any language or manifest result changed.
    pub fn reload(&mut self, folders: &[PathBuf], open: &dyn Fn(&Path) -> Option<String>) -> bool {
        self.reload_with(folders, open, &[])
    }

    /// As `reload`, also finding signed grammars among the open documents
    /// `open_paths` (which may not be on disk yet).
    pub fn reload_with(
        &mut self,
        folders: &[PathBuf],
        open: &dyn Fn(&Path) -> Option<String>,
        open_paths: &[PathBuf],
    ) -> bool {
        let before = self.fingerprint();
        let mut previous = std::mem::take(&mut self.languages);
        self.manifests.clear();
        let mut jobs = Vec::new();
        let mut included = HashMap::new();
        let manifests: Vec<_> = match &self.workspace_manifest {
            Some(path) => vec![manifest::read_explicit(path, open, &self.natives)],
            None => folders
                .iter()
                .map(|folder| manifest::read(folder, open, &self.natives))
                .collect(),
        };
        for manifests in manifests {
            if let Some((workspace, parsed)) = manifests.first()
                && workspace.extension().is_some_and(|ext| ext == "nproj")
            {
                let files = match parsed {
                    // An unreadable workspace keeps the languages it included.
                    Err(_) => self.included.remove(workspace).unwrap_or_default(),
                    Ok(_) => manifests[1..].iter().map(|(p, _)| p.clone()).collect(),
                };
                if parsed.is_err() {
                    let (kept, rest) = std::mem::take(&mut previous)
                        .into_iter()
                        .partition(|l: &LanguageState| files.contains(&l.manifest));
                    previous = rest;
                    self.languages.extend(kept);
                }
                included.insert(workspace.clone(), files);
            }
            for (path, entries) in manifests {
                self.load(&path, entries, &mut previous, open, &mut jobs);
            }
        }
        self.included = included;
        for path in discover(folders, open, open_paths) {
            self.load_signed(&path, &mut previous, open, &mut jobs);
        }
        self.finish(jobs);
        self.refresh_input_references(open);
        before != self.fingerprint()
    }

    /// Prepares the languages whose inputs changed, in parallel, and reports
    /// each one's project errors where its entry is.
    fn finish(&mut self, jobs: Vec<Job>) {
        let (reports, inputs): (Vec<_>, Vec<_>) = jobs
            .into_iter()
            .map(|job| ((job.language, job.report), job.inputs))
            .unzip();
        let states = parallel(inputs, Inputs::prepare);
        for ((language, report), state) in reports.into_iter().zip(states) {
            let mut state = state;
            match report {
                Report::Manifest(manifest) => {
                    let errors = &mut self.manifests[manifest].errors;
                    for error in state.errors.iter().filter(|e| e.project) {
                        // A `.nproj` points at its start rule; JSON manifests at their start.
                        let span = state
                            .entry
                            .start_span
                            .filter(|_| error.message.contains("start rule"))
                            .unwrap_or([0, 0]);
                        errors.push(ManifestError {
                            span,
                            message: format!("{}: {}", state.entry.name, error.message),
                        });
                    }
                }
                // There is no manifest to show project errors (start rule,
                // catalog): they belong to the declaration.
                Report::Declaration { text, span } => {
                    state.signed = true;
                    for error in &mut state.errors {
                        if error.project {
                            *error = located(&state.manifest, &text, span, error.message.clone());
                        }
                    }
                }
            }
            self.languages[language] = state;
        }
    }

    fn refresh_input_references(&mut self, open: &dyn Fn(&Path) -> Option<String>) {
        let mut previous = std::mem::take(&mut self.input_references);
        let paths: std::collections::BTreeSet<_> = self
            .manifests
            .iter()
            .map(|m| m.path.clone())
            .chain(self.included.values().flatten().cloned())
            .chain(
                self.languages
                    .iter()
                    .flat_map(|l| l.entry.base_projects.iter().cloned()),
            )
            .collect();
        for path in paths {
            if !path.extension().is_some_and(|ext| ext == "nproj") {
                continue;
            }
            let references = read(&path, open)
                .ok()
                .and_then(|text| {
                    nitride_prepare::project_references(&Source {
                        path: path.to_string_lossy().into_owned(),
                        text,
                    })
                    .ok()
                })
                .map(|references| {
                    references
                        .into_iter()
                        .filter(|r| matches!(r.kind, "extends" | "grammar" | "catalog" | "binding"))
                        .filter_map(|r| r.target)
                        .collect()
                });
            if let Some(references) = references.or_else(|| previous.remove(&path)) {
                self.input_references.insert(path, references);
            }
        }
    }

    /// The language a signed grammar declares, if it declares one.
    fn load_signed(
        &mut self,
        path: &Path,
        previous: &mut Vec<LanguageState>,
        open: &dyn Fn(&Path) -> Option<String>,
        jobs: &mut Vec<Job>,
    ) {
        let old = previous
            .iter()
            .position(|l| l.signed && l.manifest == path)
            .map(|i| previous.swap_remove(i));
        let Ok(text) = read(path, open) else { return };
        let masked = crate::signed::read(&text).masked;
        let source = Source {
            path: path.to_string_lossy().into_owned(),
            text: masked,
        };
        let declaration = match nitride_prepare::language_declaration(&source) {
            Ok(Some(declaration)) => declaration,
            Ok(None) => return, // A signed grammar that declares no language.
            Err(_) => {
                // Unparsable mid-edit: keep the language it declared.
                self.languages.extend(old);
                return;
            }
        };
        let folder = path.parent().unwrap_or(Path::new(""));
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let sidecar = folder.join(format!("{stem}.ncatalog"));
        let catalogs: Vec<_> = sidecar.exists().then_some(sidecar).into_iter().collect();
        let entry = Entry {
            libraries: vec![],
            base_projects: vec![],
            trivia: nitride_core::TriviaPolicy::Nitrogen,
            format_indent: vec![],
            name: declaration.name.clone(),
            extensions: declaration.extensions.clone(),
            grammars: std::iter::once(path.to_owned())
                .chain(declaration.grammars.iter().map(|g| folder.join(g)))
                .collect(),
            start: declaration.start.clone().unwrap_or_default(),
            mode: if catalogs.is_empty() {
                Mode::Syntax
            } else {
                Mode::Typed
            },
            catalogs,
            bindings: vec![],
            start_span: None,
        };
        if declaration.start.is_none() {
            let message = format!("signed language {} needs a start rule", entry.name);
            self.languages.push(LanguageState {
                current: old.and_then(|o| o.current),
                errors: vec![located(path, &source.text, declaration.name_span, message)],
                signed: true,
                ..LanguageState::new(entry, path)
            });
            return;
        }
        jobs.push(Job {
            language: self.languages.len(),
            report: Report::Declaration {
                text: source.text,
                span: declaration.name_span,
            },
            inputs: read_inputs(entry.clone(), path, old, open, &self.natives),
        });
        self.languages.push(LanguageState::new(entry, path));
    }

    /// Signed languages declared with `name`.
    pub fn signed(&self, name: &str) -> Vec<&LanguageState> {
        self.languages
            .iter()
            .filter(|l| l.signed && l.entry.name == name)
            .collect()
    }

    /// The language a signed grammar file declares.
    pub fn signed_at(&self, path: &Path) -> Option<&LanguageState> {
        self.languages
            .iter()
            .find(|l| l.signed && same_file(&l.manifest, path))
    }

    /// What analyses depend on: each language's identity, extensions, loaded
    /// tables and problems, and each manifest's problems.
    fn fingerprint(&self) -> Vec<String> {
        let languages = self.languages.iter().map(|l| {
            let loaded = l.current.as_ref().map_or(0, |c| Arc::as_ptr(c) as usize);
            let errors: Vec<_> = l.errors.iter().map(|e| e.to_string()).collect();
            let warnings: Vec<_> = l.warnings.iter().map(|w| w.to_string()).collect();
            format!(
                "{}|{}|{:?}|{loaded}|{errors:?}|{warnings:?}",
                l.manifest.display(),
                l.entry.name,
                l.entry.extensions
            )
        });
        let manifests = self
            .manifests
            .iter()
            .map(|m| format!("{}|{:?}", m.path.display(), m.errors));
        languages.chain(manifests).collect()
    }

    fn load(
        &mut self,
        path: &Path,
        parsed: manifest::Parsed,
        previous: &mut Vec<LanguageState>,
        open: &dyn Fn(&Path) -> Option<String>,
        jobs: &mut Vec<Job>,
    ) {
        let (entries, errors) = match parsed {
            Ok(parsed) => parsed,
            Err(error) => {
                // An unreadable manifest (often mid-edit) keeps its languages.
                let (kept, rest) = std::mem::take(previous)
                    .into_iter()
                    .partition(|l: &LanguageState| l.manifest == path);
                *previous = rest;
                self.languages.extend(kept);
                self.manifests.push(ManifestState {
                    path: path.to_owned(),
                    errors: error,
                });
                return;
            }
        };
        for entry in entries {
            let old = previous
                .iter()
                .position(|l| l.manifest == path && l.entry.name == entry.name)
                .map(|i| previous.swap_remove(i));
            jobs.push(Job {
                language: self.languages.len(),
                report: Report::Manifest(self.manifests.len()),
                inputs: read_inputs(entry.clone(), path, old, open, &self.natives),
            });
            self.languages.push(LanguageState::new(entry, path));
        }
        self.manifests.push(ManifestState {
            path: path.to_owned(),
            errors,
        });
    }

    /// The language of the file at `path`: the first workspace language whose
    /// extensions match, else a built-in one, which this may have to prepare.
    pub fn for_path(&self, path: &Path) -> Option<&LanguageState> {
        self.workspace_language(path).or_else(|| {
            let name = path.file_name()?.to_string_lossy().to_lowercase();
            self.builtins.as_ref()?.for_name(&name)
        })
    }

    /// Whether a built-in language serves the file at `path`.
    pub fn is_builtin(&self, path: &Path) -> bool {
        let Some(name) = path.file_name() else {
            return false;
        };
        let name = name.to_string_lossy().to_lowercase();
        self.workspace_language(path).is_none()
            && self.builtins.as_ref().is_some_and(|builtins| {
                builtins
                    .extensions()
                    .any(|e| name.ends_with(&e.to_lowercase()))
            })
    }

    /// The first workspace language whose extensions match `path`.
    pub fn workspace_language(&self, path: &Path) -> Option<&LanguageState> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        self.languages.iter().find(|l| {
            l.entry
                .extensions
                .iter()
                .any(|e| name.ends_with(&e.to_lowercase()))
        })
    }

    /// Whether extension-based program analysis may differ after a reload.
    /// Built-ins are immutable across reloads and need not be prepared here.
    pub(crate) fn program_changed(&self, before: &Self, path: &Path) -> bool {
        match (
            before.workspace_language(path),
            self.workspace_language(path),
        ) {
            (None, None) => false,
            (Some(old), Some(new)) => {
                let changed = match (&old.current, &new.current) {
                    (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
                    (None, None) => old.entry.name != new.entry.name,
                    _ => true,
                };
                changed
                    || old
                        .errors
                        .iter()
                        .map(ToString::to_string)
                        .ne(new.errors.iter().map(ToString::to_string))
            }
            _ => true,
        }
    }

    /// The grammar and catalog files navigation from `path` spans: every
    /// grammar and catalog of the languages that use it, else the file alone.
    pub fn grammar_set(&self, path: &Path) -> Vec<PathBuf> {
        let mut set: Vec<PathBuf> = Vec::new();
        for language in self.using_grammar(path).chain(self.using_catalog(path)) {
            for file in language
                .entry
                .grammars
                .iter()
                .chain(&language.entry.catalogs)
            {
                if !set.iter().any(|g| same_file(g, file)) {
                    set.push(file.clone());
                }
            }
        }
        if set.is_empty() {
            set.push(path.to_owned());
        }
        set
    }

    /// An ambiguous physical input has no selected library context for edits/navigation.
    pub fn libraries_at(&self, path: &Path) -> Vec<nitride_prepare::ResolvedLibrary> {
        let mut users = self.using_grammar(path).chain(self.using_catalog(path));
        let Some(first) = users.next() else {
            return Vec::new();
        };
        let identity = |l: &LanguageState| {
            l.entry
                .libraries
                .iter()
                .map(|r| (r.name.clone(), r.version.clone()))
                .collect::<Vec<_>>()
        };
        if users.any(|other| identity(other) != identity(first)) {
            return Vec::new();
        }
        let source = Source {
            path: first.manifest.display().to_string(),
            text: std::fs::read_to_string(&first.manifest).unwrap_or_default(),
        };
        let references = first
            .entry
            .libraries
            .iter()
            .map(|r| nitride_prepare::LibraryReference {
                span: [0, 0],
                name_span: [0, 0],
                version_span: [0, 0],
                ..r.clone()
            })
            .collect::<Vec<_>>();
        nitride_prepare::resolve_libraries(&source, &references).unwrap_or_default()
    }

    /// Languages whose grammars include `path`.
    pub fn using_grammar<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a LanguageState> {
        self.languages
            .iter()
            .filter(move |l| l.entry.grammars.iter().any(|g| same_file(g, path)))
    }
}

impl Registry {
    /// Languages whose bindings include `path`.
    pub fn using_binding<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a LanguageState> {
        self.languages
            .iter()
            .filter(move |l| l.entry.bindings.iter().any(|b| same_file(b, path)))
    }

    /// Languages whose catalogs include `path`.
    pub fn using_catalog<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a LanguageState> {
        self.languages
            .iter()
            .filter(move |l| l.entry.catalogs.iter().any(|c| same_file(c, path)))
    }
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

/// A preparation error at `span` of a file whose text is `text`.
fn located(path: &Path, text: &str, span: [usize; 2], message: String) -> PrepareError {
    let prefix = &text[..span[0].min(text.len())];
    PrepareError {
        path: path.to_string_lossy().into_owned(),
        span,
        line: prefix.matches('\n').count() + 1,
        column: prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1,
        message,
        project: false,
        code: None,
    }
}

/// Directories the signed-grammar scan never enters.
const SKIPPED: [&str; 6] = ["bin", "obj", "node_modules", "target", "artifacts", "dist"];
/// Files the scan looks at, at most.
const MAX_SCANNED: usize = 20_000;
/// Directories the scan lists, at most.
const MAX_DIRECTORIES: usize = 5_000;
/// Larger files are not grammars.
const MAX_GRAMMAR_BYTES: u64 = 1024 * 1024;
/// A signature lies in the leading trivia: the start of a file is enough to find one.
const HEAD_BYTES: usize = 4096;

pub(crate) fn workspace_file(folders: &[PathBuf], path: &Path) -> bool {
    folders.iter().any(|folder| {
        path.strip_prefix(folder).is_ok_and(|relative| {
            relative.parent().is_some_and(|parent| {
                let mut directory = folder.clone();
                parent.iter().all(|name| {
                    directory.push(name);
                    !skip_directory(name) && !directory.join(".git").exists()
                })
            })
        })
    })
}

fn skip_directory(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.') || SKIPPED.contains(&name.as_ref())
}

pub(crate) fn visit_workspace_files(folders: &[PathBuf], mut visit: impl FnMut(std::fs::DirEntry)) {
    let mut pending: Vec<PathBuf> = folders.to_vec();
    let mut listed = 0;
    while let Some(directory) = pending.pop() {
        listed += 1;
        if listed > MAX_DIRECTORIES {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !skip_directory(&name) && !entry.path().join(".git").exists() {
                    pending.push(entry.path());
                }
                continue;
            }
            if kind.is_file() {
                visit(entry);
            }
        }
    }
}

/// Signed grammars (files whose header has a grammar signature) in the
/// workspace folders, plus open documents that are.
pub fn discover(
    folders: &[PathBuf],
    open: &dyn Fn(&Path) -> Option<String>,
    open_paths: &[PathBuf],
) -> Vec<PathBuf> {
    let signed = |text: &str| crate::signed::declares_grammar(text);
    let mut found: Vec<PathBuf> = Vec::new();
    let mut scanned = 0;
    visit_workspace_files(folders, |entry| {
        if scanned >= MAX_SCANNED {
            return;
        }
        scanned += 1;
        if entry
            .metadata()
            .map_or(true, |m| m.len() > MAX_GRAMMAR_BYTES)
        {
            return;
        }
        let path = entry.path();
        let head = match open(&path) {
            Some(text) => text,
            None => {
                use std::io::Read;
                let mut head = Vec::with_capacity(HEAD_BYTES);
                let read = std::fs::File::open(&path)
                    .and_then(|f| f.take(HEAD_BYTES as u64).read_to_end(&mut head));
                if read.is_err() {
                    return;
                }
                String::from_utf8_lossy(&head).into_owned()
            }
        };
        if signed(&head) {
            found.push(path);
        }
    });
    for path in open_paths {
        let inside = workspace_file(folders, path);
        if inside
            && !found.iter().any(|f| same_file(f, path))
            && open(path).is_some_and(|t| signed(&t))
        {
            found.push(path.clone());
        }
    }
    found.sort();
    found
}

/// Declared inputs and authoring file kinds. Data JSON is an input only when
/// registered as a manifest/grammar/catalog/binding, not merely by its suffix.
pub(crate) fn language_input_path(registry: &Registry, path: &Path) -> bool {
    LanguageInputs::new(registry).contains(path)
}

/// `language_input_path` for several paths: the registered inputs, which
/// languages mostly share, are resolved at most once each.
pub(crate) struct LanguageInputs<'r> {
    registry: &'r Registry,
    resolved: std::cell::OnceCell<HashSet<PathBuf>>,
}
impl<'r> LanguageInputs<'r> {
    pub(crate) fn new(registry: &'r Registry) -> Self {
        Self {
            registry,
            resolved: Default::default(),
        }
    }
    fn paths(&self) -> impl Iterator<Item = &'r PathBuf> {
        let languages = self.registry.languages.iter().flat_map(|l| {
            std::iter::once(&l.manifest)
                .chain(&l.entry.base_projects)
                .chain(&l.entry.grammars)
                .chain(&l.entry.catalogs)
                .chain(&l.entry.bindings)
        });
        self.registry
            .input_references
            .values()
            .flatten()
            .chain(languages)
    }
    pub(crate) fn contains(&self, path: &Path) -> bool {
        authoring_path(path)
            || self.paths().any(|input| input == path)
            || self
                .resolved
                .get_or_init(|| {
                    let paths: HashSet<_> = self.paths().collect();
                    paths.into_iter().map(|p| input_identity(p)).collect()
                })
                .contains(&input_identity(path))
    }
}

/// A file whose name alone makes it a language input.
fn authoring_path(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    manifest::NAMES.contains(&name.as_str())
        || name.ends_with(".ngr")
        || name.ends_with(".nproj")
        || name.ends_with(".ncatalog")
        || name.ends_with(".nbind")
}

/// Resolve through the nearest existing ancestor so deleting a file or folder
/// does not lose the identity of a registered input expressed with `..`.
/// Identities compare exactly: on Windows they ignore ASCII case.
fn input_identity(path: &Path) -> PathBuf {
    let resolved = resolve_input(path);
    if cfg!(windows) {
        resolved.to_string_lossy().to_ascii_lowercase().into()
    } else {
        resolved
    }
}
fn resolve_input(path: &Path) -> PathBuf {
    use std::path::Component;
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let parts: Vec<_> = absolute.components().collect();
    for end in (1..=parts.len()).rev() {
        let prefix: PathBuf = parts[..end].iter().collect();
        if let Ok(mut resolved) = prefix.canonicalize() {
            for part in &parts[end..] {
                match part {
                    Component::ParentDir => {
                        resolved.pop();
                    }
                    Component::CurDir => {}
                    _ => resolved.push(part.as_os_str()),
                }
            }
            return resolved;
        }
    }
    absolute
}

/// Whether an LSP create/change/delete can affect a language, including a file
/// whose head newly declares a signed grammar.
pub fn watched_change_matters(registry: &Registry, path: &Path, kind: u64) -> bool {
    if language_input_path(registry, path) {
        return true;
    }
    if kind == 3 {
        // Gone: only a signed grammar's usual name says it may have mattered.
        return path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with(".syntax"));
    }
    use std::io::Read;
    let mut head = Vec::with_capacity(HEAD_BYTES);
    let read =
        std::fs::File::open(path).and_then(|f| f.take(HEAD_BYTES as u64).read_to_end(&mut head));
    read.is_ok() && crate::signed::declares_grammar(&String::from_utf8_lossy(&head))
}

fn read(path: &Path, open: &dyn Fn(&Path) -> Option<String>) -> Result<String, String> {
    open(path)
        .map(Ok)
        .unwrap_or_else(|| std::fs::read_to_string(path))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

pub(crate) fn prepare(
    entry: Entry,
    manifest: &Path,
    old: Option<LanguageState>,
    open: &dyn Fn(&Path) -> Option<String>,
    natives: &Natives,
) -> LanguageState {
    read_inputs(entry, manifest, old, open, natives).prepare()
}

/// A problem shown on the manifest itself.
fn manifest_error(manifest: &Path, message: String) -> PrepareError {
    PrepareError {
        path: manifest.to_string_lossy().into_owned(),
        span: [0, 0],
        line: 1,
        column: 1,
        message,
        project: true,
        code: None,
    }
}

/// A language to prepare during a reload: its place in `languages` and where
/// its project errors go.
struct Job {
    language: usize,
    report: Report,
    inputs: Inputs,
}

enum Report {
    /// The index in `manifests` of the manifest that lists the language.
    Manifest(usize),
    /// The text and name span of the signed grammar that declares it.
    Declaration { text: String, span: [usize; 2] },
}

/// What a language is prepared from, as read in this reload.
enum Inputs {
    /// Nothing to prepare: unchanged since the last reload, or unreadable.
    Done(LanguageState),
    Changed {
        natives: Natives,
        state: LanguageState,
        project: Source,
        libraries: Vec<nitride_prepare::ResolvedLibrary>,
        sources: Vec<Source>,
        catalogs: Vec<Source>,
        bindings: Vec<Source>,
    },
}

/// Preparation recurses over expressions: a main thread's stack.
pub(crate) const PREPARE_STACK_BYTES: usize = 8 * 1024 * 1024;

/// `work` over `items` on as many threads as there are processors, with the
/// results in order.
fn parallel<T: Send, R: Send>(items: Vec<T>, work: fn(T) -> R) -> Vec<R> {
    let count = items.len();
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let queue = std::sync::Mutex::new(items.into_iter().enumerate());
    let run = || {
        let mut done = Vec::new();
        loop {
            let next = queue.lock().unwrap().next();
            let Some((index, item)) = next else {
                return done;
            };
            done.push((index, work(item)));
        }
    };
    let mut done = Vec::with_capacity(count);
    std::thread::scope(|scope| {
        // This thread works too, so a reload never waits on a failed spawn.
        let others: Vec<_> = (1..threads.min(count))
            .map_while(|_| {
                std::thread::Builder::new()
                    .name("nitride-prepare".into())
                    .stack_size(PREPARE_STACK_BYTES)
                    .spawn_scoped(scope, run)
                    .ok()
            })
            .collect();
        done.extend(run());
        for other in others {
            done.extend(
                other
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

fn read_inputs(
    entry: Entry,
    manifest: &Path,
    old: Option<LanguageState>,
    open: &dyn Fn(&Path) -> Option<String>,
    natives: &Natives,
) -> Inputs {
    let mut state = LanguageState {
        current: old.as_ref().and_then(|o| o.current.clone()),
        ..LanguageState::new(entry, manifest)
    };
    let project = Source {
        path: manifest.display().to_string(),
        text: read(manifest, open).unwrap_or_default(),
    };
    let libraries = match nitride_prepare::resolve_libraries(&project, &state.entry.libraries) {
        Ok(libraries) => libraries,
        Err(errors) => {
            state.errors = errors;
            return Inputs::Done(state);
        }
    };
    let mut sources = nitride_prepare::library_sources(&libraries);
    for grammar in &state.entry.grammars {
        match read(grammar, open) {
            Ok(text) => sources.push(Source {
                path: grammar.to_string_lossy().into_owned(),
                // A signed grammar's signature is trivia to preparation.
                text: crate::signed::grammar_source(&text),
            }),
            Err(message) => {
                state.errors.push(manifest_error(manifest, message));
                return Inputs::Done(state);
            }
        }
    }
    let mut catalogs = Vec::new();
    for path in &state.entry.catalogs {
        match read(path, open) {
            Ok(text) => catalogs.push(Source {
                path: path.to_string_lossy().into_owned(),
                text,
            }),
            Err(message) => {
                state.errors.push(manifest_error(manifest, message));
                return Inputs::Done(state);
            }
        }
    }
    // A binding file that cannot be read is reported on the manifest; values
    // just go without its operations.
    let bindings: Vec<Source> = state
        .entry
        .bindings
        .iter()
        .filter_map(|path| {
            Some(Source {
                path: path.to_string_lossy().into_owned(),
                text: read(path, open).ok()?,
            })
        })
        .collect();
    let mut hasher = DefaultHasher::new();
    nitride_prepare::library_metadata(&libraries)
        .to_string()
        .hash(&mut hasher);
    for source in sources.iter().chain(&catalogs).chain(&bindings) {
        source.path.hash(&mut hasher);
        source.text.hash(&mut hasher);
    }
    (
        &state.entry.start,
        state.entry.start_span,
        state.entry.mode == Mode::Typed,
        state.entry.trivia,
        &state.entry.format_indent,
    )
        .hash(&mut hasher);
    state.inputs = hasher.finish();
    if let Some(old) = old.filter(|o| o.inputs == state.inputs) {
        state.errors = old.errors;
        state.warnings = old.warnings;
        return Inputs::Done(state);
    }
    Inputs::Changed {
        natives: *natives,
        state,
        project,
        libraries,
        sources,
        catalogs,
        bindings,
    }
}

impl Inputs {
    fn prepare(self) -> LanguageState {
        let (natives, mut state, project, libraries, sources, catalogs, bindings) = match self {
            Inputs::Done(state) => return state,
            Inputs::Changed {
                natives,
                state,
                project,
                libraries,
                sources,
                catalogs,
                bindings,
            } => (
                natives, state, project, libraries, sources, catalogs, bindings,
            ),
        };
        let catalog = match nitride_prepare::catalog(&catalogs) {
            Ok(catalog) => catalog,
            Err(error) => {
                state.errors.push(error);
                return state;
            }
        };
        let prepared = match state.entry.mode {
            Mode::Typed => catalog.prepare_all_in(&sources, &state.entry.start, "typed", &natives),
            Mode::Syntax => catalog.prepare_tolerant_all_in(&sources, &state.entry.start, &natives),
        };
        match prepared {
            Ok(mut prepared) => {
                nitride_prepare::apply_trivia(&mut prepared.data, state.entry.trivia);
                if let Err(error) = nitride_prepare::apply_format_indent(
                    &mut prepared.data,
                    &state.entry.format_indent,
                    &project,
                ) {
                    state.errors.push(error);
                    return state;
                }
                nitride_prepare::apply_libraries(&mut prepared.data, &libraries);
                match LoadedLanguage::load_in(&prepared.data.to_string(), &natives) {
                    Ok(language) => {
                        state.warnings = prepared.warnings.clone();
                        let declares =
                            |rule: &str| prepared.declarations.iter().any(|d| d.rule == rule);
                        let roles = Arc::new(crate::roles::roles(language.language(), &declares));
                        let components = components(&bindings, &catalog.value);
                        state.current = Some(Arc::new(Loaded {
                            language: Arc::new(language),
                            prepared,
                            components,
                            roles,
                            outline: &[],
                            documentation: crate::grammar_index::documented_rules(&sources),
                        }));
                    }
                    Err(message) => {
                        let error = manifest_error(&state.manifest, message);
                        state.errors.push(error);
                    }
                }
            }
            Err(errors) => state.errors.extend(errors),
        }
        state
    }
}

/// The component bindings of `.nbind` sources, each with its component's
/// path (written relative to its `.nbind`). A file whose bindings do not check
/// adds none; its problems are its own diagnostics.
fn components(
    sources: &[Source],
    catalog: &serde_json::Value,
) -> Vec<(serde_json::Value, PathBuf)> {
    let mut found = Vec::new();
    for source in sources {
        let Ok(bindings) = nitride_prepare::bindings(std::slice::from_ref(source), catalog) else {
            continue;
        };
        let folder = Path::new(&source.path).parent().unwrap_or(Path::new(""));
        for binding in bindings.as_array().into_iter().flatten() {
            if let Some(component) = binding["component"].as_str() {
                found.push((binding.clone(), folder.join(component)));
            }
        }
    }
    found
}

#[cfg(test)]
mod input_classification_tests {
    use super::*;
    #[test]
    fn parallel_work_keeps_its_order() {
        fn slow_first(n: u64) -> u64 {
            std::thread::sleep(std::time::Duration::from_millis(20 / (n + 1)));
            n * 2
        }
        assert_eq!(parallel(Vec::new(), slow_first), Vec::<u64>::new());
        let expected: Vec<u64> = (0..50).map(|n| n * 2).collect();
        assert_eq!(parallel((0..50).collect(), slow_first), expected);
    }
    #[test]
    fn data_json_is_not_an_input_but_registered_json_metadata_is() {
        let mut registry = Registry::default();
        assert!(!watched_change_matters(
            &registry,
            Path::new("/virtual/data.json"),
            2
        ));
        let entry = Entry {
            libraries: vec![],
            base_projects: vec![],
            name: "Test".into(),
            extensions: vec![".test".into()],
            grammars: vec!["/virtual/grammar.json".into()],
            start: "Test.P".into(),
            catalogs: vec!["/virtual/sub/../types.json".into()],
            bindings: vec!["/virtual/host.json".into()],
            mode: Mode::Typed,
            trivia: nitride_core::TriviaPolicy::Nitrogen,
            format_indent: vec![],
            start_span: None,
        };
        registry.languages.push(LanguageState {
            entry,
            manifest: "/virtual/project.json".into(),
            current: None,
            errors: vec![],
            warnings: vec![],
            signed: false,
            inputs: 0,
        });
        for path in [
            "/virtual/grammar.json",
            "/virtual/types.json",
            "/virtual/host.json",
            "/virtual/project.json",
            "/virtual/nitrogen.json",
        ] {
            assert!(
                watched_change_matters(&registry, Path::new(path), 2),
                "{path}"
            );
            assert!(
                watched_change_matters(&registry, Path::new(path), 3),
                "deleted {path}"
            );
        }
        assert!(!watched_change_matters(
            &registry,
            Path::new("/virtual/data.json"),
            2
        ));
        if cfg!(windows) {
            assert!(watched_change_matters(
                &registry,
                Path::new("/VIRTUAL/TYPES.JSON"),
                3
            ));
        }
    }
}

#[cfg(test)]
mod missing_input_tests {
    use super::*;
    #[test]
    fn cold_missing_json_input_is_tracked_before_language_resolution() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "nitride-missing-input-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("Lang")).unwrap();
        let workspace = root.join("nitride.nproj");
        let project = root.join("Lang/Lang.nproj");
        let catalog = root.join("types.json");
        let source = "language Test { extensions .test; grammar ../Test.ngr; catalog ../types.json; start Test.P; }";
        std::fs::write(&workspace, "workspace { include Lang; }").unwrap();
        std::fs::write(&project, source).unwrap();
        std::fs::write(
            root.join("Test.ngr"),
            "syntax module Test { syntax P = \"ok\"; }",
        )
        .unwrap();
        let mut registry = Registry::default();
        registry.reload(std::slice::from_ref(&root), &|_| None);
        assert!(
            registry.languages().is_empty(),
            "missing catalog prevents a LanguageState"
        );
        assert!(
            watched_change_matters(&registry, &catalog, 1),
            "creation must recover a cold missing input"
        );
        std::fs::write(&project, "language Test {").unwrap();
        registry.reload(std::slice::from_ref(&root), &|_| None);
        assert!(
            watched_change_matters(&registry, &catalog, 1),
            "keep references while project is malformed"
        );
        std::fs::write(&project, source).unwrap();
        std::fs::write(&workspace, "workspace {").unwrap();
        registry.reload(std::slice::from_ref(&root), &|_| None);
        assert!(
            watched_change_matters(&registry, &catalog, 1),
            "keep included project references while workspace is malformed"
        );
        std::fs::write(&workspace, "workspace { include Lang; }").unwrap();
        std::fs::write(&catalog, "catalog module Test { }").unwrap();
        assert!(watched_change_matters(&registry, &catalog, 1));
        registry.reload(std::slice::from_ref(&root), &|_| None);
        assert!(
            registry
                .for_path(&root.join("x.test"))
                .unwrap()
                .current
                .is_some()
        );
        std::fs::write(&workspace, "workspace {}").unwrap();
        registry.reload(std::slice::from_ref(&root), &|_| None);
        assert!(
            !watched_change_matters(&registry, &catalog, 2),
            "removed project must not keep stale JSON references"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
