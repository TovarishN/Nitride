//! Whole-document analysis: syntax tree, diagnostics and declared names.
use crate::index::SymbolIndex;
use crate::lines::LineIndex;
use crate::registry::{LanguageState, Loaded, Registry, same_file};
use crate::roles::Role;
use nitride_core::*;
use nitride_prepare::{GrammarItem, PrepareError, Source};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

mod projection;

/// The language a tree was parsed with: a workspace language, or the
/// compiled grammar frontend for `.ngr` files, catalog frontend for
/// `.ncatalog` files, binding frontend for `.nbind` files or project
/// frontend for `.nproj` files.
#[derive(Clone)]
pub enum Grammar {
    Workspace(Arc<Loaded>),
    Frontend,
    Catalog,
    Binding,
    Project,
}

impl Grammar {
    pub fn language(&self) -> &Language<'_> {
        match self {
            Grammar::Workspace(loaded) => loaded.language.language(),
            Grammar::Frontend => nitride_prepare::grammar_language(),
            Grammar::Catalog => nitride_prepare::catalog_language(),
            Grammar::Binding => nitride_prepare::binding_language(),
            Grammar::Project => nitride_prepare::project_language(),
        }
    }
}

/// A syntax tree that owns its data; it keeps its language alive.
pub struct Tree {
    pub grammar: Grammar,
    pub nodes: Vec<Node>,
    /// Child node ids, indexed by `Node::first_child`.
    pub edges: Vec<u32>,
    pub root: u32,
}

impl Tree {
    fn new(grammar: Grammar, tree: &SyntaxTree<'_>) -> Self {
        Self {
            nodes: tree.nodes.clone(),
            edges: tree.edges.iter().map(|e| e.node).collect(),
            root: tree.root,
            grammar,
        }
    }
    pub fn children(&self, id: u32) -> &[u32] {
        let node = self.nodes[id as usize];
        let start = node.first_child as usize;
        self.edges
            .get(start..start + node.child_count as usize)
            .unwrap_or(&[])
    }
    pub fn rule(&self, id: u32) -> &Rule<'_> {
        &self.grammar.language().rules[self.nodes[id as usize].rule as usize]
    }
}

/// A name a `declares` clause introduces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredName {
    pub name: String,
    pub kind: String,
    pub node_span: [u32; 2],
    pub name_span: [u32; 2],
}

/// An LSP-neutral diagnostic over byte spans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub span: [u32; 2],
    /// 1 error, 2 warning.
    pub severity: u8,
    pub message: String,
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AnalysisTimings {
    pub parse_ns: u128,
    pub materialize_ns: u128,
    pub syntax_projection_ns: u128,
    pub semantic_ns: u128,
    pub editor_ns: u128,
    pub index_ns: u128,
    pub hints_ns: u128,
    pub group_reused: bool,
}

pub struct Analysis {
    pub(crate) group: Option<Box<crate::program::Group>>,
    pub timings: AnalysisTimings,
    pub snapshot: Option<nitride_codegen::RuntimeSnapshot>,
    pub lines: LineIndex,
    pub tree: Option<Tree>,
    pub problems: Vec<Problem>,
    pub declarations: Vec<DeclaredName>,
    /// A grammar file's modules and members; empty for programs.
    pub outline: Vec<GrammarItem>,
    pub index: SymbolIndex,
    /// Statement values and optional edits for inlay hints.
    pub values: Vec<crate::values::ValueHint>,
    /// Recovery's repairs, as candidate quick fixes.
    pub repairs: Vec<Fix>,
    /// Each (rule, literal)'s palette role in the tree's language.
    pub roles: Arc<HashMap<(u16, String), Role>>,
    /// The document's masked header: Nitrogen signatures and the comments holding them.
    pub header: Vec<[u32; 2]>,
}

type Roles = Arc<HashMap<(u16, String), Role>>;

/// The grammar frontend's literal roles, computed once.
fn frontend_roles() -> Roles {
    static ROLES: std::sync::OnceLock<Roles> = std::sync::OnceLock::new();
    ROLES
        .get_or_init(|| {
            Arc::new(crate::roles::roles(
                nitride_prepare::grammar_language(),
                &|_| false,
            ))
        })
        .clone()
}

/// The catalog frontend's literal roles, computed once.
fn catalog_roles() -> Roles {
    static ROLES: std::sync::OnceLock<Roles> = std::sync::OnceLock::new();
    ROLES
        .get_or_init(|| {
            Arc::new(crate::roles::roles(
                nitride_prepare::catalog_language(),
                &|_| false,
            ))
        })
        .clone()
}

