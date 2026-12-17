//! Hover, definitions, references, highlights, rename and workspace symbols
//! over a document's `SymbolIndex`, or a grammar set's `GrammarIndex`.
use crate::analysis::{Analysis, Grammar};
use crate::grammar_index::{GrammarIndex, RuleDef};
use crate::index::Target;
use crate::server::range;
use serde_json::{Value, json};

/// A grammar file within the index of its language's grammars.
#[derive(Clone, Copy)]
pub struct GrammarAt<'a> {
    pub index: &'a GrammarIndex,
    pub file: usize,
}

fn rule_word(kind: &str) -> &'static str {
    match kind {
        "syntax" => "syntax rule",
        "token" => "token",
        "extensible" => "extensible syntax",
        "alternative" => "alternative",
        "function" => "function",
        "helper" => "helper",
        "pattern" => "named pattern",
        "module" => "syntax module",
        "catalog" => "catalog module",
        "type" => "type",
        "operation" => "operation",
        "overload" => "overload",
        "builtin" => "built-in",
        "field" => "field",
        _ => "rule",
    }
}

/// Whether the cursor touches a non-space character (the one after or before it).
fn on_text(analysis: &Analysis, offset: u32) -> bool {
    let text = analysis.lines.text().as_bytes();
    let visible = |i: usize| text.get(i).is_some_and(|b| !b.is_ascii_whitespace());
    visible(offset as usize) || (offset > 0 && visible(offset as usize - 1))
}

pub fn hover(analysis: &Analysis, offset: u32, grammar: Option<GrammarAt<'_>>) -> Value {
    if !on_text(analysis, offset) {
        return Value::Null;
    }
    if let Some(GrammarAt { index, file }) = grammar {
        if let Some((handler, span)) = index.handler_at(file, offset) {
            let (kind, handler) = (handler.kind, &handler.name);
            let what = nitride_core::host::describe(handler)
                .map_or_else(String::new, |what| format!(" — {what}"));
            return json!({
                "contents": {"kind": "markdown", "value": format!(
                    "```ngr\nhost {handler}\n```\n*host {kind}*{what}\n\n\
                     Supplied by the program running the language, not declared in a catalog.")},
                "range": range(&analysis.lines, span),
            });
        }
        if let Some((local, span)) = index.local_at(file, offset) {
            return json!({
                "contents": {"kind": "markdown",
                    "value": format!("```ngr\n{}\n```\n*{}*", local.detail, local.kind)},
                "range": range(&analysis.lines, span),
            });
        }
        return match rule_at(index, file, offset) {
            Some((rule, span)) => {
                let origin = index.files[rule.file]
                    .library
                    .as_ref()
                    .map(|(name, version)| format!("\n\nBundled `{name}@{version}` (read-only)"))
                    .unwrap_or_default();
                let text = &index.files[rule.file].text;
                let start = rule.item.span[0];
                let line = text[start..].lines().next().unwrap_or_default().trim();
                let line: String = line.chars().take(200).collect();
                let name = match rule.item.kind {
                    "module" | "catalog" => rule.module.clone(),
                    _ => format!("{}.{}", rule.module, rule.item.name),
                };
                let documentation = crate::grammar_index::rule_documentation(text, start)
                    .map_or_else(String::new, |text| format!("\n\n{text}"));
                json!({
                    "contents": {"kind": "markdown", "value": format!(
                        "```ngr\n{line}\n```\n*{}* `{name}`{documentation}{origin}", rule_word(rule.item.kind))},
                    "range": range(&analysis.lines, span),
                })
            }
            None => Value::Null,
        };
    }
    let index = &analysis.index;
    if let Some(used) = index.operation_at(offset) {
        let (word, shown) = match (used.rewrite, used.ids.len()) {
            (true, _) => ("rewrite", &used.ids[..1]),
            (false, 1) => ("catalog operation", &used.ids[..]),
            (false, _) => ("overload candidates", &used.ids[..]),
        };
        let ids: Vec<String> = shown.iter().map(|id| format!("`{id}`")).collect();
        // The type of the smallest expression the literal belongs to.
        let ty = index
            .types
            .iter()
            .filter(|(s, _)| s[0] <= used.span[0] && used.span[1] <= s[1])
            .min_by_key(|(s, _)| s[1] - s[0])
            .map_or_else(String::new, |(_, ty)| format!(" : {ty}"));
        return json!({
            "contents": {"kind": "markdown",
                "value": format!("{}{ty}\n\n*{word}*", ids.join(", "))},
            "range": range(&analysis.lines, used.span),
        });
    }
    match index.at(offset) {
        Some(Target::Definition(i)) => {
            let definition = &index.definitions[i];
            let span = index
                .occurrences(i)
                .into_iter()
                .map(|(span, _)| span)
                .find(|s| s[0] <= offset && offset <= s[1])
                .unwrap_or(definition.name_span);
            let head = match &definition.ty {
                Some(ty) => format!("`{}` : {ty}", definition.name),
                None => format!("`{}`", definition.name),
            };
            json!({
                "contents": {"kind": "markdown", "value": format!("{head}\n\n*{}*", definition.kind)},
                "range": range(&analysis.lines, span),
            })
        }
        Some(Target::Builtin(i)) => {
            let builtin = &index.builtins[i];
            json!({
                "contents": {"kind": "markdown",
                    "value": format!("`{}`\n\n*built-in {}*", builtin.name, builtin.kind)},
                "range": range(&analysis.lines, builtin.span),
            })
        }
        None => index
            .types
            .iter()
            .filter(|(s, _)| s[0] <= offset && offset < s[1])
            .min_by_key(|(s, _)| s[1] - s[0])
            .map_or_else(
                || syntax_documentation(analysis, offset),
                |(span, ty)| {
                    json!({
                        "contents": {"kind": "markdown", "value": format!("`{ty}`")},
                        "range": range(&analysis.lines, *span),
                    })
                },
            ),
    }
}

