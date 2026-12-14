//! Structural syntax specialization. Ranking and storage stay in the runtime.
use super::*;

/// Most children a match of `e` can add to its rule's buffer: 0, 1, or 2
/// for more than one.
fn most_children(e: &Value) -> u8 {
    match e["kind"].as_str().unwrap_or("") {
        "ref" => 1,
        "label" | "scope" => most_children(&e["inner"]),
        "sequence" => e["items"].as_array().map_or(2, |items| {
            items
                .iter()
                .map(most_children)
                .fold(0u8, u8::saturating_add)
                .min(2)
        }),
        "choice" => e["items"].as_array().map_or(2, |items| {
            items.iter().map(most_children).max().unwrap_or(0)
        }),
        "repeat" => match (e["max"].as_u64(), most_children(&e["inner"])) {
            (Some(0), _) | (_, 0) => 0,
            (Some(1), inner) => inner,
            _ => 2,
        },
        "predicate" | "context" | "scan" | "literal" | "class" | "any" => 0,
        _ => 2,
    }
}

pub(super) fn generate(
    rules: &[Value],
    ids: &HashMap<&str, u16>,
    aliases: &[bool],
) -> Result<String, String> {
    fn bounded(e: &Value, depth: usize, remaining: &mut usize, global: &mut usize) -> bool {
        if depth > 64 || *remaining == 0 || *global == 0 {
            return false;
        }
        *remaining -= 1;
        *global -= 1;
        match e["kind"].as_str().unwrap_or("") {
            "sequence" | "choice" => e["items"]
                .as_array()
                .is_some_and(|a| a.iter().all(|e| bounded(e, depth + 1, remaining, global))),
            "label" | "repeat" | "predicate" | "scope" => {
                bounded(&e["inner"], depth + 1, remaining, global)
            }
            _ => true,
        }
    }
    let mut infixes = HashSet::new();
    for r in rules.iter().filter(|r| r["expr"]["kind"] == "pratt") {
        for name in strings(&r["expr"]["infixes"])? {
            infixes.insert(lookup(ids, name)? as usize);
        }
    }
    // Each rule's point identity.
    let points: Vec<u16> = (0..rules.len() as u16).collect();
    // Pass-through rules whose one child, if any, always stands in for them:
    // references to them may run their bodies in place.
    let inline: Vec<bool> = rules
        .iter()
        .enumerate()
        .map(|(id, r)| {
            aliases.get(id).copied().unwrap_or(false)
                && r["lexical"] != true
                && r["expr"]["kind"] != "pratt"
                && r["owner"].is_null()
                && r["except"].as_array().is_none_or(Vec::is_empty)
                && most_children(&r["expr"]) <= 1
        })
        .collect();
    let points = Tables { points, inline };
    let mut bodies = vec!["None".to_owned(); rules.len()];
    let mut tails = bodies.clone();
    let mut output = String::new();
    let mut global = 1_000_000;
    for (id, r) in rules.iter().enumerate() {
        // A shared context choice passes its operand through its arms; the
        // interpreter runs it.
        if r["lexical"] == true || r["expr"]["kind"] == "pratt" || r["operand_arms"] == true {
            continue;
        }
        let e = pair_surrogates(&r["expr"]);
        if !bounded(&e, 0, &mut 4096, &mut global) {
            continue;
        }
        let owner = if r["owner"].is_null() {
            None
        } else {
            Some(lookup(ids, text(&r["owner"])?)?)
        };
        if !matches!(e["kind"].as_str(), Some("predicate" | "class" | "any")) {
            let body = if owner.is_some() && e["kind"] == "sequence" {
                emit_parts(array(&e["items"])?, ids, &points, owner, 0, &mut 0)?
            } else {
                emit(&e, ids, &points, owner, 0, &mut 0)?
            };
            output += &function(&format!("nitride_syntax_{id}"), &body);
            bodies[id] = format!("Some(nitride_syntax_{id})");
        }
        if infixes.contains(&id) && e["kind"] == "sequence" {
            let parts = array(&e["items"])?;
            if parts.len() >= 2 {
                let body = emit_parts(&parts[1..], ids, &points, owner, 0, &mut 0)?;
                output += &function(&format!("nitride_tail_{id}"), &body);
                tails[id] = format!("Some(nitride_tail_{id})");
            }
        }
    }
    output += &format!(
        "#[allow(dead_code)]\npub static PARSER: nitride_core::CompiledParser = nitride_core::CompiledParser::new(&LEXERS,{},{});\n",
        list(bodies),
        list(tails)
    );
    Ok(output)
}
/// Rule facts shared by every emitted body.
struct Tables {
    /// Each rule's point identity.
    points: Vec<u16>,
    /// References that may run the rule's body in place.
    inline: Vec<bool>,
}
fn as_result(body: &str) -> String {
    if body.starts_with("c.interpret(") {
        body.strip_suffix('?')
            .expect("fallback expression result")
            .to_owned()
    } else {
        format!("Ok({body})")
    }
}
fn function(name: &str, body: &str) -> String {
    let result = as_result(body);
    format!(
        "#[allow(dead_code, unused_variables)]\nfn {name}(c:&mut nitride_core::SyntaxContext<'_, '_, '_>,_minimum:u32,d:u32)->Result<bool,nitride_core::Diagnostic>{{c.guard()?;{result}}}\n"
    )
}