/// The project frontend's literal roles, computed once.
fn binding_roles() -> Roles {
    static ROLES: std::sync::OnceLock<Roles> = std::sync::OnceLock::new();
    ROLES
        .get_or_init(|| {
            Arc::new(crate::roles::roles(
                nitride_prepare::binding_language(),
                &|_| false,
            ))
        })
        .clone()
}

fn project_roles() -> Roles {
    static ROLES: std::sync::OnceLock<Roles> = std::sync::OnceLock::new();
    ROLES
        .get_or_init(|| {
            Arc::new(crate::roles::roles(
                nitride_prepare::project_language(),
                &|_| false,
            ))
        })
        .clone()
}

/// A repair recovery made: text it inserted, or source it skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    Insert { at: u32, text: String },
    Delete { span: [u32; 2] },
}

fn fixes(tree: &SyntaxTree<'_>) -> Vec<Fix> {
    let Some(recovery) = tree.recovery() else {
        return vec![];
    };
    repair_fixes(&recovery.repairs)
}

fn repair_fixes(repairs: &[Repair<'_>]) -> Vec<Fix> {
    repairs
        .iter()
        .filter_map(|repair| match repair {
            Repair::Missing {
                expected: Expected::Literal(text),
                at,
            } => Some(Fix::Insert {
                at: *at,
                text: (*text).to_owned(),
            }),
            Repair::Skipped { span } if span[0] < span[1] => Some(Fix::Delete { span: *span }),
            _ => None,
        })
        .collect()
}

/// Analyses one document; `None` when no language serves it.
pub fn analyze(
    registry: &Registry,
    path: &Path,
    text: &str,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Option<Analysis> {
    analyze_incremental(registry, path, text, open, None)
}

pub fn analyze_incremental(
    registry: &Registry,
    path: &Path,
    text: &str,
    open: &dyn Fn(&Path) -> Option<String>,
    previous: Option<&Analysis>,
) -> Option<Analysis> {
    if cancellation_requested() {
        return None;
    }
    if let Some(group) = crate::program::analyze(registry, path, text, open) {
        return Some(group);
    }
    if path.extension().is_some_and(|e| e == "ncatalog") {
        return Some(catalog(registry, path, text, open));
    }
    if path.extension().is_some_and(|e| e == "nproj") {
        return Some(project(registry, path, text, open));
    }
    if path.extension().is_some_and(|e| e == "nbind") {
        return Some(binding(registry, path, text, open));
    }
    // Nitrogen signatures choose the language; the rest of the document is
    // parsed with them masked to spaces, so offsets are unchanged.
    let header = crate::signed::read(text);
    let source = header.masked.as_str();
    let previous = previous.filter(|old| {
        old.header == header.masked_spans
            && old.header.iter().all(|span| {
                let range = span[0] as usize..span[1] as usize;
                old.lines.text().get(range.clone()) == text.get(range)
            })
    });
    let header_problems = header.diagnostics.iter().map(|(span, message)| Problem {
        span: *span,
        severity: 1,
        message: message.clone(),
        code: Some("NGR0401".into()),
    });
    let mut analysis = if header.grammar() || path.extension().is_some_and(|e| e == "ngr") {
        grammar(registry, path, text, source, open)
    } else if let Some(signature) = header.language() {
        match select(registry, path, signature) {
            Ok(state) => program(state, text, source, previous, registry.value_evaluator),
            Err(message) => Analysis {
                group: None,
                timings: AnalysisTimings::default(),
                snapshot: None,
                problems: vec![Problem {
                    span: signature.span,
                    severity: 1,
                    message,
                    code: None,
                }],
                ..empty(text)
            },
        }
    } else if let Some(state) = registry.for_path(path) {
        program(state, text, source, previous, registry.value_evaluator)
    } else if !header.diagnostics.is_empty() {
        // A broken header selects nothing, but is still reported.
        empty(text)
    } else {
        return None;
    };
    analysis.problems.splice(0..0, header_problems);
    analysis.header = header.masked_spans.clone();
    if cancellation_requested() {
        None
    } else {
        Some(analysis)
    }
}

/// The language a `language` signature names: a quoted path to a signed
/// grammar (relative to the document), or a declared name.
fn select<'r>(
    registry: &'r Registry,
    path: &Path,
    signature: &crate::signed::Signature,
) -> Result<&'r LanguageState, String> {
    let Some(reference) = &signature.reference else {
        return Err("expected a quoted local path or a language name".into());
    };
    if reference.is_path {
        let target = path
            .parent()
            .unwrap_or(Path::new(""))
            .join(&reference.value);
        return registry
            .signed_at(&target)
            .ok_or_else(|| format!("{} does not declare a language", reference.value));
    }
    match registry.signed(&reference.value).as_slice() {
        [state] => Ok(state),
        [] => Err(format!(
            "no signed grammar declares language {}",
            reference.value
        )),
        several => {
            let mut paths: Vec<String> = several
                .iter()
                .map(|s| s.manifest.display().to_string())
                .collect();
            paths.sort();
            Err(format!(
                "language {} is declared by several signed grammars: {}",
                reference.value,
                paths.join(", ")
            ))
        }
    }
}

