//! Hover and completion for project manifests.
use crate::{lines::LineIndex, server::range};
use nitride_prepare::{ProjectReference, Source};
use serde_json::{Value, json};
use std::path::Path;

const EXTENDS: &str = "Load the base language's grammar modules first. The derived language can add modules and override the start rule or trivia policy.";

pub fn reference_span(text: &str, reference: &ProjectReference) -> [usize; 2] {
    let [start, end] = reference.span;
    if reference.kind == "extends"
        && let Some(prefix) = mask_comments(&text[..start], None)
            .0
            .trim_end()
            .strip_suffix("extends")
    {
        return [prefix.len(), end];
    }
    [start, end]
}

pub fn hover(path: &Path, lines: &LineIndex, offset: u32) -> Value {
    let source = Source {
        path: path.display().to_string(),
        text: lines.text().into(),
    };
    for reference in nitride_prepare::project_references(&source).unwrap_or_default() {
        let [start, end] = reference_span(&source.text, &reference);
        if !(start..end).contains(&(offset as usize)) {
            continue;
        }
        let documentation = if let Some(library) = &reference.library {
            format!(
                "Bundled `{}@{}` (offline, read-only)",
                library.name, library.version
            )
        } else {
            match reference.kind {
                "extends" => format!(
                    "**Base language project** `{}`\n\n{EXTENDS}",
                    reference.text
                ),
                "grammar" => format!("**Grammar module file** `{}`", reference.text),
                "rule" => format!("**Start rule** `{}`", reference.text),
                "format-rule" => format!("**Indent interior lines** of `{}`", reference.text),
                _ => continue,
            }
        };
        return json!({
            "contents": {"kind": "markdown", "value": documentation},
            "range": range(lines, [start as u32, end as u32]),
        });
    }
    Value::Null
}

/// Project paths cannot contain comment delimiters. Mask comments while
/// preserving byte positions so completions can edit the original buffer.
fn mask_comments(text: &str, cursor: Option<usize>) -> (String, bool) {
    let mut masked = text.as_bytes().to_vec();
    let mut rest = text;
    let mut inside = false;
    while let Some((at, block)) = rest.match_indices('/').find_map(|(at, _)| {
        let candidate = &rest[at..];
        if candidate.starts_with("//") {
            Some((at, false))
        } else if candidate.starts_with("/*") {
            Some((at, true))
        } else {
            None
        }
    }) {
        let start = text.len() - rest.len() + at;
        let comment = &rest[at + 2..];
        let closing = block.then(|| comment.find("*/")).flatten();
        let length = if block {
            closing.map_or(comment.len(), |end| end + 2)
        } else {
            comment.find('\n').unwrap_or(comment.len())
        };
        let end = start + 2 + length;
        inside |= cursor.is_some_and(|offset| {
            (start..end).contains(&offset) || (offset == end && closing.is_none())
        });
        masked[start..end].fill(b' ');
        rest = &comment[length..];
    }
    (
        String::from_utf8(masked).expect("only complete comments were masked"),
        inside,
    )
}

pub fn completions(path: &Path, lines: &LineIndex, offset: u32) -> Value {
    let (masked, inside_comment) = mask_comments(lines.text(), Some(offset as usize));
    if inside_comment {
        return json!([]);
    }
    let prefix = &masked[..offset as usize];
    let member = prefix.rsplit([';', '{', '}']).next().unwrap_or_default();
    let member = member.trim_start();
    let after_keyword = |keyword| {
        member
            .strip_prefix(keyword)
            .filter(|tail| tail.starts_with(char::is_whitespace))
            .map(str::trim_start)
    };
    if let Some(pin) = after_keyword("library") {
        return json!(nitride_prepare::stdlib::libraries().iter().map(|library| {
            if pin.split_whitespace().any(|word| word == "version") {
                json!({"label":library.version,"kind":12,"detail":library.name})
            } else {
                json!({"label":library.name,"kind":9,"detail":format!("bundled {}",library.version)})
            }
        }).collect::<Vec<_>>());
    }

    if let Some(header) = after_keyword("language") {
        let Some((_, tail)) = header.split_once(char::is_whitespace) else {
            return json!([]);
        };
        let clause = tail.trim_start();
        if let Some(typed) = clause
            .strip_prefix("extends")
            .filter(|rest| rest.starts_with(char::is_whitespace))
        {
            return paths(path, lines, offset, typed.trim_start(), "nproj");
        }
        if "extends".starts_with(clause) {
            return json!([{"label":"extends","kind":14,"detail":EXTENDS}]);
        }
        return json!([]);
    }
    if let Some(rest) = after_keyword("grammar") {
        let typed = rest.rsplit(',').next().unwrap_or_default().trim_start();
        return paths(path, lines, offset, typed, "ngr");
    }
    let Some((header, _)) = prefix.split_once('{') else {
        return json!([]);
    };
    let keywords: &[&str] = if header.split_whitespace().next() == Some("language") {
        &[
            "extensions",
            "grammar",
            "start",
            "trivia",
            "catalog",
            "binding",
            "library",
            "nitrogen",
        ]
    } else {
        &["include"]
    };
    json!(
        keywords
            .iter()
            .filter(|keyword| keyword.starts_with(member))
            .map(|keyword| json!({"label":keyword,"kind":14}))
            .collect::<Vec<_>>()
    )
}

fn paths(path: &Path, lines: &LineIndex, offset: u32, typed: &str, extension: &str) -> Value {
    let Some(base) = path.parent() else {
        return json!([]);
    };
    let (directory, filter) = typed.rsplit_once('/').unwrap_or(("", typed));
    let folder = base.join(directory);
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.starts_with(filter) || !name.bytes().all(path_part) {
                return None;
            }
            if entry.path().is_dir() {
                Some((format!("{name}/"), 19))
            } else if entry.path().extension().is_some_and(|ext| ext == extension) {
                Some((name, 17))
            } else {
                None
            }
        })
        .collect();
    names.sort();
    let suffix = lines.text()[offset as usize..]
        .bytes()
        .take_while(|b| path_part(*b))
        .count();
    let edit_range = range(
        lines,
        [offset - filter.len() as u32, offset + suffix as u32],
    );
    json!(
        names
            .into_iter()
            .map(|(name, kind)| json!({
                "label": name,
                "kind": kind,
                "textEdit": { "range": edit_range, "newText": name },
            }))
            .collect::<Vec<_>>()
    )
}

fn path_part(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
}
