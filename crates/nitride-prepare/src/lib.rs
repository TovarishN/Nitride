//! Build-time preparation of the explicitly admitted Nitrogen grammar subset.
#[rustfmt::skip]
mod grammar_seed;
#[rustfmt::skip]
mod catalog_seed;
#[rustfmt::skip]
mod binding_seed;
pub mod authoring;
mod binding;
mod catalog;
mod functions;
mod lexical;
mod libraries;
mod literal;
mod normalize;
mod nproj;
mod parser;
mod project;
pub use libraries::{
    LibraryReference, ResolvedLibrary, apply_libraries, library_metadata, library_sources,
    resolve_libraries,
};
pub mod projection;
#[rustfmt::skip]
mod project_seed;
pub use nitride_stdlib as stdlib;
pub use nproj::{
    FormatIndent, NitrogenSection, ProjectLanguage, ProjectReference, ProjectWorkspace,
    read_language, read_language_in, read_language_with, read_workspace, read_workspace_in,
    snapshot,
};
pub use project::{
    DiskProjectReader, PreparedProject, ProjectReader, apply_format_indent, apply_trivia,
    prepare_project, prepare_project_in, prepare_project_with, write_prepared,
};

use nitride_core::natives::Natives;
use serde_json::Value;
use std::fmt;

#[derive(Clone, Debug)]
pub struct Source {
    pub path: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct PrepareError {
    pub path: String,
    pub span: [usize; 2],
    pub line: usize,
    pub column: usize,
    pub message: String,
    /// The error concerns the project inputs (start rule, catalog, mode or
    /// profile) rather than a place in a grammar; `path` is then only the
    /// first grammar, or the manifest that failed to read.
    pub project: bool,
    /// Nitrogen's diagnostic code, where this problem has one (`NGR0163`).
    pub code: Option<String>,
}

impl Source {
    fn error(&self, span: [usize; 2], message: impl Into<String>) -> PrepareError {
        let prefix = &self.text[..span[0]];
        PrepareError {
            path: self.path.clone(),
            span,
            line: prefix.bytes().filter(|b| *b == b'\n').count() + 1,
            column: prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1,
            message: message.into(),
            project: false,
            code: None,
        }
    }
    /// An error with Nitrogen's diagnostic `code`.
    pub(crate) fn coded(
        &self,
        span: [usize; 2],
        code: &str,
        message: impl Into<String>,
    ) -> PrepareError {
        PrepareError {
            code: Some(code.into()),
            ..self.error(span, message)
        }
    }
    /// An error about the project inputs, reported against this source.
    fn project_error(&self, message: impl Into<String>) -> PrepareError {
        self.project_error_at([0, 0], message)
    }
    /// An error about the project inputs at `span` of this source.
    fn project_error_at(&self, span: [usize; 2], message: impl Into<String>) -> PrepareError {
        PrepareError {
            project: true,
            ..self.error(span, message)
        }
    }
}

impl fmt::Display for PrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{} [{}..{}]: {}",
            self.path, self.line, self.column, self.span[0], self.span[1], self.message
        )
    }
}
impl std::error::Error for PrepareError {}

pub fn prepare_sources(
    sources: &[Source],
    catalog: &str,
    start: &str,
    mode: &str,
) -> Result<Value, PrepareError> {
    normalize::prepare(
        sources,
        catalog,
        start,
        mode,
        false,
        &nitride_core::natives::Natives::NONE,
        &|_| Ok(()),
    )
    .map(|p| p.data)
    .map_err(first)
}

/// The first of the errors a preparation collected: the one it would have
/// stopped at.
fn first(errors: Vec<PrepareError>) -> PrepareError {
    errors
        .into_iter()
        .next()
        .expect("a failed preparation has an error")
}