/// An analysis of `text` with nothing in it.
pub(crate) fn empty(text: &str) -> Analysis {
    Analysis {
        group: None,
        timings: AnalysisTimings::default(),
        snapshot: None,
        lines: LineIndex::new(text),
        tree: None,
        problems: vec![],
        declarations: vec![],
        outline: vec![],
        index: SymbolIndex::default(),
        values: vec![],
        repairs: vec![],
        roles: Default::default(),
        header: vec![],
    }
}

/// A program of `state`'s language: `text` as the editor holds it, parsed
/// from `source` (the text with any signature masked).
fn program(
    state: &LanguageState,
    text: &str,
    source: &str,
    previous: Option<&Analysis>,
    value_evaluator: Option<crate::ValueEvaluator>,
) -> Analysis {
    let lines = LineIndex::new(text);
    let Some(loaded) = state.current.clone() else {
        let reason = state
            .errors
            .first()
            .map_or_else(|| "it did not prepare".to_owned(), |e| e.to_string());
        return Analysis {
            group: None,
            timings: AnalysisTimings::default(),
            snapshot: None,
            lines,
            tree: None,
            problems: vec![Problem {
                span: [0, 0],
                severity: 1,
                message: format!("language {} is unavailable: {reason}", state.entry.name),
                code: None,
            }],
            declarations: vec![],
            outline: vec![],
            index: SymbolIndex::default(),
            values: vec![],
            repairs: vec![],
            roles: Default::default(),
            header: vec![],
        };
    };
    let limits = Limits::default();
    let cached = previous.and_then(|old| {
        old.snapshot
            .as_ref()
            .filter(|s| s.same_language(&loaded.language))
            .map(|s| (old, s))
    });
    let started = std::time::Instant::now();
    let snapshot = match cached {
        Some((old, snapshot)) => {
            let before = crate::signed::read(old.lines.text()).masked;
            match crate::document::difference(&before, source) {
                Some(edit) => snapshot.edit(&edit, limits),
                None => Ok(snapshot.clone()),
            }
        }
        None => nitride_codegen::RuntimeSnapshot::parse(
            loaded.language.clone(),
            source,
            limits,
            SnapshotMode::Recovering(RecoveryOptions::default()),
        ),
    };
    let parse_ns = started.elapsed().as_nanos();
    if cancellation_requested() {
        return empty(text);
    }
    if let Ok(snapshot) = snapshot {
        if let Ok(mut analysis) =
            projection::analyze(loaded.clone(), text, &snapshot, limits, value_evaluator)
        {
            analysis.timings.parse_ns = parse_ns;
            analysis.snapshot = Some(snapshot);
            return analysis;
        }
    }
    // A bounded snapshot failure retains the established flat diagnostic path.
    if cancellation_requested() {
        return empty(text);
    }
    let language = loaded.language.language();
    let parsed = parse_recovering(language, source, limits, RecoveryOptions::default());
    if cancellation_requested() {
        return empty(text);
    }
    let checked = compile_recovering(language, &parsed, limits);
    program_analysis(
        loaded.clone(),
        text,
        &parsed.tree,
        &parsed.diagnostics,
        checked,
        value_evaluator,
        true,
    )
}

