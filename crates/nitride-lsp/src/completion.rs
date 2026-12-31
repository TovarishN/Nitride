//! Completion: names visible before the cursor, built-ins, grammar rules,
//! and the keywords the grammar accepts there.
use crate::analysis::Analysis;
use crate::navigation::GrammarAt;
use nitride_core::*;
use serde_json::{Value, json};

const VARIABLE: u32 = 6;
const FUNCTION: u32 = 3;
const CLASS: u32 = 7;
const CONSTANT: u32 = 21;
const KEYWORD: u32 = 14;

fn name_character(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.')
}

/// The start of the name that ends at `offset`.
fn word_start(text: &str, offset: usize) -> usize {
    text[..offset]
        .char_indices()
        .rev()
        .find(|&(_, c)| !name_character(c))
        .map_or(0, |(at, c)| at + c.len_utf8())
}

fn is_word(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Recover a token's plain spelling, skipping optional prefixes and formatting.
fn token_keyword(rule: &Rule<'_>) -> Option<String> {
    fn append(expr: &Expr<'_>, word: &mut String) -> Option<()> {
        match expr {
            Expr::Literal(text) => word.push_str(text),
            Expr::Class([(first, last)]) if first == last => word.push(*first),
            Expr::Choice(items) => append(items.first()?, word)?,
            Expr::Sequence(items) => items.iter().try_for_each(|expr| append(expr, word))?,
            Expr::Repeat { min: 0, .. } => {}
            _ => return None,
        }
        Some(())
    }

    if let Expr::Literal(text) = rule.expr {
        return (is_word(text) && !rule.except.contains(&text)).then(|| text.to_owned());
    }
    let Expr::Sequence(parts) = &rule.expr else {
        return None;
    };
    let (guard, spelling) = parts.split_last()?;
    if !matches!(
        guard,
        Expr::Predicate {
            positive: false,
            ..
        }
    ) {
        return None;
    }
    let mut word = String::new();
    spelling
        .iter()
        .try_for_each(|expr| append(expr, &mut word))?;
    (is_word(&word) && !rule.except.contains(&word.as_str())).then_some(word)
}

/// Fallback for documents whose prefix the completion probe cannot parse.
fn keywords(language: &Language<'_>) -> Vec<String> {
    fn walk(language: &Language<'_>, expr: &Expr<'_>, words: &mut Vec<String>) {
        match expr {
            Expr::Literal(text) if is_word(text) => words.push((*text).to_owned()),
            Expr::Ref(id) => {
                let rule = &language.rules[*id as usize];
                if rule.lexical {
                    words.extend(token_keyword(rule));
                }
            }
            Expr::Sequence(items) | Expr::Choice(items) => {
                items.iter().for_each(|e| walk(language, e, words))
            }
            Expr::Label(_, inner) | Expr::Predicate { inner, .. } | Expr::Repeat { inner, .. } => {
                walk(language, inner, words)
            }
            _ => {}
        }
    }
    let mut words = Vec::new();
    for rule in language.rules.iter().filter(|r| !r.lexical) {
        walk(language, &rule.expr, &mut words);
    }
    words.sort();
    words.dedup();
    words
}

fn item(label: &str, kind: u32, detail: Option<&str>) -> Value {
    let mut item = json!({"label": label, "kind": kind});
    if let Some(detail) = detail {
        item["detail"] = json!(detail);
    }
    item
}

pub fn items(analysis: &Analysis, offset: u32, grammar: Option<GrammarAt<'_>>) -> Value {
    items_with_definitions(analysis, offset, grammar, &analysis.index.definitions, 0)
}

/// Use the program's definition index, while probing and editing the original
/// document. The base is the document's offset in the joined program.
pub(crate) fn items_with_definitions(
    analysis: &Analysis,
    offset: u32,
    grammar: Option<GrammarAt<'_>>,
    definitions: &[crate::index::Definition],
    base: u32,
) -> Value {
    // Nothing completes inside a Nitrogen header.
    if analysis
        .header
        .iter()
        .any(|h| h[0] <= offset && offset <= h[1])
    {
        return Value::Array(vec![]);
    }
    let text = analysis.lines.text();
    let offset = (offset as usize).min(text.len());
    let mut start = word_start(text, offset);
    // `..Pattern`: the dots search below a hole; they are not part of the name.
    if text[start..offset].starts_with("..") {
        start += 2;
    }
    let typed = text[start..offset].to_lowercase();
    let mut names: Vec<Value> = Vec::new();
    if let Some(GrammarAt { index, file }) = grammar {
        // Grammars name rules; catalogs also name their own members.
        let catalog = index.files[file]
            .path
            .as_deref()
            .is_some_and(crate::grammar_index::is_catalog);
        for rule in index.definitions().iter().filter(|d| {
            crate::grammar_index::DEFINING.contains(&d.item.kind)
                || catalog && matches!(d.item.kind, "type" | "operation" | "overload")
        }) {
            let kind = match rule.item.kind {
                "token" => CONSTANT,
                "function" | "helper" | "operation" | "overload" => FUNCTION,
                _ => CLASS,
            };
            let label = if typed.contains('.') {
                format!("{}.{}", rule.module, rule.item.name)
            } else {
                rule.item.name.clone()
            };
            names.push(item(&label, kind, Some(&rule.module)));
        }
    } else {
        for definition in definitions
            .iter()
            .filter(|d| (d.name_span[0] as usize) < base as usize + start)
        {
            let kind = if definition.kind == "function" {
                FUNCTION
            } else {
                VARIABLE
            };
            names.push(item(&definition.name, kind, definition.ty.as_deref()));
        }
        if let Some(tree) = &analysis.tree {
            for rule in tree.grammar.language().rules {
                match rule.action {
                    Action::Call { builtins, .. } => {
                        for builtin in builtins {
                            names.push(item(builtin.name, FUNCTION, Some("built-in")));
                        }
                    }
                    Action::Reference { values, .. } => {
                        for value in values {
                            names.push(item(value.name, VARIABLE, Some("built-in")));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mut keywords: Vec<Value> = analysis
        .tree
        .as_ref()
        .map(|tree| {
            let language = tree.grammar.language();
            if matches!(tree.grammar, crate::analysis::Grammar::Workspace(_)) && start <= 64 * 1024
            {
                let source = if analysis.header.is_empty() {
                    std::borrow::Cow::Borrowed(&text[..start])
                } else {
                    std::borrow::Cow::Owned(crate::signed::read(&text[..start]).masked)
                };
                let limits = Limits {
                    work: 250_000,
                    parser_work_per_byte: 0,
                    ..Limits::default()
                };
                if let Some(candidates) =
                    parser::keyword_candidates_with_tokens(language, &source, limits)
                {
                    let mut words: Vec<_> =
                        candidates.literals.into_iter().map(str::to_owned).collect();
                    words.extend(
                        candidates
                            .tokens
                            .into_iter()
                            .filter_map(|id| token_keyword(&language.rules[id as usize])),
                    );
                    return words;
                }
            }
            keywords(language)
        })
        .unwrap_or_default()
        .iter()
        .map(|word| item(word, KEYWORD, None))
        .collect();
    let label = |v: &Value| v["label"].as_str().unwrap_or_default().to_owned();
    let matching = |v: &Value| label(v).to_lowercase().starts_with(&typed);
    names.retain(matching);
    keywords.retain(matching);
    names.sort_by_key(label);
    keywords.sort_by_key(label);
    let mut seen = std::collections::HashSet::new();
    let end = text[offset..]
        .find(|c| !name_character(c))
        .map_or(text.len(), |len| offset + len);
    let all: Vec<Value> = names
        .into_iter()
        .chain(keywords)
        .filter(|v| seen.insert(label(v)))
        .map(|mut candidate| {
            if grammar.is_none() && !typed.starts_with('.') {
                candidate["textEdit"] = json!({
                    "range": crate::server::range(&analysis.lines, [start as u32, end as u32]),
                    "newText": candidate["label"],
                });
            }
            candidate
        })
        .collect();
    Value::Array(all)
}
