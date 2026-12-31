//! Explicit ordered typed program membership and file-local semantic results.
use crate::{
    analysis::{self, Analysis, Problem},
    registry::Registry,
};
use nitride_codegen::ProgramSource;
use nitride_core::*;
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
    pub source: ProgramSource,
    pub files: Vec<PathBuf>,
    pub joined: Box<Analysis>,
    pub member: usize,
    originals: Vec<String>,
    config: PathBuf,
    config_text: String,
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
    let local = parse_recovering(language, text, limits, RecoveryOptions::default());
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
    let mut parts = Vec::new();
    let mut originals = Vec::new();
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
    let parsed = parse_recovering(language, map.text(), limits, RecoveryOptions::default());
    let checked = compile_recovering(language, &parsed, limits);
    let joined = analysis::program_analysis(
        loaded.clone(),
        map.text(),
        &parsed.tree,
        &parsed.diagnostics,
        checked,
        None,
        false,
    );
    for p in &joined.problems {
        if let Some((file, span)) = map.locate(p.span) {
            if file == member {
                let mut p = p.clone();
                p.span = span;
                if !result.problems.contains(&p) {
                    result.problems.push(p);
                }
            }
        }
    }
    result.group = Some(Box::new(Group {
        source: map,
        files,
        joined: Box::new(joined),
        member,
        originals,
        config,
        config_text,
    }));
    Some(result)
}

fn problem(message: String) -> Problem {
    Problem {
        span: [0, 0],
        severity: 1,
        message,
        code: Some("program".into()),
    }
}

impl Group {
    pub(crate) fn current(&self, open: &dyn Fn(&Path) -> Option<String>) -> bool {
        let read = |file: &Path| open(file).or_else(|| std::fs::read_to_string(file).ok());
        read(&self.config).as_deref() == Some(self.config_text.as_str())
            && self
                .files
                .iter()
                .zip(&self.originals)
                .all(|(file, text)| read(file).as_deref() == Some(text.as_str()))
    }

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
    ) -> Option<serde_json::Value> {
        let (file, local) = self.source.locate(span)?;
        let [start, end] = self.source.range(file)?;
        let lines = crate::lines::LineIndex::new(&self.source.text()[start as usize..end as usize]);
        Some(
            serde_json::json!({"uri":uri_of(&self.files[file]),"range":crate::server::range(&lines,local)}),
        )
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
                let Some(location) = self.location(definition.name_span, uri_of) else {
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
                        self.location(span,uri_of)
                    } else { None }
                }).collect();
                Some(json!(items))
            }
            "textDocument/prepareRename" | "textDocument/rename" => Some(Value::Null),
            _ => None,
        }
    }
}