pub(crate) fn program_analysis(
    loaded: Arc<Loaded>,
    text: &str,
    tree: &SyntaxTree<'_>,
    syntax_diagnostics: &[Diagnostic],
    checked: RecoveredAnalysis<'_>,
    value_evaluator: Option<crate::ValueEvaluator>,
    evaluate: bool,
) -> Analysis {
    let language = loaded.language.language();
    let lines = LineIndex::new(text);
    let mut problems: Vec<Problem> = Vec::new();
    let mut add = |d: &Diagnostic| {
        let problem = Problem {
            span: d.span,
            severity: match d.severity {
                Severity::Error => 1,
                Severity::Warning => 2,
            },
            message: d.message.clone(),
            code: d.code.as_deref().map(str::to_owned),
        };
        if !problems.contains(&problem) {
            problems.push(problem);
        }
    };
    syntax_diagnostics.iter().for_each(&mut add);
    // Syntax-only languages report recovery diagnostics; typed ones also check.
    checked.diagnostics.iter().for_each(&mut add);
    let declarations = declared_names(&loaded, tree);
    let hint_start = std::time::Instant::now();
    let (values, runtime_diagnostics) = checked
        .program
        .as_ref()
        .filter(|_| evaluate && problems.iter().all(|p| p.severity != 1))
        .map(|program| crate::values::compute(program, &loaded, text, value_evaluator))
        .unwrap_or_default();
    let hints_ns = hint_start.elapsed().as_nanos();
    problems.extend(runtime_diagnostics.into_iter().map(|diagnostic| Problem {
        span: diagnostic.span,
        severity: 1,
        message: diagnostic.message,
        code: diagnostic.code.map(String::from),
    }));
    let index_start = std::time::Instant::now();
    let index = match &checked.program {
        Some(program) => SymbolIndex::typed(&declarations, program),
        None => SymbolIndex::by_name(&declarations, &loaded.prepared, tree, language),
    }
    .with_operations(tree, language);
    let index_ns = index_start.elapsed().as_nanos();
    let repairs = fixes(tree);
    let tree = Tree::new(Grammar::Workspace(loaded.clone()), tree);
    Analysis {
        group: None,
        timings: AnalysisTimings {
            index_ns,
            hints_ns,
            ..Default::default()
        },
        snapshot: None,
        lines,
        tree: Some(tree),
        problems,
        declarations,
        outline: vec![],
        index,
        values,
        repairs,
        roles: loaded.roles.clone(),
        header: vec![],
    }
}

pub(crate) fn declared_names(loaded: &Loaded, tree: &SyntaxTree<'_>) -> Vec<DeclaredName> {
    let language = loaded.language.language();
    let mut names = Vec::new();
    for (id, node) in tree.nodes.iter().enumerate() {
        let rule = language.rules[node.rule as usize].name;
        for declaration in loaded
            .prepared
            .declarations
            .iter()
            .filter(|d| d.rule == rule)
        {
            let Some(field) = tree.field(id as u32, &declaration.field) else {
                continue;
            };
            // Recovery can insert an empty name; it declares nothing.
            let Some(text) = tree.text(field).filter(|t| !t.is_empty()) else {
                continue;
            };
            names.push(DeclaredName {
                name: text.to_owned(),
                kind: declaration.kinds.first().cloned().unwrap_or_default(),
                node_span: node.span,
                name_span: tree.nodes[field as usize].span,
            });
        }
    }
    names.sort_by_key(|n| n.name_span[0]);
    names
}