fn emit_parts(
    parts: &[Value],
    ids: &HashMap<&str, u16>,
    points: &Tables,
    owner: Option<u16>,
    depth: u32,
    serial: &mut usize,
) -> Result<String, String> {
    let mut output = Vec::new();
    for (index, e) in parts.iter().enumerate() {
        output.push(emit(
            e,
            ids,
            points,
            if index + 1 == parts.len() {
                owner
            } else {
                None
            },
            depth,
            serial,
        )?);
    }
    Ok(conjunction(output))
}
fn conjunction(parts: Vec<String>) -> String {
    match parts.len() {
        0 => "true".into(),
        1 => parts.into_iter().next().unwrap(),
        _ => parts
            .into_iter()
            .map(|p| format!("({p})"))
            .collect::<Vec<_>>()
            .join(" && "),
    }
}
fn emit(
    e: &Value,
    ids: &HashMap<&str, u16>,
    points: &Tables,
    owner: Option<u16>,
    depth: u32,
    serial: &mut usize,
) -> Result<String, String> {
    let d = if depth == 0 {
        "d".to_owned()
    } else {
        format!("d+{depth}")
    };
    let next = depth + 1;
    let body = match text(&e["kind"])? {
        "literal" => format!("c.literal({})?", quoted(text(&e["text"])?)),
        "ref" => {
            let id = lookup(ids, text(&e["name"])?)?;
            format!(
                "c.{}({id},{},{d})?",
                if points.inline[id as usize] {
                    "alias_reference"
                } else {
                    "reference"
                },
                if owner.is_some_and(|o| points.points[o as usize] == points.points[id as usize]) {
                    "_minimum"
                } else {
                    "0"
                }
            )
        }
        "sequence" => conjunction(
            array(&e["items"])?
                .iter()
                .map(|e| emit(e, ids, points, None, next, serial))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        // Alternatives are generated; the parser picks candidates by the
        // static expression, as for an interpreted choice. Alternatives take
        // no extensible operand, as in the interpreter.
        "choice" => {
            let arms = array(&e["items"])?
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    Ok(format!(
                        "{index}=>{}",
                        as_result(&emit(item, ids, points, None, next, serial)?)
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            format!(
                "c.choice(&{},{d},|c,i|->Result<bool,nitride_core::Diagnostic>{{match i{{{},_=>Ok(false)}}}})?",
                emit_expr(e, ids)?,
                arms.join(",")
            )
        }
        "context" => format!("c.context({})", flag_bit(e)?),
        "scan" => {
            let boundary = text(&e["boundary"])?;
            let find = nitride_core::boundary::scan_finder_path(boundary)
                .ok_or_else(|| format!("unknown scan finder {boundary}"))?;
            format!("c.scan({find})")
        }
        "scope" => {
            let inner = emit(&e["inner"], ids, points, owner, next, serial)?;
            format!(
                "{{let saved=c.enter_scope({},{});let result=(||->Result<bool,nitride_core::Diagnostic>{{{}}})();c.leave_scope(saved);result?}}",
                flag_bit(e)?,
                e["value"].as_bool().ok_or("invalid scope value")?,
                as_result(&inner)
            )
        }
        "label" => format!(
            "{{let from=c.children_len();let matched={};c.label({},from,{d})?;matched}}",
            emit(&e["inner"], ids, points, owner, next, serial)?,
            quoted(text(&e["label"])?)
        ),
        "repeat" => {
            let min = e["min"].as_u64().ok_or("invalid repeat min")?;
            let max = e["max"].as_u64().ok_or("invalid repeat max")?;
            if max == 0 {
                "true".into()
            } else {
                let n = *serial;
                *serial += 1;
                let inner = emit(&e["inner"], ids, points, None, next, serial)?;
                let inner_result = if inner.starts_with("c.interpret(") {
                    as_result(&inner)
                } else {
                    format!(
                        "(||->Result<bool,nitride_core::Diagnostic>{{{}}})()",
                        as_result(&inner)
                    )
                };
                let result = if min == 0 {
                    "true".into()
                } else {
                    format!("count{n}>={min}u32")
                };
                format!(
                    "{{let mut count{n}=0u32;while count{n}<{max}u32{{let mark=c.begin_iteration({});let result={inner_result};let matched=c.end_iteration(mark,result,{})?;if !matched{{break;}}count{n}+=1;}}{result}}}",
                    max > 1,
                    max > 1
                )
            }
        }
        _ => {
            let owner = owner.map_or_else(|| "None".into(), |n| format!("Some({n})"));
            let minimum = if owner == "None" { "0" } else { "_minimum" };
            return Ok(format!(
                "c.interpret(&{},{owner},{minimum},{d})?",
                emit_expr(e, ids)?
            ));
        }
    };
    Ok(format!(
        "{{c.step({d})?;let matched={body};c.finish(matched)}}"
    ))
}