/// A prepared language with what tolerant preparation skipped and the
/// grammar's `declares` clauses, which syntax-only output omits.
#[derive(Debug)]
pub struct Prepared {
    pub data: Value,
    pub warnings: Vec<PrepareError>,
    pub declarations: Vec<Declaration>,
    pub references: Vec<ReferenceClause>,
}

/// One `declares` clause: the qualified rule, its name field and symbol kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub rule: String,
    pub field: String,
    pub kinds: Vec<String>,
}

/// Strict preparation that also returns the grammar's declarations.
pub fn prepare_sources_detailed(
    sources: &[Source],
    catalog: &str,
    start: &str,
    mode: &str,
) -> Result<Prepared, PrepareError> {
    normalize::prepare(
        sources,
        catalog,
        start,
        mode,
        false,
        &nitride_core::natives::Natives::NONE,
        &|_| Ok(()),
    )
    .map_err(first)
}

/// One `references` clause: the qualified rule, its name field and symbol kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceClause {
    pub rule: String,
    pub field: String,
    pub kinds: Vec<String>,
}

/// A rule or module name used in a grammar file, and the module it is used in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarReference {
    /// "rule" or "module"; "member" (a catalog type, operation or overload),
    /// "catalog" (a catalog module) or "builtin" (a built-in name a catalog
    /// defines); in catalogs also "field", named `Rule.Field`.
    pub kind: &'static str,
    pub name: String,
    pub span: [usize; 2],
    pub module: String,
}

/// A host handler a catalog member names, as in `= host add;`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostHandler {
    /// "operation" or "value".
    pub kind: &'static str,
    pub name: String,
    pub span: [usize; 2],
}

/// A name bound inside one member of a grammar file, with every use within
/// its scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarLocal {
    /// The kind of binder, e.g. "parameter", "let binding" or "field".
    pub kind: &'static str,
    pub name: String,
    /// The binder as written, e.g. `Value: Expr`.
    pub detail: String,
    /// Where the name is bound; a label may bind it more than once.
    pub definitions: Vec<[usize; 2]>,
    /// The span of each use, excluding a quote placeholder's leading `$`.
    pub uses: Vec<[usize; 2]>,
}

/// The local names of a grammar file and their uses.
pub fn grammar_locals(source: &Source) -> Result<Vec<GrammarLocal>, PrepareError> {
    parser::locals(source)
}

/// Whether a grammar file parses as written. The outline and references of a
/// file that does not are taken from its undamaged lines.
pub fn grammar_parses(source: &Source) -> bool {
    parser::parses(source)
}

/// Every rule and module name a grammar file uses: element references,
/// `extend` targets and function calls, `using` and rule qualifiers.
pub fn grammar_references(source: &Source) -> Result<Vec<GrammarReference>, PrepareError> {
    parser::references(source)
}

/// Syntax-mode preparation for editors: Nitrogen's C# semantic members are
/// skipped, each reported as a warning, and the parser is still built.
pub fn prepare_sources_tolerant(
    sources: &[Source],
    catalog: &str,
    start: &str,
) -> Result<Prepared, PrepareError> {
    prepare_sources_tolerant_all(sources, catalog, start).map_err(first)
}

/// `prepare_sources_tolerant`, reporting every independent error.
pub fn prepare_sources_tolerant_all(
    sources: &[Source],
    catalog: &str,
    start: &str,
) -> Result<Prepared, Vec<PrepareError>> {
    normalize::prepare(
        sources,
        catalog,
        start,
        "syntax",
        true,
        &nitride_core::natives::Natives::NONE,
        &|_| Ok(()),
    )
}

/// The compiled grammar frontend, a syntax-only language for `.ngr` files.
pub fn grammar_language() -> &'static nitride_core::Language<'static> {
    &grammar_seed::LANGUAGE
}