/// A grammar file: preparation problems of every language built from it (else
/// of the language file beside it, else of the file alone), and the frontend's
/// tree for structure and colour.
fn grammar(
    registry: &Registry,
    path: &Path,
    text: &str,
    source: &str,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Analysis {
    let lines = LineIndex::new(text);
    let parsed = parse_recovering(
        nitride_prepare::grammar_language(),
        source,
        Limits::default(),
        RecoveryOptions::default(),
    );
    let mut reported: Vec<(PrepareError, u8)> = Vec::new();
    let mut users = registry.using_grammar(path).peekable();
    if users.peek().is_some() {
        for state in users {
            for error in &state.errors {
                reported.push((error.clone(), 1));
            }
            for warning in &state.warnings {
                reported.push((warning.clone(), 2));
            }
        }
    } else if let Some((manifest, entry)) =
        crate::manifest::language_beside(path, open, registry.natives())
    {
        // Prepared with its own modules, as the workspace would if it listed it.
        let state = crate::registry::prepare(entry, &manifest, None, open, registry.natives());
        reported.extend(state.errors.into_iter().map(|e| (e, 1)));
        reported.extend(state.warnings.into_iter().map(|w| (w, 2)));
    } else {
        let source = Source {
            path: path.to_string_lossy().into_owned(),
            text: source.to_owned(),
        };
        match standalone(&source, registry.natives()) {
            Ok(warnings) => reported.extend(warnings.into_iter().map(|w| (w, 2))),
            Err(errors) => reported.extend(errors.into_iter().map(|e| (e, 1))),
        }
    }
    let problems = in_file(reported, path);
    let outline = nitride_prepare::grammar_outline(&Source {
        path: path.to_string_lossy().into_owned(),
        text: source.to_owned(),
    })
    .unwrap_or_default();
    Analysis {
        group: None,
        timings: AnalysisTimings::default(),
        snapshot: None,
        lines,
        tree: Some(Tree::new(Grammar::Frontend, &parsed.tree)),
        problems,
        declarations: vec![],
        outline,
        index: SymbolIndex::default(),
        values: vec![],
        repairs: vec![],
        roles: frontend_roles(),
        header: vec![],
    }
}

/// The reported problems located in `path`, each once.
fn in_file(reported: Vec<(PrepareError, u8)>, path: &Path) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (error, severity) in reported {
        // Project errors (start rule, catalog) belong to the manifest.
        if error.project || !same_file(Path::new(&error.path), path) {
            continue;
        }
        let problem = Problem {
            span: [error.span[0] as u32, error.span[1] as u32],
            severity,
            message: error.message,
            code: error.code,
        };
        if !problems.contains(&problem) {
            problems.push(problem);
        }
    }
    problems
}

