//! Syntax-only rewrites for host compilers. Quote holes retain their source
//! ranges so a client can map answers back through an expansion.
use nitride_core::{Expr, Hole, Language, Limits, SyntaxTree, parse_template};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) fn prepare_quote(
    language: &Language<'_>,
    name: &str,
    template: &str,
) -> Result<Vec<Value>, String> {
    fn fields<'a>(expr: &Expr<'a>, language: &Language<'_>, holes: &mut Vec<Hole<'a>>) {
        match expr {
            Expr::Label(name, Expr::Ref(category))
                if !language.rules[*category as usize].lexical =>
            {
                if !holes
                    .iter()
                    .any(|hole| hole.name == *name && hole.category == *category)
                {
                    holes.push(Hole {
                        name,
                        category: *category,
                        pattern: None,
                        descendant: false,
                    });
                }
            }
            Expr::Sequence(items) | Expr::Choice(items) => {
                for item in *items {
                    fields(item, language, holes);
                }
            }
            Expr::Scope { inner, .. } => fields(inner, language, holes),
            _ => {}
        }
    }

    let rule = language
        .rules
        .iter()
        .find(|rule| rule.name == name)
        .unwrap();
    let mut holes = Vec::new();
    fields(&rule.expr, language, &mut holes);
    let holes: Vec<_> = holes.iter().collect();
    let (quote, mut found) = parse_template(
        language,
        template,
        rule.owner.unwrap(),
        &holes,
        Limits::default(),
    )
    .map_err(|error| format!("invalid rewrite in {name}: {}", error.message))?;
    found.sort_unstable_by_key(|(id, _)| quote.nodes[*id as usize].span);
    let mut parts = Vec::new();
    let mut copied = 0;
    for (id, hole) in found {
        let [start, end] = quote.nodes[id as usize].span.map(|offset| offset as usize);
        if copied < start {
            parts.push(json!({"text": &quote.source[copied..start]}));
        }
        parts.push(json!({"field": hole.name}));
        copied = end;
    }
    if copied < quote.source.len() {
        parts.push(json!({"text": &quote.source[copied..]}));
    }
    Ok(parts)
}

pub fn has_rewrites(data: &Value) -> bool {
    data.get("inline_rewrites").is_some() || data.get("token_expansions").is_some()
}

/// Return outermost edits in source order. The parts of an inline edit can
/// contain copied spans (including reordered or repeated holes) and new text.
/// All spans are UTF-8 byte offsets.
pub fn source_edits(
    data: &Value,
    language: &Language<'_>,
    tree: &SyntaxTree<'_>,
) -> Result<Vec<Value>, &'static str> {
    let damaged = tree.recovery().map_or_else(HashSet::new, |recovery| {
        recovery.damaged_nodes.iter().copied().collect()
    });
    let mut projection = Project {
        data,
        language,
        tree,
        damaged,
        remaining: Limits::default().work,
        visits: 0,
    };
    projection.edits(tree.root, 0)
}

struct Project<'a, 'g> {
    data: &'a Value,
    language: &'g Language<'g>,
    tree: &'a SyntaxTree<'g>,
    damaged: HashSet<u32>,
    remaining: u64,
    visits: u64,
}

impl Project<'_, '_> {
    fn charge(&mut self, work: u64) -> Result<(), &'static str> {
        self.remaining = self
            .remaining
            .checked_sub(work)
            .ok_or("rewrite work limit exceeded")?;
        Ok(())
    }

    fn edits(&mut self, root: u32, depth: u32) -> Result<Vec<Value>, &'static str> {
        if depth > Limits::default().depth {
            return Err("rewrite nesting limit exceeded");
        }
        let mut edits = Vec::new();
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            self.visits += 1;
            if self.visits.is_multiple_of(256) && nitride_core::cancellation_requested() {
                return Err("syntax projection cancelled");
            }
            self.charge(1)?;
            let node = self.tree.nodes[id as usize];
            let rule = &self.language.rules[node.rule as usize];
            if node.span[0] == node.span[1] || self.tree.is_ambiguity(id) {
                continue;
            }
            if rule.lexical {
                if let Some(replacement) = self.data["token_expansions"][rule.name].as_str()
                    && !self.damaged.contains(&id)
                {
                    self.charge(replacement.len() as u64)?;
                    edits
                        .push(json!({"span":node.span,"rule":rule.name,"replacement":replacement}));
                }
                continue;
            }
            if let Some(template) = self.data["inline_rewrites"][rule.name].as_array()
                && let Some(parts) = self.expand(id, template, depth)?
            {
                edits.push(json!({"span":node.span,"rule":rule.name,"parts":parts}));
                continue;
            }
            pending.extend(self.tree.children(id).iter().rev().map(|edge| edge.node));
        }
        Ok(edits)
    }

    fn expand(
        &mut self,
        id: u32,
        template: &[Value],
        depth: u32,
    ) -> Result<Option<Vec<Value>>, &'static str> {
        let mut parts = Vec::new();
        for part in template {
            self.charge(1)?;
            if let Some(text) = part["text"].as_str() {
                self.charge(text.len() as u64)?;
                parts.push(part.clone());
            } else {
                let Some(child) = self.tree.field(id, part["field"].as_str().unwrap()) else {
                    return Ok(None);
                };
                let [start, end] = self.tree.nodes[child as usize].span;
                let mut copied = start;
                for mut edit in self.edits(child, depth + 1)? {
                    let span = |index| edit["span"][index].as_u64().unwrap() as u32;
                    let first = span(0);
                    if copied < first {
                        self.copy(&mut parts, copied, first)?;
                    }
                    copied = span(1);
                    if let Some(inner) = edit.get_mut("parts").and_then(Value::as_array_mut) {
                        parts.append(inner);
                    } else {
                        parts.push(json!({"text":edit["replacement"]}));
                    }
                }
                // A zero-width hole can be the cursor position of a missing
                // expression in the recovered tree.
                if copied < end || start == end {
                    self.copy(&mut parts, copied, end)?;
                }
            }
        }
        Ok(Some(parts))
    }

    fn copy(&mut self, parts: &mut Vec<Value>, start: u32, end: u32) -> Result<(), &'static str> {
        self.charge(u64::from(end - start))?;
        parts.push(json!({"span":[start,end]}));
        Ok(())
    }
}