/// A signed grammar's `language Name { ... }` declaration: the settings
/// Nitride uses (start rule, further grammars, file extensions). The C#-side
/// settings (namespace, sources, usings, tokens, types) are read and ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageDeclaration {
    pub name: String,
    pub name_span: [usize; 2],
    pub span: [usize; 2],
    pub start: Option<String>,
    pub grammars: Vec<String>,
    pub extensions: Vec<String>,
}

/// The language a grammar declares, if any; `source` has its signature masked.
pub fn language_declaration(source: &Source) -> Result<Option<LanguageDeclaration>, PrepareError> {
    parser::language_declaration(source)
}

/// The catalog JSON of a project's `.ncatalog` sources: their modules are
/// resolved against each other (`using`) and merged in source order. No
/// sources give the empty catalog of a syntax-only profile.
pub fn catalogs(sources: &[Source]) -> Result<Value, PrepareError> {
    catalog(sources).map(|c| c.value)
}

/// The bindings of a project's `.nbind` sources, checked against its lowered
/// catalog (`Catalog::value`).
pub fn bindings(sources: &[Source], catalog: &Value) -> Result<Value, PrepareError> {
    binding::lower(sources, catalog)
}

/// Whether a binding file parses as written.
pub fn binding_parses(source: &Source) -> bool {
    binding::parses(source)
}

/// A binding file's syntax error, if it has one.
pub fn binding_syntax(source: &Source) -> Result<(), PrepareError> {
    binding::syntax_error(source)
}

/// The bindings a binding file declares, by interface name.
pub fn binding_outline(source: &Source) -> Result<Vec<GrammarItem>, PrepareError> {
    binding::outline(source)
}

/// The compiled binding frontend, a syntax-only language for `.nbind` files.
pub fn binding_language() -> &'static nitride_core::Language<'static> {
    &binding_seed::LANGUAGE
}

/// A project's lowered catalogs: the JSON value codegen reads, its compact
/// text (what `catalog_hash` hashes), and the grammar names it uses.
pub struct Catalog {
    pub value: Value,
    pub json: String,
    sources: Vec<Source>,
    uses: Vec<catalog::Use>,
}

/// Parses, resolves and merges a project's `.ncatalog` sources.
pub fn catalog(sources: &[Source]) -> Result<Catalog, PrepareError> {
    let (value, uses) = catalog::lower(sources)?;
    Ok(Catalog {
        json: value.to_string(),
        value,
        sources: sources.to_vec(),
        uses,
    })
}

