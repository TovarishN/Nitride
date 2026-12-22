//! Project files (`.nproj`): parsed by the generated project frontend and
//! resolved into a language, or the workspace that lists language folders.
use crate::{PrepareError, Source};
use nitride_core::{Limits, SyntaxTree};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Resolved language project shared by preparation and editor tooling.
/// Input paths are relative to the manifest that declares them, with base
/// inputs ordered before derived inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectLanguage {
    pub path: PathBuf,
    pub name: String,
    pub name_span: [usize; 2],
    /// With their leading dot.
    pub extensions: Vec<String>,
    /// The span of each extension, in `extensions` order.
    pub extension_spans: Vec<[usize; 2]>,
    /// The base manifests, starting at the root of the composition.
    pub base_projects: Vec<PathBuf>,
    pub grammars: Vec<PathBuf>,
    pub libraries: Vec<crate::LibraryReference>,
    pub start: String,
    pub start_span: [usize; 2],
    pub catalogs: Vec<PathBuf>,
    /// `.nbind` files for the catalogs' interfaces.
    pub bindings: Vec<PathBuf>,
    pub trivia: nitride_core::TriviaPolicy,
    /// Syntax rules whose interior lines receive an additional indentation level.
    pub format_indent: Vec<FormatIndent>,
    pub nitrogen: Option<NitrogenSection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FormatIndent {
    pub rule: String,
    pub span: [usize; 2],
}

impl ProjectLanguage {
    /// A language with a catalog is typed; one without is syntax-only.
    pub fn typed(&self) -> bool {
        !self.catalogs.is_empty()
    }
}

/// What differs for Nitrogen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NitrogenSection {
    pub namespace: String,
    /// The block's own grammar list, or the language's when it gives none.
    pub grammars: Vec<PathBuf>,
    pub sources: Vec<PathBuf>,
}

/// The languages a workspace file includes, in include order, and the
/// problems of the workspace and of each included file.
#[derive(Clone, Debug, Default)]
pub struct ProjectWorkspace {
    pub languages: Vec<ProjectLanguage>,
    /// Included language manifests that failed to resolve, even when their
    /// diagnostics belong to a different file in the inheritance chain.
    pub failed_projects: Vec<PathBuf>,
    pub errors: Vec<PrepareError>,
    /// The workspace file itself does not parse, or is not a workspace: its
    /// includes are unknown (editors keep the languages they had).
    pub damaged: bool,
}

/// The project frontend's tree of one source.
fn syntax(source: &Source) -> Result<SyntaxTree<'static>, PrepareError> {
    nitride_core::parse_with_options(
        &crate::project_seed::LANGUAGE,
        &source.text,
        Limits::default(),
        nitride_core::ParseOptions {
            strict_comments: true,
            token_children: false,
            alias_nodes: true,
            conditional_symbols: &[],
        },
    )
    .map_err(|e| source.error(e.span.map(|v| v as usize), e.message))
}

/// A `nitrogen { }` block as written: its node, and the grammar list it
/// gives, if any.
struct NitrogenBlock {
    node: u32,
    namespace: Option<String>,
    grammars: Option<Vec<PathBuf>>,
    sources: Vec<PathBuf>,
}

/// A path or name as written, where it was written.
struct Written {
    text: String,
    span: [usize; 2],
}

struct Decoder<'a> {
    tree: &'a SyntaxTree<'static>,
}
impl Decoder<'_> {
    fn kind(&self, id: u32) -> &str {
        crate::project_seed::LANGUAGE.rules[self.tree.nodes[id as usize].rule as usize]
            .name
            .rsplit('.')
            .next()
            .unwrap()
    }
    fn span(&self, id: u32) -> [usize; 2] {
        self.tree.nodes[id as usize].span.map(|v| v as usize)
    }
    /// The node of one of `kinds` that `id` stands for (choices wrap it).
    fn concrete(&self, mut id: u32, kinds: &[&str]) -> u32 {
        while !kinds.contains(&self.kind(id)) {
            id = self.tree.children(id)[0].node;
        }
        id
    }
    fn written(&self, id: u32) -> Written {
        Written {
            text: self.tree.text(id).unwrap().into(),
            span: self.span(id),
        }
    }
    fn field(&self, id: u32, label: &str) -> Written {
        self.written(self.tree.field(id, label).expect("generated project field"))
    }
    fn fields(&self, id: u32, label: &str) -> Vec<Written> {
        self.tree
            .children(id)
            .iter()
            .filter(|e| self.tree.label(e) == label)
            .map(|e| self.written(e.node))
            .collect()
    }
    /// The root item: a `Language` or `Workspace` node.
    fn item(&self) -> u32 {
        let item = self
            .tree
            .field(self.tree.root, "Item")
            .expect("project item");
        self.concrete(item, &["Language", "Workspace"])
    }
}

