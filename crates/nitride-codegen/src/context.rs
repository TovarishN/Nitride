//! Scoped parse context, carried by the parsers at run time.
//!
//! A grammar's `context` flags are Boolean and every parse starts with all of
//! them false. `with(Flag = v) e` parses `e` with one flag replaced and
//! `context(Flag)` tests it without consuming input. Both contribute no node.
//!
//! The parsers keep the flags as a bit set. Each rule records the flags it
//! (transitively) reads before a scope of its own replaces them; memo, facts
//! and incremental reuse key on the rule and the caller's flags masked by
//! those, so a result computed under one context never answers a lookup under
//! another. Earlier versions instantiated each rule per reachable context;
//! that multiplies with every independent flag and exceeded the rule limit
//! for CSNitrogen's C# 9 and later profiles.
use serde_json::{Value, json};
use std::collections::HashMap;

fn text(v: &Value) -> Result<&str, String> {
    v.as_str().ok_or_else(|| "expected string".into())
}

/// The prepared data with each flag name resolved to its bit (`bit` on every
/// `context` and `scope` expression), each rule's `reads` mask and its alias
/// decision. Data without context flags is returned unchanged.
pub(crate) fn specialize(data: &Value) -> Result<Option<Value>, String> {
    let Some(flags) = data.get("contexts") else {
        return Ok(None);
    };
    let flags: Vec<&str> = flags
        .as_array()
        .ok_or("contexts must be a list")?
        .iter()
        .map(text)
        .collect::<Result<_, _>>()?;
    if flags.len() > 64 {
        return Err("more than 64 context flags".into());
    }
    let mut bits = HashMap::new();
    for (i, flag) in flags.iter().enumerate() {
        if bits.insert(*flag, i as u8).is_some() {
            return Err("duplicate context flag".into());
        }
    }
    let rules = data["rules"].as_array().ok_or("rules must be a list")?;
    let mut ids = HashMap::new();
    for (i, rule) in rules.iter().enumerate() {
        ids.insert(text(&rule["name"])?, i);
    }
    let lookup = |name: &str| ids.get(name).copied().ok_or(format!("unknown rule {name}"));
    let bit = |e: &Value| -> Result<u8, String> {
        bits.get(text(&e["name"])?)
            .copied()
            .ok_or_else(|| format!("unknown context flag {}", e["name"]))
    };
    let flag = |e: &Value| -> Result<u64, String> { Ok(1u64 << bit(e)?) };

    // The flags each rule reads before any scope of its own replaces them.
    fn reads(
        e: &Value,
        deps: &[u64],
        lookup: &impl Fn(&str) -> Result<usize, String>,
        flag: &impl Fn(&Value) -> Result<u64, String>,
    ) -> Result<u64, String> {
        Ok(match e["kind"].as_str() {
            Some("context") => flag(e)?,
            Some("scope") => reads(&e["inner"], deps, lookup, flag)? & !flag(e)?,
            Some("ref") => deps[lookup(text(&e["name"])?)?],
            Some("pratt") => {
                let mut found = 0;
                for key in ["prefixes", "infixes"] {
                    for name in e[key].as_array().ok_or("invalid pratt")? {
                        found |= deps[lookup(text(name)?)?];
                    }
                }
                found
            }
            _ => {
                let mut found = 0;
                for child in e["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(e.get("inner"))
                {
                    found |= reads(child, deps, lookup, flag)?;
                }
                found
            }
        })
    }
    let mut deps = vec![0u64; rules.len()];
    loop {
        let mut changed = false;
        for (i, rule) in rules.iter().enumerate() {
            let mut found = reads(&rule["expr"], &deps, &lookup, &flag)?;
            // An alternative shares its point's dependencies, and a point's
            // (`pratt` above) are its alternatives': a point's memoized
            // result is the winner among them.
            if let Some(owner) = rule["owner"].as_str() {
                found |= deps[lookup(owner)?];
            }
            if found & !deps[i] != 0 {
                deps[i] |= found;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if let Some(rule) = rules
        .iter()
        .zip(&deps)
        .find(|(r, d)| **d != 0 && r["lexical"] == true)
    {
        return Err(format!("token {} cannot use parse context", rule.0["name"]));
    }
    let mut output = Vec::with_capacity(rules.len());
    for (rule, reads) in rules.iter().zip(&deps) {
        let mut out = rule.clone();
        // Alias rules build no node. As in Nitrogen, a scope is seen through
        // but a context test is not a reference or literal.
        let mut unscoped = rule.clone();
        unscoped["expr"] = without_scopes(&rule["expr"]);
        out["alias"] = json!(crate::alias_rule(&unscoped));
        out["reads"] = json!(reads);
        out["operand_arms"] = json!(!rule["owner"].is_null() && shared_choice(&rule["expr"]));
        out["expr"] = resolve(&rule["expr"], &bit)?;
        output.push(out);
    }
    let mut data = data.clone();
    data.as_object_mut().unwrap().remove("contexts");
    data["rules"] = json!(output);
    Ok(Some(data))
}

/// The expression with each `context` and `scope` given its flag's `bit`.
fn resolve(e: &Value, bit: &impl Fn(&Value) -> Result<u8, String>) -> Result<Value, String> {
    let mut out = e.clone();
    if matches!(e["kind"].as_str(), Some("context" | "scope")) {
        out["bit"] = json!(bit(e)?);
    }
    if let Some(items) = e["items"].as_array() {
        out["items"] = json!(
            items
                .iter()
                .map(|i| resolve(i, bit))
                .collect::<Result<Vec<_>, _>>()?
        );
    }
    if let Some(inner) = e.get("inner") {
        out["inner"] = resolve(inner, bit)?;
    }
    Ok(out)
}

/// Nitrogen's shared context choice (`GrammarContextSyntax.SharedChoice`):
/// through scopes, a choice of two or more arms that contains context and
/// whose arms are alike once scopes and node-less elements (context tests,
/// predicates) are removed. Each arm's final element is then the operand.
fn shared_choice(mut e: &Value) -> bool {
    while e["kind"] == "scope" {
        e = &e["inner"];
    }
    let Some(arms) = e["items"]
        .as_array()
        .filter(|a| e["kind"] == "choice" && a.len() >= 2)
    else {
        return false;
    };
    fn contains_context(e: &Value) -> bool {
        matches!(e["kind"].as_str(), Some("context" | "scope"))
            || (e["items"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(e.get("inner")))
            .any(contains_context)
    }
    fn no_node(e: &Value) -> bool {
        match e["kind"].as_str() {
            Some("label" | "scope") => no_node(&e["inner"]),
            Some("predicate" | "context" | "scan") => true,
            _ => false,
        }
    }
    fn material(e: &Value) -> Value {
        match e["kind"].as_str() {
            Some("scope") => material(&e["inner"]),
            Some("sequence") => json!({"kind":"sequence","items":
                e["items"].as_array().into_iter().flatten()
                    .filter(|i| !no_node(i)).map(material).collect::<Vec<_>>()}),
            Some("choice") => json!({"kind":"choice","items":
                e["items"].as_array().into_iter().flatten().map(material).collect::<Vec<_>>()}),
            Some("label" | "repeat") => {
                let mut out = e.clone();
                out["inner"] = material(&e["inner"]);
                out
            }
            _ => e.clone(),
        }
    }
    let shape = material(&arms[0]);
    contains_context(e) && arms[1..].iter().all(|a| material(a) == shape)
}

/// The expression with every scope replaced by its body.
fn without_scopes(e: &Value) -> Value {
    if e["kind"] == "scope" {
        return without_scopes(&e["inner"]);
    }
    let mut out = e.clone();
    if let Some(items) = e["items"].as_array() {
        out["items"] = json!(items.iter().map(without_scopes).collect::<Vec<_>>());
    }
    if let Some(inner) = e.get("inner") {
        out["inner"] = without_scopes(inner);
    }
    out
}
