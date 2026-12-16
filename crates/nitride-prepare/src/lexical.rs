//! Lowering of `lexical { … }` rule bodies (Nitrogen's counted runs and
//! bounded syntax groups) into the prepared expression model.
//!
//! A block becomes a `lexical` expression in its owner. Fragments expand in
//! place. Each `inline syntax` use becomes a `node` expression over the
//! declaration's body, and the declaration a node-kind rule named after its
//! owner (`Owner.Name`) that is never called. `text(E)` builds one leaf of
//! the owner's `Owner.Text` kind. Each width captured by the `match`
//! sequence's initial elements gets a slot; `parse(R)` is an ordinary
//! reference; a `bounded` group names its finder's host name.
use crate::parser::{Module, Rule};
use crate::{PrepareError, Source};
use nitride_core::natives::Natives;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const ELEMENTS: &[&str] = &["capture", "run", "text", "spaced", "parse", "bounded"];

fn span(e: &Value) -> [usize; 2] {
    [
        e["_span"][0].as_u64().unwrap_or(0) as usize,
        e["_span"][1].as_u64().unwrap_or(0) as usize,
    ]
}

/// The first expression in `e` whose kind `test` accepts.
fn find<'v>(e: &'v Value, test: &impl Fn(&str) -> bool) -> Option<&'v Value> {
    if e["kind"].as_str().is_some_and(test) {
        return Some(e);
    }
    e["items"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(e.get("inner"))
        .find_map(|child| find(child, test))
}

/// Lowers `expr`, the body of rule `owner`, in place; the node kinds it
/// introduces are appended to `kinds`, unnormalized.
pub(crate) fn lower(
    expr: &mut Value,
    owner: &str,
    rule: &Rule,
    module: &Module,
    source: &Source,
    natives: &Natives,
    kinds: &mut Vec<Value>,
) -> Result<(), PrepareError> {
    if expr["kind"] != "lexical" {
        if let Some(found) = find(expr, &|kind| kind == "lexical" || ELEMENTS.contains(&kind)) {
            return Err(source.error(
                span(found),
                if found["kind"] == "lexical" {
                    "a lexical block must be the whole body of a syntax rule or alternative"
                } else {
                    "counted runs, text, spaced, parse and bounded appear only in a lexical block"
                },
            ));
        }
        return Ok(());
    }
    if rule.lexical {
        return Err(source.error(rule.span, "a token cannot have a lexical block body"));
    }
    let mut locals = HashMap::new();
    for local in expr["locals"].as_array().into_iter().flatten() {
        let name = local["name"].as_str().unwrap_or_default().to_owned();
        let inline = local["inline"] == true;
        if inline && name == "Text" {
            return Err(source.error(
                span(local),
                "inline syntax Text would collide with the block's text leaves",
            ));
        }
        if locals
            .insert(name.clone(), (inline, local["expr"].clone()))
            .is_some()
        {
            return Err(source.error(span(local), format!("duplicate lexical declaration {name}")));
        }
    }
    // Widths are bound by captures among the initial elements of `match`, so
    // every declaration that uses one runs after it is bound.
    let body = &expr["inner"];
    let items: Vec<&Value> = match body["items"].as_array() {
        Some(items) if body["kind"] == "sequence" => items.iter().collect(),
        _ => vec![body],
    };
    let mut widths: Vec<String> = Vec::new();
    for item in items {
        let mut bare = item;
        while bare["kind"] == "label" {
            bare = &bare["inner"];
        }
        if bare["kind"] != "capture" {
            break;
        }
        let name = bare["width"].as_str().unwrap_or_default().to_owned();
        if widths.contains(&name) {
            return Err(source.error(span(bare), format!("width {name} is captured twice")));
        }
        widths.push(name);
    }
    if widths.len() > nitride_core::WIDTH_SLOTS {
        return Err(source.error(
            span(body),
            format!(
                "a lexical block captures at most {} widths",
                nitride_core::WIDTH_SLOTS
            ),
        ));
    }
    let mut lowering = Lowering {
        owner,
        module,
        source,
        natives,
        locals,
        widths,
        kinds,
        declared: HashSet::new(),
        captured: HashSet::new(),
        text: false,
    };
    let inner = lowering.expand(body, &mut Vec::new(), false)?;
    if lowering.text {
        lowering
            .kinds
            .push(json!({"name":format!("{owner}.Text"),"lexical":true,
            "expr":{"kind":"any"},"clauses":[],"except":[],"precedence":null,"owner":null,
            "associativity":null}));
    }
    *expr = json!({"kind":"lexical","inner":inner,"_span":expr["_span"]});
    Ok(())
}