/// The node id of each `label` child of `id`.
fn children(tree: &SyntaxTree<'static>, id: u32, label: &str) -> Vec<u32> {
    tree.children(id)
        .iter()
        .filter(|e| tree.label(e) == label)
        .map(|e| e.node)
        .collect()
}

fn directory(source: &Source) -> PathBuf {
    Path::new(&source.path)
        .parent()
        .map(Path::to_owned)
        .unwrap_or_default()
}

/// One language file. `exists` says whether a referenced file exists.
pub fn read_language(
    source: &Source,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<ProjectLanguage, Vec<PrepareError>> {
    read_language_in(source, exists, &nitride_core::natives::Natives::NONE)
}

/// `read_language`, with the trivia policies of `natives`.
pub fn read_language_in(
    source: &Source,
    exists: &dyn Fn(&Path) -> bool,
    natives: &nitride_core::natives::Natives,
) -> Result<ProjectLanguage, Vec<PrepareError>> {
    read_language_with(
        source,
        &|p| std::fs::read_to_string(p).ok(),
        exists,
        natives,
    )
}

/// A language and its base manifests. `read` can supply unsaved editor buffers.
pub fn read_language_with(
    source: &Source,
    read: &dyn Fn(&Path) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
    natives: &nitride_core::natives::Natives,
) -> Result<ProjectLanguage, Vec<PrepareError>> {
    let path = PathBuf::from(&source.path);
    let identity = path.canonicalize().unwrap_or(path);
    resolve_language(source, read, exists, natives, &mut vec![identity])
}

fn resolve_language(
    source: &Source,
    read: &dyn Fn(&Path) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
    natives: &nitride_core::natives::Natives,
    chain: &mut Vec<PathBuf>,
) -> Result<ProjectLanguage, Vec<PrepareError>> {
    let tree = syntax(source).map_err(|e| vec![e])?;
    let d = Decoder { tree: &tree };
    let item = d.item();
    if d.kind(item) != "Language" {
        return Err(vec![source.error(
            [d.span(item)[0], d.span(item)[0] + "workspace".len()],
            "expected a language, not a workspace",
        )]);
    }
    let mut errors = Vec::new();
    let directory = directory(source);
    let resolve = |paths: Vec<Written>, errors: &mut Vec<PrepareError>| -> Vec<PathBuf> {
        paths
            .into_iter()
            .map(|p| {
                let path = directory.join(&p.text);
                if !exists(&path) {
                    errors.push(source.error(p.span, format!("file not found: {}", p.text)));
                }
                path
            })
            .collect()
    };
    let name = d.field(item, "Name");
    let mut extensions = Vec::new();
    let mut grammars = Vec::new();
    let mut libraries = Vec::new();
    let mut start: Option<Written> = None;
    let mut catalogs = Vec::new();
    let mut bindings = Vec::new();
    let mut nitrogen: Option<NitrogenBlock> = None;
    let mut trivia = None;
    let mut format_indent = Vec::new();
    let mut base_projects = Vec::new();
    let mut base = None;
    if let Some(node) = tree.field(item, "Base") {
        let reference = d.written(node);
        let path = directory.join(&reference.text);
        if path.extension().is_none_or(|ext| ext != "nproj") {
            return Err(vec![
                source.error(reference.span, "expected a base .nproj file"),
            ]);
        }
        let identity = path.canonicalize().unwrap_or_else(|_| path.clone());
        if chain.contains(&identity) {
            return Err(vec![
                source.error(reference.span, "cyclic project composition"),
            ]);
        }
        if chain.len() >= 64 {
            return Err(vec![
                source.error(reference.span, "project composition exceeds 64 levels"),
            ]);
        }
        let text = read(&path).ok_or_else(|| {
            vec![source.error(
                reference.span,
                format!("cannot read base project {}", path.display()),
            )]
        })?;
        chain.push(identity);
        let parent = resolve_language(
            &Source {
                path: path.display().to_string(),
                text,
            },
            read,
            exists,
            natives,
            chain,
        );
        chain.pop();
        base = Some((reference.span, parent?));
    }
    for member in children(&tree, item, "Members") {
        let m = d.concrete(
            member,
            &[
                "Extensions",
                "Library",
                "Grammar",
                "Start",
                "Catalog",
                "Binding",
                "Nitrogen",
                "Trivia",
                "FormatIndent",
            ],
        );
        match d.kind(m) {
            "Library" => {
                let name = d.field(m, "Name");
                let version = d.field(m, "Version");
                libraries.push(crate::LibraryReference {
                    name: name.text,
                    version: version.text,
                    span: d.span(m),
                    name_span: name.span,
                    version_span: version.span,
                });
            }
            "Extensions" => extensions.extend(d.fields(m, "Items")),
            "Grammar" => {
                let paths = resolve(d.fields(m, "Paths"), &mut errors);
                grammars.extend(paths);
            }
            "Catalog" => {
                let paths = resolve(d.fields(m, "Paths"), &mut errors);
                catalogs.extend(paths);
            }
            "Binding" => {
                let paths = resolve(d.fields(m, "Paths"), &mut errors);
                bindings.extend(paths);
            }
            "Trivia" => {
                let policy = d.field(m, "Policy");
                if trivia.is_some() {
                    errors.push(
                        source.project_error_at(
                            policy.span,
                            "trivia policy is declared more than once",
                        ),
                    );
                } else if let Some(value) = natives.trivia(&policy.text) {
                    trivia = Some(value);
                } else {
                    errors.push(source.project_error_at(
                        policy.span,
                        format!("unknown trivia policy; expected {}", natives.trivia_names()),
                    ));
                }
            }
            "FormatIndent" => {
                let rule = d.field(m, "Rule");
                format_indent.push(FormatIndent {
                    rule: rule.text,
                    span: rule.span,
                });
            }
            "Start" => {
                if start.is_some() {
                    errors.push(source.error(d.span(m), "repeated start rule"));
                } else {
                    start = Some(d.field(m, "Rule"));
                }
            }
            _ => {
                if nitrogen.is_some() {
                    errors.push(source.error(d.span(m), "repeated nitrogen block"));
                    continue;
                }
                let (mut namespace, mut own, mut sources) = (None, None::<Vec<PathBuf>>, vec![]);
                for member in children(&tree, m, "Members") {
                    let n = d.concrete(member, &["Namespace", "Grammar", "Source"]);
                    match d.kind(n) {
                        "Namespace" if namespace.is_some() => {
                            errors.push(source.error(d.span(n), "repeated namespace"))
                        }
                        "Namespace" => namespace = Some(d.field(n, "Name").text),
                        "Grammar" => {
                            let paths = resolve(d.fields(n, "Paths"), &mut errors);
                            own.get_or_insert_with(Vec::new).extend(paths);
                        }
                        _ => sources.extend(resolve(d.fields(n, "Paths"), &mut errors)),
                    }
                }
                nitrogen = Some(NitrogenBlock {
                    node: m,
                    namespace,
                    grammars: own,
                    sources,
                });
            }
        }
    }
    if let Some((span, mut parent)) = base {
        base_projects = parent.base_projects;
        base_projects.push(parent.path);
        parent.grammars.append(&mut grammars);
        grammars = parent.grammars;
        parent.catalogs.append(&mut catalogs);
        catalogs = parent.catalogs;
        parent.bindings.append(&mut bindings);
        bindings = parent.bindings;
        // Inherited references are reported at the clause that imports them.
        for library in &mut parent.libraries {
            library.span = span;
            library.name_span = span;
            library.version_span = span;
        }
        parent.libraries.append(&mut libraries);
        libraries = parent.libraries;
        start.get_or_insert(Written {
            text: parent.start,
            span,
        });
        trivia.get_or_insert(parent.trivia);
        for rule in &mut parent.format_indent {
            rule.span = span;
        }
        parent.format_indent.append(&mut format_indent);
        format_indent = parent.format_indent;
    }
    if grammars.is_empty() {
        errors.push(source.error(name.span, "language needs a grammar"));
    }
    let Some(start) = start else {
        errors.push(source.error(name.span, "language needs a start rule"));
        return Err(errors);
    };
    let nitrogen = match nitrogen {
        None => None,
        Some(NitrogenBlock {
            node,
            namespace: None,
            ..
        }) => {
            let at = d.span(node)[0];
            errors.push(source.error(
                [at, at + "nitrogen".len()],
                "nitrogen block needs a namespace",
            ));
            None
        }
        Some(NitrogenBlock {
            namespace: Some(namespace),
            grammars: own,
            sources,
            ..
        }) => Some(NitrogenSection {
            namespace,
            grammars: own.unwrap_or_else(|| grammars.clone()),
            sources,
        }),
    };
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(ProjectLanguage {
        path: PathBuf::from(&source.path),
        name: name.text,
        name_span: name.span,
        extension_spans: extensions.iter().map(|e| e.span).collect(),
        extensions: extensions.into_iter().map(|e| e.text).collect(),
        base_projects,
        grammars,
        libraries,
        start: start.text,
        start_span: start.span,
        catalogs,
        bindings,
        trivia: trivia.unwrap_or_default(),
        format_indent,
        nitrogen,
    })
}

/// A workspace file and every language it includes, in include order. `read`
/// supplies file text (editor buffers first); an extension claimed twice stays
/// with the earlier language.
pub fn read_workspace(
    source: &Source,
    read: &dyn Fn(&Path) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
) -> ProjectWorkspace {
    read_workspace_in(source, read, exists, &nitride_core::natives::Natives::NONE)
}

/// `read_workspace`, with the trivia policies of `natives`.
pub fn read_workspace_in(
    source: &Source,
    read: &dyn Fn(&Path) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
    natives: &nitride_core::natives::Natives,
) -> ProjectWorkspace {
    let mut workspace = ProjectWorkspace::default();
    let tree = match syntax(source) {
        Ok(tree) => tree,
        Err(error) => {
            workspace.errors.push(error);
            workspace.damaged = true;
            return workspace;
        }
    };
    let d = Decoder { tree: &tree };
    let item = d.item();
    if d.kind(item) != "Workspace" {
        let at = d.span(item)[0];
        workspace.errors.push(source.error(
            [at, at + "language".len()],
            "expected a workspace, not a language",
        ));
        workspace.damaged = true;
        return workspace;
    }
    let base = directory(source);
    let mut claimed: HashMap<String, String> = HashMap::new();
    for include in children(&tree, item, "Includes") {
        let path = d.field(include, "Path");
        let folder = base.join(&path.text);
        let mut found: Vec<PathBuf> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "nproj"))
            .collect();
        found.sort();
        let file = match found.as_slice() {
            [] => {
                workspace
                    .errors
                    .push(source.error(path.span, format!("no .nproj in {}", path.text)));
                continue;
            }
            [file] => file.clone(),
            _ => {
                workspace
                    .errors
                    .push(source.error(path.span, format!("several .nproj in {}", path.text)));
                continue;
            }
        };
        let Some(text) = read(&file) else {
            workspace.failed_projects.push(file.clone());
            workspace
                .errors
                .push(source.error(path.span, format!("cannot read {}", file.display())));
            continue;
        };
        let included = Source {
            path: file.display().to_string(),
            text,
        };
        match read_language_with(&included, read, exists, natives) {
            Err(errors) => {
                workspace.failed_projects.push(file);
                workspace.errors.extend(errors);
            }
            Ok(mut language) => {
                let mut kept = (Vec::new(), Vec::new());
                for (extension, span) in language.extensions.iter().zip(&language.extension_spans) {
                    match claimed.get(&extension.to_lowercase()) {
                        Some(owner) => workspace.errors.push(included.error(
                            *span,
                            format!("extension {extension} is already claimed by {owner}"),
                        )),
                        None => {
                            claimed.insert(extension.to_lowercase(), language.name.clone());
                            kept.0.push(extension.clone());
                            kept.1.push(*span);
                        }
                    }
                }
                (language.extensions, language.extension_spans) = kept;
                workspace.languages.push(language);
            }
        }
    }
    workspace
}