fn syntax_documentation(analysis: &Analysis, offset: u32) -> Value {
    let Some(tree) = &analysis.tree else {
        return Value::Null;
    };
    let Grammar::Workspace(loaded) = &tree.grammar else {
        return Value::Null;
    };
    if loaded.documentation.is_empty() {
        return Value::Null;
    }
    tree.nodes
        .iter()
        .filter(|node| node.span[0] <= offset && offset < node.span[1])
        .filter_map(|node| {
            let rule = &loaded.language.language().rules[node.rule as usize];
            Some((node.span, loaded.documentation.get(rule.name)?))
        })
        .min_by_key(|(span, _)| span[1] - span[0])
        .map_or(Value::Null, |(span, documentation)| {
            json!({
                "contents": {"kind": "markdown", "value": documentation},
                "range": range(&analysis.lines, span),
            })
        })
}

/// The rule at `offset` in a grammar file, and the span of its name there.
pub fn rule_at(index: &GrammarIndex, file: usize, offset: u32) -> Option<(RuleDef, [u32; 2])> {
    let rule = index.at(file, offset)?;
    let inside = |s: [u32; 2]| s[0] <= offset && offset <= s[1];
    let name = rule.item.name_span.map(|b| b as u32);
    let span = if rule.file == file && inside(name) {
        name
    } else {
        index.reference_at(file, offset)?.span.map(|b| b as u32)
    };
    Some((rule, span))
}

/// A `Location` in a grammar file of the index.
fn grammar_location(index: &GrammarIndex, file: usize, span: [u32; 2]) -> Value {
    let grammar = &index.files[file];
    let lines = crate::lines::LineIndex::new(&grammar.text);
    json!({"uri": grammar.uri, "range": range(&lines, span)})
}

/// Every occurrence of the symbol at `offset` as (uri, span, is declaration),
/// or `None` when there is no renameable symbol there.
fn occurrences(
    analysis: &Analysis,
    uri: &str,
    offset: u32,
    grammar: Option<&GrammarAt<'_>>,
) -> Option<Vec<(Value, bool)>> {
    if let Some(GrammarAt { index, file }) = grammar {
        if let Some((local, _)) = index.local_at(*file, offset) {
            let at = |span: &[usize; 2]| grammar_location(index, *file, span.map(|b| b as u32));
            let definitions = local.definitions.iter().map(|s| (at(s), true));
            return Some(
                definitions
                    .chain(local.uses.iter().map(|s| (at(s), false)))
                    .collect(),
            );
        }
        let (rule, _) = rule_at(index, *file, offset)?;
        let mut found = vec![(
            grammar_location(index, rule.file, rule.item.name_span.map(|b| b as u32)),
            true,
        )];
        found.extend(
            index
                .uses(&rule)
                .into_iter()
                .map(|(file, span)| (grammar_location(index, file, span), false)),
        );
        return Some(found);
    }
    let Some(Target::Definition(definition)) = analysis.index.at(offset) else {
        return None;
    };
    Some(
        analysis
            .index
            .occurrences(definition)
            .into_iter()
            .map(|(span, declaration)| {
                (
                    json!({"uri": uri, "range": range(&analysis.lines, span)}),
                    declaration,
                )
            })
            .collect(),
    )
}