struct Lowering<'a> {
    owner: &'a str,
    module: &'a Module,
    source: &'a Source,
    natives: &'a Natives,
    locals: HashMap<String, (bool, Value)>,
    widths: Vec<String>,
    kinds: &'a mut Vec<Value>,
    /// Inline syntax kinds already appended.
    declared: HashSet<String>,
    /// Widths whose capture has been lowered.
    captured: HashSet<String>,
    text: bool,
}

impl Lowering<'_> {
    fn slot(&self, e: &Value) -> Result<usize, PrepareError> {
        let name = e["width"].as_str().unwrap_or_default();
        self.widths.iter().position(|w| w == name).ok_or_else(|| {
            self.source.error(
                span(e),
                format!("width {name} is not captured by an initial element of match"),
            )
        })
    }

    fn expand(
        &mut self,
        e: &Value,
        stack: &mut Vec<String>,
        in_text: bool,
    ) -> Result<Value, PrepareError> {
        let at = span(e);
        Ok(match e["kind"].as_str().unwrap_or_default() {
            "ref" => {
                let name = e["name"].as_str().unwrap_or_default().to_owned();
                let Some((inline, body)) = self.locals.get(&name).cloned() else {
                    return Ok(e.clone());
                };
                if stack.contains(&name) {
                    return Err(self
                        .source
                        .error(at, format!("lexical declaration {name} refers to itself")));
                }
                stack.push(name.clone());
                let lowered = self.expand(&body, stack, in_text)?;
                stack.pop();
                if !inline {
                    return Ok(lowered);
                }
                let kind = format!("{}.{name}", self.owner);
                if self.declared.insert(kind.clone()) {
                    self.kinds
                        .push(json!({"name":kind,"lexical":false,"expr":lowered.clone(),
                        "clauses":[],"except":[],"precedence":null,"owner":null,
                        "associativity":null}));
                }
                json!({"kind":"node","rule":kind,"inner":lowered})
            }
            "capture" => {
                let slot = self.slot(e)?;
                if !self.captured.insert(self.widths[slot].clone()) {
                    return Err(self.source.error(at, "a width is captured once"));
                }
                json!({"kind":"capture","slot":slot,"char":e["char"],"min":e["min"]})
            }
            "run" => {
                let slot = self.slot(e)?;
                if nitride_core::RunMode::named(e["mode"].as_str().unwrap_or_default()).is_none() {
                    return Err(self.source.error(at, "unknown run mode"));
                }
                json!({"kind":"run","slot":slot,"char":e["char"],"mode":e["mode"]})
            }
            "text" => {
                if in_text {
                    return Err(self.source.error(at, "text cannot nest"));
                }
                let inner = self.expand(&e["inner"], stack, true)?;
                self.text = true;
                json!({"kind":"text","rule":format!("{}.Text", self.owner),"inner":inner})
            }
            "spaced" => {
                json!({"kind":"spaced","inner":self.expand(&e["inner"], stack, in_text)?})
            }
            "parse" => {
                if in_text {
                    return Err(self.source.error(at, "parse cannot appear inside text"));
                }
                json!({"kind":"ref","name":e["name"],"_span":e["_span"]})
            }
            "bounded" => {
                if in_text {
                    return Err(self.source.error(at, "bounded cannot appear inside text"));
                }
                let name = e["boundary"].as_str().unwrap_or_default();
                let Some((_, target, _)) =
                    self.module.boundaries.iter().find(|(n, _, _)| n == name)
                else {
                    return Err(self.source.error(at, format!("unknown boundary {name}")));
                };
                if self.natives.boundary(target).is_none() {
                    return Err(self.source.error(
                        at,
                        format!(
                            "boundary finder {target} is not provided by this program (available: {})",
                            self.natives.boundary_names()
                        ),
                    ));
                }
                if find(&e["inner"], &|kind| kind == "capture" || kind == "bounded").is_some() {
                    return Err(self
                        .source
                        .error(at, "a bounded group holds only ordinary syntax calls"));
                }
                json!({"kind":"bounded","boundary":target,
                    "inner":self.expand(&e["inner"], stack, in_text)?})
            }
            "scan" => {
                return Err(self
                    .source
                    .error(at, "scan tests are not supported inside a lexical block"));
            }
            "lexical" => return Err(self.source.error(at, "a lexical block cannot nest")),
            _ => {
                let mut out = e.clone();
                if let Some(items) = e["items"].as_array() {
                    out["items"] = Value::Array(
                        items
                            .iter()
                            .map(|item| self.expand(item, stack, in_text))
                            .collect::<Result<_, _>>()?,
                    );
                }
                if let Some(inner) = e.get("inner") {
                    out["inner"] = self.expand(inner, stack, in_text)?;
                }
                out
            }
        })
    }
}