/// A language resolved for comparison across implementations: paths relative
/// to `root`, with `/` and without `.` or `..`. Nitrogen's own resolution of
/// the same `.nproj` must give this value.
pub fn snapshot(language: &ProjectLanguage, root: &Path) -> serde_json::Value {
    let relative = |path: &PathBuf| {
        let mut parts: Vec<String> = Vec::new();
        let path = path.strip_prefix(root).unwrap_or(path);
        for component in path.components() {
            match component {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    parts.pop();
                }
                other => parts.push(other.as_os_str().to_string_lossy().into_owned()),
            }
        }
        parts.join("/")
    };
    let all = |paths: &[PathBuf]| paths.iter().map(relative).collect::<Vec<_>>();
    let mut snapshot = serde_json::json!({
        "name": language.name,
        "extensions": language.extensions,
        "grammars": all(&language.grammars),
        "start": language.start,
        "typed": language.typed(),
        "catalogs": all(&language.catalogs),
        "nitrogen": language.nitrogen.as_ref().map(|n| serde_json::json!({
            "namespace": n.namespace,
            "grammars": all(&n.grammars),
            "sources": all(&n.sources),
        })),
    });
    if !language.bindings.is_empty() {
        snapshot["bindings"] = serde_json::json!(all(&language.bindings));
    }
    if !language.libraries.is_empty() {
        snapshot["libraries"] = serde_json::json!(
            language
                .libraries
                .iter()
                .map(|l| serde_json::json!({"name":l.name,"version":l.version}))
                .collect::<Vec<_>>()
        );
    }
    snapshot
}

