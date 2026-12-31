//! Explicit ordered typed program membership and file-local semantic results.
use crate::{
    analysis::{self, Analysis, Problem},
    registry::Registry,
};
use nitride_codegen::ProgramSource;
use nitride_core::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) fn config_path(registry: &Registry) -> Option<PathBuf> {
    let manifest = registry
        .workspace_manifest
        .as_ref()
        .or_else(|| registry.manifests().first().map(|m| &m.path))?;
    Some(manifest.parent()?.join("nitride.program.json"))
}

fn read_paths(
    config: &Path,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Result<Option<Vec<PathBuf>>, String> {
    let Some(text) = open(config).or_else(|| std::fs::read_to_string(config).ok()) else {
        return Ok(None);
    };
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let entries = value["files"]
        .as_array()
        .filter(|files| !files.is_empty())
        .ok_or("files must be a nonempty ordered array")?;
    let root = config
        .parent()
        .ok_or("missing program root")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for entry in entries {
        let path = Path::new(entry.as_str().ok_or("program file must be a string")?);
        if path.is_absolute() {
            return Err("program file must be relative".into());
        }
        let path = root
            .join(path)
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if !path.starts_with(&root) || !path.is_file() || files.contains(&path) {
            return Err(format!(
                "invalid or duplicate program member {}",
                path.display()
            ));
        }
        files.push(path);
    }
    Ok(Some(files))
}

pub(crate) fn members(
    registry: &Registry,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Option<Vec<PathBuf>> {
    read_paths(&config_path(registry)?, open).ok().flatten()
}

pub(crate) struct Group {
    pub member: usize,
    pub data: Arc<ProgramData>,
}

impl std::ops::Deref for Group {
    type Target = ProgramData;
    fn deref(&self) -> &ProgramData {
        &self.data
    }
}

pub(crate) struct ProgramData {
    pub source: ProgramSource,
    pub files: Vec<PathBuf>,
    pub joined: Box<Analysis>,
    loaded: Arc<crate::registry::Loaded>,
    originals: Vec<String>,
    config: PathBuf,
    config_text: String,
    hints: std::sync::OnceLock<Vec<crate::values::ValueHint>>,
    snapshot: Option<nitride_codegen::RuntimeSnapshot>,
    valid_members: bool,
}

pub(crate) fn analyze(
    registry: &Registry,
    path: &Path,
    text: &str,
    open: &dyn Fn(&Path) -> Option<String>,
) -> Option<Analysis> {
    let config = config_path(registry)?;
    if crate::registry::same_file(path, &config) {
        let mut result = analysis::empty(text);
        match read_paths(&config, &|p| {
            if crate::registry::same_file(p, &config) {
                Some(text.to_owned())
            } else {
                open(p)
            }
        }) {
            Err(message) => result.problems.push(problem(message)),
            Ok(Some(files)) => {
                let mut identity = None;
                for file in files {
                    let loaded = registry
                        .workspace_language(&file)
                        .and_then(|state| state.current.as_ref());
                    if let Some(loaded) =
                        loaded.filter(|l| l.language.language().profile != Profile::SyntaxOnly)
                    {
                        if identity.is_none() {
                            identity = Some(loaded);
                        }
                        if identity.is_some_and(|first| Arc::ptr_eq(first, loaded)) {
                            continue;
                        }
                    }
                    result.problems.push(problem(
                        "program members must use the same typed language".into(),
                    ));
                    break;
                }
            }
            Ok(None) => {}
        }
        return Some(result);
    }
    let config_text = open(&config).or_else(|| std::fs::read_to_string(&config).ok())?;
    let files = read_paths(&config, &|p| {
        if crate::registry::same_file(p, &config) {
            Some(config_text.clone())
        } else {
            open(p)
        }
    })
    .ok()
    .flatten()?;
    let member = files
        .iter()
        .position(|file| crate::registry::same_file(file, path))?;
    let state = registry.workspace_language(path)?;
    let loaded = state.current.clone()?;
    let language = loaded.language.language();
    let limits = Limits::default();
    let local_start = std::time::Instant::now();
    let local = parse_recovering(language, text, limits, RecoveryOptions::default());
    let local_parse = local_start.elapsed().as_nanos();
    let mut result = analysis::program_analysis(
        loaded.clone(),
        text,
        &local.tree,
        &local.diagnostics,
        RecoveredAnalysis {
            program: None,
            diagnostics: vec![],
        },
        None,
        false,
    );
    result.timings.parse_ns = local_parse;
    // Several editor documents can request the same program revision.
    // Share its completed joined check while retaining each local syntax tree.
    let cached = registry
        .program_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(data) = cached.as_ref().filter(|data| {
        files.len() > 1
            && Arc::ptr_eq(&data.loaded, &loaded)
            && files.iter().all(|file| {
                registry
                    .workspace_language(file)
                    .and_then(|state| state.current.as_ref())
                    .is_some_and(|other| Arc::ptr_eq(other, &loaded))
            })
            && data.files == files
            && data.config_text == config_text
            && data.current(&|p| {
                if crate::registry::same_file(p, path) {
                    Some(text.to_owned())
                } else {
                    open(p)
                }
            })
    }) {
        if result.problems.is_empty() {
            if let Err(error) = parse_with_options(
                language,
                text,
                limits,
                ParseOptions {
                    strict_comments: true,
                    ..ParseOptions::default()
                },
            ) {
                result.problems.push(Problem {
                    span: error.span,
                    severity: 1,
                    message: error.message,
                    code: error.code.map(String::from),
                });
            }
        }
        result.timings.group_reused = true;
        return Some(project(result, data.clone(), member));
    }

    let parse_start = std::time::Instant::now();
    let mut parts = Vec::new();
    let mut originals = Vec::new();
    let mut valid_members = true;
    for (i, file) in files.iter().enumerate() {
        let Some(other) = registry
            .workspace_language(file)
            .and_then(|state| state.current.as_ref())
        else {
            result
                .problems
                .push(problem(format!("no language for {}", file.display())));
            return Some(result);
        };
        if !Arc::ptr_eq(&loaded, other) || language.profile == Profile::SyntaxOnly {
            result.problems.push(problem(
                "program members must use the same typed language".into(),
            ));
            return Some(result);
        }
        let source = if i == member {
            text.to_owned()
        } else {
            match open(file).or_else(|| std::fs::read_to_string(file).ok()) {
                Some(source) => source,
                None => {
                    result
                        .problems
                        .push(problem(format!("cannot read {}", file.display())));
                    return Some(result);
                }
            }
        };
        originals.push(source.clone());
        // Do not let a damaged member consume the next file's syntax.
        // Preserve byte positions for valid members, and report local recovery
        // for the damaged member.
        let valid = parse_with_options(
            language,
            &source,
            limits,
            ParseOptions {
                strict_comments: true,
                ..ParseOptions::default()
            },
        );
        if let Err(error) = valid {
            valid_members = false;
            if i == member && result.problems.is_empty() {
                result.problems.push(Problem {
                    span: error.span,
                    severity: 1,
                    message: error.message,
                    code: error.code.map(String::from),
                });
            }
            parts.push(
                String::from_utf8(
                    source
                        .bytes()
                        .map(|b| if b == b'\n' || b == b'\r' { b } else { b' ' })
                        .collect(),
                )
                .unwrap(),
            );
        } else {
            parts.push(source);
        }
    }
    let map = match ProgramSource::join(&parts.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(map) => map,
        Err(message) => {
            result.problems.push(problem(message));
            return Some(result);
        }
    };
    // The existing owning snapshot API already verifies a source edit and
    // tracks declaration/binding/overload dependencies. Reuse it for the
    // joined source only when member order, configuration and language match.
    // The original flat path remains the conservative fallback.
    let previous = cached.as_ref().filter(|data| {
        Arc::ptr_eq(&data.loaded, &loaded) && data.files == files && data.config_text == config_text
    });
    let candidate = previous.and_then(|data| data.snapshot.as_ref().map(|old| (data, old)));
    let snapshot = (files.len() > 1).then(|| match candidate {
        Some((data, old)) => match crate::document::difference(data.source.text(), map.text()) {
            Some(edit) => old.edit(&edit, limits),
            None => Ok(old.clone()),
        },
        None => nitride_codegen::RuntimeSnapshot::parse(
            loaded.language.clone(),
            map.text(),
            limits,
            SnapshotMode::Recovering(RecoveryOptions::default()),
        ),
    });
    let mut retained_snapshot = None;
    let mut joined = None;
    if let Some(Ok(snapshot)) = snapshot {
        let diagnostics = snapshot.diagnostics();
        let parse_elapsed = parse_start.elapsed().as_nanos();
        if let Ok((analysis, timings, editor_ns)) =
            snapshot.with_editor_analysis_timed(limits, |tree, checked, timings| {
                let editor_start = std::time::Instant::now();
                let analysis = analysis::program_analysis(
                    loaded.clone(),
                    map.text(),
                    tree,
                    &diagnostics,
                    checked,
                    None,
                    false,
                );
                (analysis, timings, editor_start.elapsed().as_nanos())
            })
        {
            result.timings.parse_ns += parse_elapsed;
            result.timings.materialize_ns += timings.materialize_ns;
            result.timings.semantic_ns = timings.semantic_ns;
            result.timings.editor_ns = editor_ns;
            joined = Some(analysis);
            retained_snapshot = Some(snapshot);
        }
    }
    if cancellation_requested() {
        return None;
    }
    let joined = joined.unwrap_or_else(|| {
        let parsed = parse_recovering(language, map.text(), limits, RecoveryOptions::default());
        result.timings.parse_ns += parse_start.elapsed().as_nanos();
        let semantic_start = std::time::Instant::now();
        let checked = compile_recovering(language, &parsed, limits);
        result.timings.semantic_ns = semantic_start.elapsed().as_nanos();
        let editor_start = std::time::Instant::now();
        let joined = analysis::program_analysis(
            loaded.clone(),
            map.text(),
            &parsed.tree,
            &parsed.diagnostics,
            checked,
            None,
            false,
        );
        result.timings.editor_ns = editor_start.elapsed().as_nanos();
        joined
    });
    result.timings.index_ns += joined.timings.index_ns;
    let data = Arc::new(ProgramData {
        source: map,
        files,
        joined: Box::new(joined),
        loaded,
        originals,
        config,
        config_text,
        hints: std::sync::OnceLock::new(),
        snapshot: retained_snapshot,
        valid_members,
    });
    if cancellation_requested() {
        return None;
    }
    if data.files.len() > 1 {
        *registry
            .program_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(data.clone());
    }
    Some(project(result, data, member))
}

fn project(mut result: Analysis, data: Arc<ProgramData>, member: usize) -> Analysis {
    for p in &data.joined.problems {
        if let Some((file, span)) = data.source.locate(p.span) {
            if file == member {
                let mut p = p.clone();
                p.span = span;
                if !result.problems.contains(&p) {
                    result.problems.push(p);
                }
            }
        }
    }
    result.group = Some(Box::new(Group { member, data }));
    result
}

fn problem(message: String) -> Problem {
    Problem {
        span: [0, 0],
        severity: 1,
        message,
        code: Some("program".into()),
    }
}

impl ProgramData {
    // A masked invalid member was excluded from the joined analysis. Never
    // use that partial program for edits or evaluation.
    fn complete(&self) -> bool {
        self.valid_members && self.joined.problems.iter().all(|p| p.severity != 1)
    }

    /// Compute only closed pure builtin expressions, on demand, once per
    /// joined revision. Runtime inputs and time-dependent or external host
    /// bindings have no editor snapshot and must never be invented.
    fn value_hints(&self) -> Option<&[crate::values::ValueHint]> {
        if !self.complete() || !self.loaded.components.is_empty() {
            return None;
        }
        if let Some(hints) = self.hints.get() {
            return Some(hints);
        }
        let language = self.loaded.language.language();
        let limits = Limits::default();
        let parsed = parse_with_options(
            language,
            self.source.text(),
            limits,
            ParseOptions {
                strict_comments: true,
                ..ParseOptions::default()
            },
        )
        .ok()?;
        let program = compile(language, &parsed, limits).ok()?;
        let admitted = program.nodes.iter().all(|node| match &node.kind {
            HirKind::Builtin(builtin) => host::value(builtin.handler)
                .is_some_and(|v| matches!(v.read, host::Read::Constant(_))),
            HirKind::Operation { operation, .. } => language
                .handlers
                .get(*operation as usize)
                .is_some_and(|handler| host::operation(handler).is_some()),
            _ => true,
        });
        if !admitted {
            return None;
        }
        let (hints, _) = crate::values::compute(&program, &self.loaded, self.source.text(), None);
        if cancellation_requested() {
            return None;
        }
        let _ = self.hints.set(hints);
        self.hints.get().map(Vec::as_slice)
    }

    pub(crate) fn current(&self, open: &dyn Fn(&Path) -> Option<String>) -> bool {
        let read = |file: &Path| open(file).or_else(|| std::fs::read_to_string(file).ok());
        read(&self.config).as_deref() == Some(self.config_text.as_str())
            && self
                .files
                .iter()
                .zip(&self.originals)
                .all(|(file, text)| read(file).as_deref() == Some(text.as_str()))
    }
}

impl Group {
    fn span(&self, range: &serde_json::Value) -> Option<[u32; 2]> {
        let position = |key: &str| {
            let at = &range[key];
            self.joined.lines.checked_offset(
                at["line"].as_u64()?.try_into().ok()?,
                at["character"].as_u64()?.try_into().ok()?,
            )
        };
        Some([position("start")?, position("end")?])
    }

    fn location(
        &self,
        span: [u32; 2],
        uri_of: &dyn Fn(&Path) -> String,
        locations: &mut HashMap<usize, (crate::lines::LineIndex, String)>,
    ) -> Option<serde_json::Value> {
        let (file, local) = self.source.locate(span)?;
        let [start, end] = self.source.range(file)?;
        // A references request can return thousands of locations in a member.
        // Construct its UTF-16 line table and URI at most once per request.
        let (lines, uri) = locations.entry(file).or_insert_with(|| {
            (
                crate::lines::LineIndex::new(&self.source.text()[start as usize..end as usize]),
                uri_of(&self.files[file]),
            )
        });
        Some(serde_json::json!({"uri":uri,"range":crate::server::range(lines,local)}))
    }

    /// Reparse every changed member and the complete joined source. Compare
    /// resolved declaration identities and all references after translating
    /// the old spans through the rename edits. Refuse on any missing or
    /// captured reference, syntax/type failure, or partial source.
    fn rename(
        &self,
        target: usize,
        name: &str,
        uri_of: &dyn Fn(&Path) -> String,
    ) -> Option<serde_json::Value> {
        use serde_json::{Value, json};
        let index = &self.joined.index;
        if !self.complete() || !crate::navigation::identifier(name) {
            return None;
        }
        let definition = index.definitions.get(target)?;
        if index
            .definitions
            .iter()
            .enumerate()
            .any(|(i, d)| i != target && d.name == name)
            || index.builtins.iter().any(|b| b.name == name)
        {
            return None;
        }
        let occurrences = index.occurrences(target);
        let mut parts = self.originals.clone();
        let mut changes = serde_json::Map::new();
        let mut locations = HashMap::new();
        let mut edits = Vec::new();
        // LSP edits are in original coordinates; apply in reverse byte order.
        for (span, _) in occurrences.iter().rev() {
            let (file, local) = self.source.locate(*span)?;
            if parts[file].get(local[0] as usize..local[1] as usize)? != definition.name {
                return None;
            }
            parts[file].replace_range(local[0] as usize..local[1] as usize, name);
            let location = self.location(*span, uri_of, &mut locations)?;
            let uri = location["uri"].as_str()?.to_owned();
            changes
                .entry(uri)
                .or_insert_with(|| json!([]))
                .as_array_mut()?
                .push(json!({"range": location["range"], "newText": name}));
            edits.push(*span);
        }
        edits.reverse();
        if edits.windows(2).any(|pair| pair[0][1] > pair[1][0]) {
            return None;
        }
        let mut deltas = vec![0i64];
        for edit in &edits {
            deltas.push(deltas.last()? + name.len() as i64 - (edit[1] - edit[0]) as i64);
        }
        let translate = |span: [u32; 2]| -> Option<[u32; 2]> {
            let point = |point: u32| -> Option<u32> {
                let i = edits.partition_point(|edit| edit[1] <= point);
                (i64::from(point) + deltas[i]).try_into().ok()
            };
            Some([point(span[0])?, point(span[1])?])
        };
        let language = self.loaded.language.language();
        let limits = Limits::default();
        let options = ParseOptions {
            strict_comments: true,
            ..ParseOptions::default()
        };
        for part in &parts {
            parse_with_options(language, part, limits, options).ok()?;
        }
        let joined =
            ProgramSource::join(&parts.iter().map(String::as_str).collect::<Vec<_>>()).ok()?;
        let tree = parse_with_options(language, joined.text(), limits, options).ok()?;
        let checked = compile(language, &tree, limits).ok()?;
        let declared = analysis::declared_names(&self.loaded, &tree);
        let after = crate::index::SymbolIndex::typed(&declared, &checked);
        if after.definitions.len() != index.definitions.len()
            || after.references.len() != index.references.len()
            || after.builtins.len() != index.builtins.len()
        {
            return None;
        }
        for (i, (old, new)) in index.definitions.iter().zip(&after.definitions).enumerate() {
            if new.name != if i == target { name } else { &old.name }
                || new.kind != old.kind
                || new.ty != old.ty
                || new.name_span != translate(old.name_span)?
            {
                return None;
            }
        }
        for (old, new) in index.references.iter().zip(&after.references) {
            if old.target != new.target || new.span != translate(old.span)? {
                return None;
            }
        }
        for (old, new) in index.builtins.iter().zip(&after.builtins) {
            if old.kind != new.kind || old.name != new.name || new.span != translate(old.span)? {
                return None;
            }
        }
        if cancellation_requested() {
            return None;
        }
        Some(json!({"changes": Value::Object(changes)}))
    }

    pub(crate) fn request(
        &self,
        analysis: &Analysis,
        method: &str,
        params: &serde_json::Value,
        uri_of: &dyn Fn(&Path) -> String,
        links: bool,
    ) -> Option<serde_json::Value> {
        use crate::index::Target;
        use serde_json::{Value, json};
        let base = self.source.range(self.member)?[0];
        let offset = analysis.lines.offset(
            params["position"]["line"].as_u64().unwrap_or(0) as u32,
            params["position"]["character"].as_u64().unwrap_or(0) as u32,
        );
        let global = base + offset;
        let index = &self.joined.index;
        let mut locations = HashMap::new();
        match method {
            "textDocument/completion" => Some(crate::completion::items_with_definitions(
                analysis,
                offset,
                None,
                &index.definitions,
                base,
            )),
            "textDocument/hover" => {
                let mut hover = crate::navigation::hover(&self.joined, global, None);
                if let Some(span) = self.span(&hover["range"]) {
                    let Some((file, local)) = self.source.locate(span) else {
                        return Some(Value::Null);
                    };
                    if file != self.member {
                        return Some(Value::Null);
                    }
                    hover["range"] = crate::server::range(&analysis.lines, local);
                }
                Some(hover)
            }
            "textDocument/definition" | "textDocument/declaration" => {
                let Some(Target::Definition(target)) = index.at(global) else {
                    return Some(Value::Null);
                };
                let definition = &index.definitions[target];
                let Some(location) = self.location(definition.name_span, uri_of, &mut locations)
                else {
                    return Some(Value::Null);
                };
                if !links {
                    return Some(location);
                }
                let origin = index
                    .occurrences(target)
                    .into_iter()
                    .map(|(span, _)| span)
                    .find(|span| span[0] <= global && global <= span[1])?;
                let (_, local) = self.source.locate(origin)?;
                Some(
                    json!([{"targetUri":location["uri"],"targetRange":location["range"],"targetSelectionRange":location["range"],"originSelectionRange":crate::server::range(&analysis.lines,local)}]),
                )
            }
            "textDocument/references" | "textDocument/documentHighlight" => {
                let Some(Target::Definition(target)) = index.at(global) else {
                    return Some(json!([]));
                };
                let include = params["context"]["includeDeclaration"]
                    .as_bool()
                    .unwrap_or(false);
                let items: Vec<_> = index.occurrences(target).into_iter().filter_map(|(span, declaration)| {
                    if method.ends_with("documentHighlight") {
                        let (file,local) = self.source.locate(span)?;
                        (file == self.member).then(|| json!({"range":crate::server::range(&analysis.lines,local),"kind":if declaration {3} else {2}}))
                    } else if include || !declaration {
                        self.location(span,uri_of,&mut locations)
                    } else { None }
                }).collect();
                Some(json!(items))
            }
            "textDocument/inlayHint" => {
                let position = |key: &str| {
                    let p = &params["range"][key];
                    analysis.lines.offset(
                        u32::try_from(p["line"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX),
                        u32::try_from(p["character"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX),
                    )
                };
                let (start, end) = (position("start"), position("end"));
                let hints: Vec<_> = self.value_hints().unwrap_or_default().iter().filter_map(|hint| {
                    let (file, local) = self.source.locate([hint.offset, hint.offset])?;
                    if file != self.member || local[0] < start || local[0] > end {
                        return None;
                    }
                    let (line, character) = analysis.lines.position(local[0]);
                    Some(json!({"position":{"line":line,"character":character},"label":hint.label,"paddingLeft":true}))
                }).collect();
                Some(json!(hints))
            }
            "textDocument/prepareRename" | "textDocument/rename" => {
                if !self.complete() {
                    return Some(Value::Null);
                }
                let Some(Target::Definition(target)) = index.at(global) else {
                    return Some(Value::Null);
                };
                if method.ends_with("/rename") {
                    return Some(
                        self.rename(
                            target,
                            params["newName"].as_str().unwrap_or_default(),
                            uri_of,
                        )
                        .unwrap_or(Value::Null),
                    );
                }
                let span = index
                    .occurrences(target)
                    .into_iter()
                    .map(|(span, _)| span)
                    .find(|s| s[0] <= global && global <= s[1])?;
                let (file, local) = self.source.locate(span)?;
                if file != self.member {
                    return Some(Value::Null);
                }
                Some(
                    json!({"range":crate::server::range(&analysis.lines,local),"placeholder":index.definitions[target].name}),
                )
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_group_matches_fresh_program_for_every_edit() {
        let root =
            std::env::temp_dir().join(format!("nitride-group-oracle-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let portable = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../languages/portable");
        for name in ["Portable.ngr", "Portable.ncatalog"] {
            std::fs::copy(portable.join(name), root.join(name)).unwrap();
        }
        std::fs::write(root.join("nitride.nproj"),"language Portable { extensions .portable; grammar Portable.ngr; start Portable.Program; catalog Portable.ncatalog; }").unwrap();
        std::fs::write(
            root.join("nitride.program.json"),
            r#"{"files":["first.portable","second.portable"]}"#,
        )
        .unwrap();
        let first = root.join("first.portable");
        let second = root.join("second.portable");
        std::fs::write(&first, "let x : Scalar = 1;").unwrap();
        std::fs::write(&second, "x + 2;").unwrap();
        let mut registry = Registry::default();
        registry.reload(std::slice::from_ref(&root), &|_| None);
        for source in [
            "let x : Scalar = 1;",
            "let x : Scalar = 3;",
            "let y : Scalar = 1;",
            "let x : Time = duration(1);",
            "let x : Scalar = 1; let x : Time = duration(2);",
            "let x : Scalar = 1; /*",
            "let x : Scalar = 1;",
        ] {
            let open =
                |p: &Path| (crate::registry::same_file(p, &first)).then(|| source.to_owned());
            let left = analysis::analyze(&registry, &first, source, &open).unwrap();
            let right = analysis::analyze(&registry, &second, "x + 2;", &open).unwrap();
            assert!(right.timings.group_reused, "{source}");
            assert!(Arc::ptr_eq(
                &left.group.as_ref().unwrap().data,
                &right.group.as_ref().unwrap().data
            ));
            if source == "let x : Scalar = 3;" {
                let snapshot = right.group.as_ref().unwrap().snapshot.as_ref().unwrap();
                let reuse = snapshot.with_semantic_facts(|facts| facts.unwrap().reuse());
                assert!(reuse.reused_bindings > 0, "{reuse:?}");
            }
            // Compare against the established independent flat compiler too.
            let data = &right.group.as_ref().unwrap().data;
            let language = data.loaded.language.language();
            let limits = Limits::default();
            let parsed = parse_recovering(
                language,
                data.source.text(),
                limits,
                RecoveryOptions::default(),
            );
            let checked = compile_recovering(language, &parsed, limits);
            let flat = analysis::program_analysis(
                data.loaded.clone(),
                data.source.text(),
                &parsed.tree,
                &parsed.diagnostics,
                checked,
                None,
                false,
            );
            assert_eq!(data.joined.problems, flat.problems, "{source}");
            assert_eq!(
                data.joined.index.definitions, flat.index.definitions,
                "{source}"
            );
            assert_eq!(
                data.joined.index.references, flat.index.references,
                "{source}"
            );
            *registry.program_cache.lock().unwrap() = None;
            let fresh = analysis::analyze(&registry, &second, "x + 2;", &open).unwrap();
            assert!(!fresh.timings.group_reused);
            let fresh_group = &fresh.group.as_ref().unwrap().joined;
            let cached_group = &right.group.as_ref().unwrap().joined;
            assert_eq!(right.problems, fresh.problems, "{source}");
            assert_eq!(
                cached_group.index.definitions, fresh_group.index.definitions,
                "{source}"
            );
            assert_eq!(
                cached_group.index.references, fresh_group.index.references,
                "{source}"
            );
            assert_eq!(
                cached_group.index.types, fresh_group.index.types,
                "{source}"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