pub fn definition(
    analysis: &Analysis,
    uri: &str,
    offset: u32,
    grammar: Option<GrammarAt<'_>>,
) -> Value {
    if !on_text(analysis, offset) {
        return Value::Null;
    }
    if let Some(GrammarAt { index, file }) = grammar {
        if let Some((handler, _)) = index.handler_at(file, offset) {
            return host_location(handler.kind, &handler.name).unwrap_or(Value::Null);
        }
    }
    occurrences(analysis, uri, offset, grammar.as_ref())
        .and_then(|all| all.into_iter().find(|(_, declaration)| *declaration))
        .map_or(Value::Null, |(location, _)| location)
}

/// The Rust implementation of a built-in host handler, when the source tree
/// the server was built from is on this machine.
fn host_location(kind: &str, name: &str) -> Option<Value> {
    let (line, character) = nitride_core::host::source_position(kind, name)?;
    let path = std::path::Path::new(nitride_core::host::SOURCE);
    if !path.is_file() {
        return None;
    }
    let end = character + name.len() as u32 + 2;
    Some(json!({"uri": crate::uri::from_path(path), "range": {
        "start": {"line": line, "character": character},
        "end": {"line": line, "character": end}}}))
}

/// Catalog declarations reached from a program: one location, several for an
/// overload's candidates, or links from the name at `origin`.
pub fn catalog_links(
    analysis: &Analysis,
    origin: [u32; 2],
    locations: Vec<Value>,
    links: bool,
) -> Value {
    if !links {
        return match <[Value; 1]>::try_from(locations) {
            Ok([only]) => only,
            Err(all) => Value::Array(all),
        };
    }
    let origin = range(&analysis.lines, origin);
    Value::Array(
        locations
            .into_iter()
            .map(|l| {
                json!({
                    "originSelectionRange": origin,
                    "targetUri": l["uri"],
                    "targetRange": l["range"],
                    "targetSelectionRange": l["range"],
                })
            })
            .collect(),
    )
}

/// Include the source name range for clients that negotiate LocationLinks.
/// Editors use it to underline and cache the complete command-hover symbol.
pub fn definition_link(
    analysis: &Analysis,
    offset: u32,
    grammar: Option<GrammarAt<'_>>,
    location: Value,
) -> Value {
    if location.is_null() {
        return location;
    }
    let origin = if let Some(GrammarAt { index, file }) = grammar {
        index
            .handler_at(file, offset)
            .map(|(_, span)| span)
            .or_else(|| index.local_at(file, offset).map(|(_, span)| span))
            .or_else(|| rule_at(index, file, offset).map(|(_, span)| span))
    } else if let Some(Target::Definition(target)) = analysis.index.at(offset) {
        Some(
            analysis
                .index
                .references
                .iter()
                .find(|used| {
                    used.target == target && used.span[0] <= offset && offset <= used.span[1]
                })
                .map_or(analysis.index.definitions[target].name_span, |used| {
                    used.span
                }),
        )
    } else {
        None
    };
    let Some(origin) = origin else {
        return location;
    };
    json!([{
        "originSelectionRange": range(&analysis.lines, origin),
        "targetUri": location["uri"],
        "targetRange": location["range"],
        "targetSelectionRange": location["range"],
    }])
}