/// A name a `.nproj` uses: a "grammar", "catalog" or "source" file, an
/// "include" folder (its target is the folder's one `.nproj`), or the start
/// "rule".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectReference {
    pub kind: &'static str,
    pub text: String,
    pub span: [usize; 2],
    pub target: Option<PathBuf>,
    pub library: Option<crate::LibraryReference>,
}

/// The language or workspace a `.nproj` declares (kind "language" or
/// "workspace").
pub fn outline(source: &Source) -> Result<Vec<crate::GrammarItem>, PrepareError> {
    let tree = syntax(source)?;
    let d = Decoder { tree: &tree };
    let item = d.item();
    let (kind, name) = if d.kind(item) == "Language" {
        ("language", d.field(item, "Name"))
    } else {
        let at = d.span(item)[0];
        (
            "workspace",
            Written {
                text: "workspace".into(),
                span: [at, at + "workspace".len()],
            },
        )
    };
    Ok(vec![crate::GrammarItem {
        kind,
        name: name.text,
        span: d.span(item),
        name_span: name.span,
        children: vec![],
    }])
}

/// Every file, folder and rule a `.nproj` names, in source order.
pub fn references(source: &Source) -> Result<Vec<ProjectReference>, PrepareError> {
    let tree = syntax(source)?;
    let d = Decoder { tree: &tree };
    let base = directory(source);
    let mut found = Vec::new();
    let files = |kind: &'static str, paths: Vec<Written>, found: &mut Vec<ProjectReference>| {
        for path in paths {
            found.push(ProjectReference {
                kind,
                library: None,
                target: Some(base.join(&path.text)),
                text: path.text,
                span: path.span,
            });
        }
    };
    let item = d.item();
    if d.kind(item) == "Workspace" {
        for include in children(&tree, item, "Includes") {
            let path = d.field(include, "Path");
            let folder = base.join(&path.text);
            let nproj: Vec<PathBuf> = std::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "nproj"))
                .collect();
            found.push(ProjectReference {
                kind: "include",
                library: None,
                target: (nproj.len() == 1).then(|| nproj[0].clone()),
                text: path.text,
                span: path.span,
            });
        }
        return Ok(found);
    }
    if let Some(base) = tree.field(item, "Base") {
        files("extends", vec![d.written(base)], &mut found);
    }
    let mut members = children(&tree, item, "Members");
    while let Some(member) = members.pop() {
        let m = d.concrete(
            member,
            &[
                "Extensions",
                "Library",
                "Grammar",
                "Start",
                "Catalog",
                "Binding",
                "Nitrogen",
                "Trivia",
                "FormatIndent",
                "Namespace",
                "Source",
            ],
        );
        match d.kind(m) {
            "Library" => {
                let name = d.field(m, "Name");
                let version = d.field(m, "Version");
                let library = crate::LibraryReference {
                    name: name.text.clone(),
                    version: version.text.clone(),
                    span: d.span(m),
                    name_span: name.span,
                    version_span: version.span,
                };
                found.push(ProjectReference {
                    kind: "library",
                    text: name.text,
                    span: name.span,
                    target: None,
                    library: Some(library.clone()),
                });
                found.push(ProjectReference {
                    kind: "library-version",
                    text: version.text,
                    span: version.span,
                    target: None,
                    library: Some(library),
                });
            }
            "Grammar" => files("grammar", d.fields(m, "Paths"), &mut found),
            "Catalog" => files("catalog", d.fields(m, "Paths"), &mut found),
            "Binding" => files("binding", d.fields(m, "Paths"), &mut found),
            "Source" => files("source", d.fields(m, "Paths"), &mut found),
            "Nitrogen" => members.extend(children(&tree, m, "Members")),
            "FormatIndent" => {
                let rule = d.field(m, "Rule");
                found.push(ProjectReference {
                    kind: "format-rule",
                    text: rule.text,
                    span: rule.span,
                    target: None,
                    library: None,
                });
            }
            "Start" => {
                let rule = d.field(m, "Rule");
                found.push(ProjectReference {
                    kind: "rule",
                    library: None,
                    text: rule.text,
                    span: rule.span,
                    target: None,
                });
            }
            _ => {}
        }
    }
    found.sort_by_key(|r| r.span[0]);
    Ok(found)
}