impl Catalog {
    /// Strict preparation of `sources` with this catalog.
    pub fn prepare(
        &self,
        sources: &[Source],
        start: &str,
        mode: &str,
    ) -> Result<Prepared, PrepareError> {
        self.prepare_all(sources, start, mode).map_err(first)
    }
    /// Tolerant syntax-mode preparation of `sources` with this catalog.
    pub fn prepare_tolerant(
        &self,
        sources: &[Source],
        start: &str,
    ) -> Result<Prepared, PrepareError> {
        self.prepare_tolerant_all(sources, start).map_err(first)
    }
    /// `prepare`, reporting every independent error (never none) rather
    /// than the first: each grammar member and rule is checked on its own.
    pub fn prepare_all(
        &self,
        sources: &[Source],
        start: &str,
        mode: &str,
    ) -> Result<Prepared, Vec<PrepareError>> {
        self.prepare_all_in(sources, start, mode, &nitride_core::natives::Natives::NONE)
    }
    /// `prepare_all`, with the host functions of `natives`.
    pub fn prepare_all_in(
        &self,
        sources: &[Source],
        start: &str,
        mode: &str,
        natives: &Natives,
    ) -> Result<Prepared, Vec<PrepareError>> {
        normalize::prepare(sources, &self.json, start, mode, false, natives, &|d| {
            self.check(d)
        })
    }
    /// `prepare_tolerant`, reporting every independent error.
    pub fn prepare_tolerant_all(
        &self,
        sources: &[Source],
        start: &str,
    ) -> Result<Prepared, Vec<PrepareError>> {
        self.prepare_tolerant_all_in(sources, start, &nitride_core::natives::Natives::NONE)
    }
    /// `prepare_tolerant_all`, with the host functions of `natives`.
    pub fn prepare_tolerant_all_in(
        &self,
        sources: &[Source],
        start: &str,
        natives: &Natives,
    ) -> Result<Prepared, Vec<PrepareError>> {
        normalize::prepare(sources, &self.json, start, "syntax", true, natives, &|d| {
            self.check(d)
        })
    }
    /// Every grammar rule and field the catalog names exists in the prepared
    /// language `data`; an error points at the catalog.
    fn check(&self, data: &Value) -> Result<(), PrepareError> {
        let rules = data["rules"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        for used in &self.uses {
            let source = &self.sources[used.source];
            let Some(rule) = rules.iter().find(|r| r["name"] == used.rule.as_str()) else {
                return Err(
                    source.error(used.span, format!("unknown grammar rule '{}'", used.rule))
                );
            };
            if let Some(field) = &used.field {
                let mut found = Vec::new();
                expr_labels(&rule["expr"], &mut found);
                if !found.contains(&field.as_str()) {
                    return Err(
                        source.error(used.span, format!("'{}' has no field '{field}'", used.rule))
                    );
                }
            }
        }
        Ok(())
    }
}

/// Whether a catalog file parses as written.
pub fn catalog_parses(source: &Source) -> bool {
    catalog::parses(source)
}

/// The catalog modules of one file and the types, operations, overloads and
/// built-ins they declare (kinds "catalog", "type", "operation", "overload"
/// and "builtin").
pub fn catalog_outline(source: &Source) -> Result<Vec<GrammarItem>, PrepareError> {
    catalog::outline(source)
}

/// Every name a catalog file uses (kinds "catalog", "member", "rule",
/// "module" and "field").
pub fn catalog_references(source: &Source) -> Result<Vec<GrammarReference>, PrepareError> {
    catalog::references(source)
}

/// The host handlers a catalog file names (`host add`).
pub fn catalog_handlers(source: &Source) -> Result<Vec<HostHandler>, PrepareError> {
    catalog::handlers(source)
}

/// The compiled catalog frontend, a syntax-only language for `.ncatalog` files.
pub fn catalog_language() -> &'static nitride_core::Language<'static> {
    &catalog_seed::LANGUAGE
}

/// The compiled project frontend, a syntax-only language for `.nproj` files.
pub fn project_language() -> &'static nitride_core::Language<'static> {
    &project_seed::LANGUAGE
}

/// The language or workspace a `.nproj` file declares.
pub fn project_outline(source: &Source) -> Result<Vec<GrammarItem>, PrepareError> {
    nproj::outline(source)
}

/// Every file, include folder and start rule a `.nproj` file names.
pub fn project_references(source: &Source) -> Result<Vec<ProjectReference>, PrepareError> {
    nproj::references(source)
}

/// A declaration in a grammar file's outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarItem {
    /// "language", "module", "syntax", "token", "extensible", "extend",
    /// "alternative", "function" or "helper".
    pub kind: &'static str,
    pub name: String,
    pub span: [usize; 2],
    pub name_span: [usize; 2],
    pub children: Vec<GrammarItem>,
}

/// The modules of one grammar file and the members they declare.
pub fn grammar_outline(source: &Source) -> Result<Vec<GrammarItem>, PrepareError> {
    parser::outline(source)
}

/// The field labels anywhere within a prepared expression.
pub(crate) fn expr_labels<'a>(e: &'a Value, found: &mut Vec<&'a str>) {
    if let Some(label) = e["label"].as_str() {
        found.push(label);
    }
    match e {
        Value::Array(items) => items.iter().for_each(|i| expr_labels(i, found)),
        Value::Object(map) => map.values().for_each(|v| expr_labels(v, found)),
        _ => {}
    }
}