/// A project file: the workspace's problems for it, or, when no workspace
/// lists it, the problems of the file resolved alone.
fn project(
    registry: &Registry,
    path: &Path,
    text: &str,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Analysis {
    let lines = LineIndex::new(text);
    let parsed = parse_recovering(
        nitride_prepare::project_language(),
        text,
        Limits::default(),
        RecoveryOptions::default(),
    );
    let source = Source {
        path: path.to_string_lossy().into_owned(),
        text: text.to_owned(),
    };
    let problem = |span: [u32; 2], message: String| Problem {
        span,
        severity: 1,
        message,
        code: None,
    };
    let problems = match registry
        .manifests()
        .iter()
        .find(|m| same_file(&m.path, path))
    {
        Some(manifest) => manifest
            .errors
            .iter()
            .map(|e| problem(e.span, e.message.clone()))
            .collect(),
        None => {
            let exists = |p: &Path| open(p).is_some() || p.exists();
            let read = |p: &Path| open(p).or_else(|| std::fs::read_to_string(p).ok());
            let errors = match crate::manifest::resolve_language(&source, open, registry.natives())
            {
                Ok(_) => vec![],
                Err(errors)
                    if errors
                        .iter()
                        .any(|e| e.message.starts_with("expected a language")) =>
                {
                    nitride_prepare::read_workspace_in(&source, &read, &exists, registry.natives())
                        .errors
                }
                Err(errors) => errors,
            };
            errors
                .into_iter()
                .filter(|e| same_file(Path::new(&e.path), path))
                .map(|e| problem(e.span.map(|v| v as u32), e.message))
                .collect()
        }
    };
    Analysis {
        group: None,
        timings: AnalysisTimings::default(),
        snapshot: None,
        lines,
        tree: Some(Tree::new(Grammar::Project, &parsed.tree)),
        problems,
        declarations: vec![],
        outline: nitride_prepare::project_outline(&source).unwrap_or_default(),
        index: SymbolIndex::default(),
        values: vec![],
        repairs: vec![],
        roles: project_roles(),
        header: vec![],
    }
}

/// A catalog file: problems of every language that lists it (or of the file
/// alone), and the catalog frontend's tree for structure and colour.
fn catalog(
    registry: &Registry,
    path: &Path,
    text: &str,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Analysis {
    let lines = LineIndex::new(text);
    let parsed = parse_recovering(
        nitride_prepare::catalog_language(),
        text,
        Limits::default(),
        RecoveryOptions::default(),
    );
    let mut reported: Vec<(PrepareError, u8)> = Vec::new();
    let mut users = registry.using_catalog(path).peekable();
    if users.peek().is_some() {
        for state in users {
            reported.extend(state.errors.iter().map(|e| (e.clone(), 1)));
        }
    } else {
        let source = Source {
            path: path.to_string_lossy().into_owned(),
            text: open(path).unwrap_or_else(|| text.to_owned()),
        };
        if let Err(error) = nitride_prepare::catalog(std::slice::from_ref(&source)) {
            reported.push((error, 1));
        }
    }
    let source = Source {
        path: path.to_string_lossy().into_owned(),
        text: text.to_owned(),
    };
    Analysis {
        group: None,
        timings: AnalysisTimings::default(),
        snapshot: None,
        lines,
        tree: Some(Tree::new(Grammar::Catalog, &parsed.tree)),
        problems: in_file(reported, path),
        declarations: vec![],
        outline: nitride_prepare::catalog_outline(&source).unwrap_or_default(),
        index: SymbolIndex::default(),
        values: vec![],
        repairs: vec![],
        roles: catalog_roles(),
        header: vec![],
    }
}

/// A binding file: checked against the catalogs of every language that lists
/// it; a file no language lists is only parsed, and says so.
fn binding(
    registry: &Registry,
    path: &Path,
    text: &str,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Analysis {
    let lines = LineIndex::new(text);
    let parsed = parse_recovering(
        nitride_prepare::binding_language(),
        text,
        Limits::default(),
        RecoveryOptions::default(),
    );
    let source = Source {
        path: path.to_string_lossy().into_owned(),
        text: text.to_owned(),
    };
    let read = |p: &Path| open(p).or_else(|| std::fs::read_to_string(p).ok());
    let mut reported: Vec<(PrepareError, u8)> = Vec::new();
    let mut users = registry.using_binding(path).peekable();
    if users.peek().is_none() {
        if let Err(error) = nitride_prepare::binding_syntax(&source) {
            reported.push((error, 1));
        } else {
            let end = text.len().min(1);
            reported.push((
                PrepareError {
                    path: source.path.clone(),
                    span: [0, end],
                    line: 1,
                    column: 1,
                    message: "no language lists this binding".into(),
                    project: false,
                    code: None,
                },
                2,
            ));
        }
    }
    for state in users {
        let catalogs: Vec<Source> = state
            .entry
            .catalogs
            .iter()
            .filter_map(|c| {
                Some(Source {
                    path: c.to_string_lossy().into_owned(),
                    text: read(c)?,
                })
            })
            .collect();
        // Catalog problems are the catalog's own to report.
        if let Ok(catalog) = nitride_prepare::catalog(&catalogs)
            && let Err(error) =
                nitride_prepare::bindings(std::slice::from_ref(&source), &catalog.value)
        {
            reported.push((error, 1));
        }
    }
    Analysis {
        group: None,
        timings: AnalysisTimings::default(),
        snapshot: None,
        lines,
        tree: Some(Tree::new(Grammar::Binding, &parsed.tree)),
        problems: in_file(reported, path),
        declarations: vec![],
        outline: nitride_prepare::binding_outline(&source).unwrap_or_default(),
        index: SymbolIndex::default(),
        values: vec![],
        repairs: vec![],
        roles: binding_roles(),
        header: vec![],
    }
}

/// Prepares a grammar no manifest lists, starting at its first syntax rule.
fn standalone(
    source: &Source,
    natives: &nitride_core::natives::Natives,
) -> Result<Vec<PrepareError>, Vec<PrepareError>> {
    let outline = nitride_prepare::grammar_outline(source).map_err(|e| vec![e])?;
    let start = outline
        .iter()
        .find_map(|m| {
            m.children
                .iter()
                .find(|c| c.kind == "syntax" || c.kind == "extensible")
                .map(|c| format!("{}.{}", m.name, c.name))
        })
        .unwrap_or_default();
    if start.is_empty() {
        return Ok(vec![]);
    }
    nitride_prepare::catalog(&[])
        .map_err(|e| vec![e])?
        .prepare_tolerant_all_in(std::slice::from_ref(source), &start, natives)
        .map(|p| p.warnings)
}

/// Canonical embedded grammar inspection, with no physical source ownership.
pub fn library(uri: &str, text: &str) -> Analysis {
    let parsed = parse_recovering(
        nitride_prepare::grammar_language(),
        text,
        Limits::default(),
        RecoveryOptions::default(),
    );
    let source = Source {
        path: uri.into(),
        text: text.into(),
    };
    Analysis {
        tree: Some(Tree::new(Grammar::Frontend, &parsed.tree)),
        outline: nitride_prepare::grammar_outline(&source).unwrap_or_default(),
        roles: frontend_roles(),
        ..empty(text)
    }
}