pub fn references(
    analysis: &Analysis,
    uri: &str,
    offset: u32,
    grammar: Option<GrammarAt<'_>>,
    include_declaration: bool,
) -> Value {
    if !on_text(analysis, offset) {
        return json!([]);
    }
    let mut found: Vec<Value> = occurrences(analysis, uri, offset, grammar.as_ref())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, declaration)| include_declaration || !declaration)
        .map(|(location, _)| location)
        .collect();
    found.sort_by_key(|l| {
        let start = &l["range"]["start"];
        (
            l["uri"].as_str().unwrap_or_default().to_owned(),
            start["line"].as_u64(),
            start["character"].as_u64(),
        )
    });
    Value::Array(found)
}

/// Occurrences in this document: the declaration is a write (3), uses reads (2).
pub fn highlights(
    analysis: &Analysis,
    uri: &str,
    offset: u32,
    grammar: Option<GrammarAt<'_>>,
) -> Value {
    if !on_text(analysis, offset) {
        return json!([]);
    }
    let this = grammar.as_ref().map(|g| g.index.files[g.file].uri.clone());
    let mut found: Vec<Value> = occurrences(analysis, uri, offset, grammar.as_ref())
        .unwrap_or_default()
        .into_iter()
        .filter(|(l, _)| this.as_deref().is_none_or(|this| l["uri"] == this))
        .map(|(l, declaration)| json!({"range": l["range"], "kind": if declaration { 3 } else { 2 }}))
        .collect();
    found.sort_by_key(|h| {
        (
            h["range"]["start"]["line"].as_u64(),
            h["range"]["start"]["character"].as_u64(),
        )
    });
    Value::Array(found)
}

/// Why a rename cannot happen, as an LSP error (invalid params).
pub type Refusal = (i64, String);

fn refuse(message: &str) -> Refusal {
    (crate::server::INVALID_PARAMS, message.to_owned())
}

/// The name range under the cursor and its current text, or `null`.
pub fn prepare_rename(
    analysis: &Analysis,
    offset: u32,
    grammar: Option<GrammarAt<'_>>,
) -> Result<Value, Refusal> {
    if !on_text(analysis, offset) {
        return Ok(Value::Null);
    }
    if let Some(GrammarAt { index, file }) = grammar {
        if index.files[file].library.is_some()
            || rule_at(index, file, offset)
                .is_some_and(|(rule, _)| index.files[rule.file].library.is_some())
        {
            return Err(refuse("bundled library definitions are read-only"));
        }
        if let Some((local, span)) = index.local_at(file, offset) {
            return Ok(json!({"range": range(&analysis.lines, span), "placeholder": local.name}));
        }
        return Ok(match rule_at(index, file, offset) {
            // Manifests name modules too (`start`), beyond what a rename edits.
            Some((rule, _)) if matches!(rule.item.kind, "module" | "catalog") => {
                return Err(refuse("modules cannot be renamed"));
            }
            // A label's uses in its grammar are locals there; rename it there.
            Some((rule, _)) if rule.item.kind == "field" => {
                return Err(refuse("rename the field at its label in the grammar"));
            }
            // Grammars declare built-in names in lists a rename does not see.
            Some((rule, _)) if rule.item.kind == "builtin" => {
                return Err(refuse("built-in names cannot be renamed"));
            }
            Some((rule, span)) => {
                // Only the last segment of a qualified use is the rule's name.
                let text = &index.files[file].text[span[0] as usize..span[1] as usize];
                let start = span[0] + text.rfind('.').map_or(0, |d| d as u32 + 1);
                json!({"range": range(&analysis.lines, [start, span[1]]), "placeholder": rule.item.name})
            }
            None => Value::Null,
        });
    }
    let index = &analysis.index;
    match index.at(offset) {
        Some(Target::Builtin(_)) => Err(refuse("built-in names cannot be renamed")),
        Some(Target::Definition(i)) => {
            let span = index
                .occurrences(i)
                .into_iter()
                .map(|(s, _)| s)
                .find(|s| s[0] <= offset && offset <= s[1])
                .unwrap_or(index.definitions[i].name_span);
            Ok(
                json!({"range": range(&analysis.lines, span), "placeholder": index.definitions[i].name}),
            )
        }
        None => Ok(Value::Null),
    }
}

fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A `WorkspaceEdit` renaming every occurrence of the symbol at `offset`.
pub fn rename(
    analysis: &Analysis,
    uri: &str,
    offset: u32,
    grammar: Option<GrammarAt<'_>>,
    new_name: &str,
) -> Result<Value, Refusal> {
    if !identifier(new_name) {
        return Err(refuse("not an identifier"));
    }
    if prepare_rename(
        analysis,
        offset,
        grammar.as_ref().map(|g| GrammarAt {
            index: g.index,
            file: g.file,
        }),
    )?
    .is_null()
    {
        return Ok(Value::Null);
    }
    let mut changes = serde_json::Map::new();
    let mut edit = |uri: String, lines: &crate::lines::LineIndex, span: [u32; 2]| {
        let edits = changes.entry(uri).or_insert_with(|| json!([]));
        edits
            .as_array_mut()
            .expect("edits are an array")
            .push(json!({"range": range(lines, span), "newText": new_name}));
    };
    if let Some(GrammarAt { index, file }) = grammar {
        if let Some((local, _)) = index.local_at(file, offset) {
            let grammar = &index.files[file];
            if grammar.damaged {
                return Err(refuse("fix the syntax errors in this file before renaming"));
            }
            for span in local.definitions.iter().chain(&local.uses) {
                edit(grammar.uri.clone(), &analysis.lines, span.map(|b| b as u32));
            }
            return Ok(json!({ "changes": changes }));
        }
        let Some((rule, _)) = rule_at(index, file, offset) else {
            return Ok(Value::Null);
        };
        // Uses in damaged or unreadable files cannot all be found: refuse
        // rather than rename partially.
        let blocked = index
            .files
            .iter()
            .filter(|f| f.damaged)
            .filter_map(|f| f.path.as_ref())
            .chain(&index.unreadable)
            .next();
        if let Some(path) = blocked {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            return Err(refuse(&format!(
                "fix the syntax errors in {name} before renaming"
            )));
        }
        let mut spans = vec![(rule.file, rule.item.name_span.map(|b| b as u32))];
        spans.extend(index.uses(&rule));
        for (file, span) in spans {
            let grammar = &index.files[file];
            let text = &grammar.text[span[0] as usize..span[1] as usize];
            let start = span[0] + text.rfind('.').map_or(0, |d| d as u32 + 1);
            let lines = crate::lines::LineIndex::new(&grammar.text);
            edit(grammar.uri.clone(), &lines, [start, span[1]]);
        }
    } else if let Some(Target::Definition(i)) = analysis.index.at(offset) {
        for (span, _) in analysis.index.occurrences(i) {
            edit(uri.to_owned(), &analysis.lines, span);
        }
    }
    Ok(json!({ "changes": changes }))
}

/// Whether `query`'s characters appear in `name` in order, ignoring case.
fn matches(name: &str, query: &str) -> bool {
    let mut name = name.chars().flat_map(char::to_lowercase);
    query
        .chars()
        .flat_map(char::to_lowercase)
        .all(|q| name.any(|n| n == q))
}

const MAX_WORKSPACE_SYMBOLS: usize = 500;

/// Grammar rules of every workspace language, then the definitions of open
/// documents, whose names match `query`.
pub fn workspace_symbols<'a>(
    grammars: &GrammarIndex,
    open: impl Iterator<Item = (&'a str, &'a Analysis)>,
    query: &str,
) -> Value {
    let mut found = Vec::new();
    for rule in grammars
        .definitions()
        .iter()
        .filter(|r| grammars.files[r.file].library.is_none() && matches(&r.item.name, query))
    {
        let kind = match rule.item.kind {
            "module" | "catalog" => 2,
            "token" | "builtin" => 14,
            "function" | "helper" | "operation" => 12,
            "overload" => 25,
            _ => 5,
        };
        found.push(json!({
            "name": rule.item.name,
            "kind": kind,
            "location": grammar_location(grammars, rule.file, rule.item.name_span.map(|b| b as u32)),
            "containerName": rule.module,
        }));
    }
    for (uri, analysis) in open {
        for definition in analysis
            .index
            .definitions
            .iter()
            .filter(|d| matches(&d.name, query))
        {
            found.push(json!({
                "name": definition.name,
                "kind": if definition.kind == "function" { 12 } else { 13 },
                "location": {"uri": uri, "range": range(&analysis.lines, definition.name_span)},
            }));
        }
    }
    found.truncate(MAX_WORKSPACE_SYMBOLS);
    Value::Array(found)
}
