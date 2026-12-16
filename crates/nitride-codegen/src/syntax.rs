//! Structural syntax specialization. Ranking and storage stay in the runtime.
use super::*;

pub(super) fn generate(
    rules: &[Value],
    ids: &HashMap<&str, u16>,
    aliases: &[bool],
    starts: &[nitride_core::RuleStart],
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
    let mut global = 1_000_000;
    let mut calls = Vec::with_capacity(rules.len());
    let mut exprs = Vec::with_capacity(rules.len());
    for r in rules {
        let mut expr = None;
        calls.push(if r["lexical"] == true {
            Call::Token
        } else if r["expr"]["kind"] == "pratt" {
            Call::Point
        } else {
            let e = pair_surrogates(&r["expr"]);
            if bounded(&e, 0, &mut 4096, &mut global) {
                // `Parser::rule` remembers a lexical block's result for the
                // other alternatives that start with it.
                let direct = !matches!(e["kind"].as_str(), Some("class" | "any" | "lexical"));
                expr = Some(e);
                if direct { Call::Direct } else { Call::General }
            } else {
                Call::General
            }
        });
        exprs.push(expr);
    }
    let mut emitter = Emitter {
        ids,
        calls,
        starts,
        labels: HashMap::new(),
        pending: None,
        arms: false,
    };
    let mut bodies = vec!["None".to_owned(); rules.len()];
    let mut tails = bodies.clone();
    let mut direct = bodies.clone();
    let mut output = String::new();
    for (id, r) in rules.iter().enumerate() {
        let Some(e) = exprs[id].take() else {
            continue;
        };
        let owner = if r["owner"].is_null() {
            None
        } else {
            Some(lookup(ids, text(&r["owner"])?)?)
        };
        if emitter.calls[id] == Call::Direct {
            emitter.arms = r["operand_arms"] == true;
            let body = if emitter.arms || owner.is_none() || e["kind"] != "sequence" {
                emitter.block(&e, owner, 0)?
            } else {
                emitter.parts(array(&e["items"])?, owner)?
            };
            emitter.arms = false;
            output += &function(&format!("nitride_syntax_{id}"), &body);
            output += &format!(
                "#[allow(dead_code)]\nfn nitride_rule_{id}(c:&mut nitride_core::SyntaxContext<'_, '_, '_>,minimum:u32,d:u32)->Result<bool,nitride_core::Stop>{{c.enter::<{},{},{}>({id},minimum,d,nitride_syntax_{id})}}\n",
                aliases.get(id).copied().unwrap_or(false),
                owner.is_some(),
                r["except"]
                    .as_array()
                    .is_some_and(|texts| !texts.is_empty()),
            );
            bodies[id] = format!("Some(nitride_syntax_{id})");
            direct[id] = format!("Some(nitride_rule_{id})");
        }
        if infixes.contains(&id) && e["kind"] == "sequence" {
            let parts = array(&e["items"])?;
            if parts.len() >= 2 {
                let body = emitter.parts(&parts[1..], owner)?;
                output += &function(&format!("nitride_tail_{id}"), &body);
                tails[id] = format!("Some(nitride_tail_{id})");
            }
        }
    }
    output += &format!(
        "#[allow(dead_code)]\npub static PARSER: nitride_core::CompiledParser = nitride_core::CompiledParser::new(&LEXERS,{},{},{});\n",
        list(bodies),
        list(tails),
        list(direct)
    );
    Ok(output)
}
/// How generated code calls a rule.
#[derive(Clone, Copy, PartialEq)]
enum Call {
    /// Its own generated function.
    Direct,
    /// A lexical rule's scanner.
    Token,
    /// An extensible point's operator table.
    Point,
    /// The runtime's general rule call.
    General,
}
/// Emits bodies as boolean expressions. Every expression is one logical step,
/// but steps entered at one position are charged together, by the first
/// emitted code that could move or fail: `pending` holds their number and the
/// deepest one's depth until then.
struct Emitter<'a> {
    ids: &'a HashMap<&'a str, u16>,
    calls: Vec<Call>,
    starts: &'a [nitride_core::RuleStart],
    /// Labels in order of first use.
    labels: HashMap<String, usize>,
    pending: Option<(u32, u32)>,
    /// Emitting a shared context choice (`Rule::operand_arms`), whose operand
    /// passes through choices and to the last part of sequences.
    arms: bool,
}
fn as_result(body: &str) -> String {
    if body.starts_with("c.interpret(") {
        // A body that is one interpreted call already is a result.
        body.strip_suffix('?')
            .expect("interpreted call's result")
            .to_owned()
    } else {
        format!("Ok({body})")
    }
}
/// The result of `body`, which may stop, for the code around it to handle.
fn attempt(body: &str) -> String {
    let result = as_result(body);
    if body.starts_with("c.interpret(") {
        result
    } else {
        format!("(||->Result<bool,nitride_core::Stop>{{{result}}})()")
    }
}
fn function(name: &str, body: &str) -> String {
    let result = as_result(body);
    format!(
        "#[allow(dead_code, unused_variables)]\nfn {name}(c:&mut nitride_core::SyntaxContext<'_, '_, '_>,_minimum:u32,d:u32)->Result<bool,nitride_core::Stop>{{c.guard()?;{result}}}\n"
    )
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
fn at_depth(depth: u32) -> String {
    if depth == 0 {
        "d".to_owned()
    } else {
        format!("d+{depth}")
    }
}
impl Emitter<'_> {
    /// Adds the step of an expression entered at `depth`.
    fn step(&mut self, depth: u32) {
        let (steps, deepest) = self.pending.unwrap_or((0, 0));
        self.pending = Some((steps + 1, deepest.max(depth)));
    }
    /// `code` after the pending charges.
    fn charged(&mut self, code: String) -> String {
        match self.pending.take() {
            Some((steps, depth)) => {
                format!("{{c.charge({steps},{})?;{code}}}", at_depth(depth))
            }
            None => code,
        }
    }
    /// The parts of a sequence whose own step is not charged.
    fn parts(&mut self, parts: &[Value], owner: Option<u16>) -> Result<String, String> {
        let mut output = Vec::new();
        for (index, e) in parts.iter().enumerate() {
            let owner = owner.filter(|_| index + 1 == parts.len());
            output.push(self.emit(e, owner, 0)?);
        }
        debug_assert!(self.pending.is_none());
        Ok(conjunction(output))
    }
    /// An expression whose steps are charged on their own: the enclosing
    /// ones have been.
    fn block(&mut self, e: &Value, owner: Option<u16>, depth: u32) -> Result<String, String> {
        debug_assert!(self.pending.is_none());
        let body = self.emit(e, owner, depth)?;
        debug_assert!(self.pending.is_none());
        Ok(body)
    }
    /// Emits `e`, leaving no charge pending.
    fn emit(&mut self, e: &Value, owner: Option<u16>, depth: u32) -> Result<String, String> {
        let d = at_depth(depth);
        let next = depth + 1;
        let kind = text(&e["kind"])?;
        match kind {
            "literal" | "ref" | "sequence" | "choice" | "context" | "scan" | "scope" | "label"
            | "repeat" | "predicate" => self.step(depth),
            // The interpreter charges its own steps.
            _ => {
                let owner = owner.map_or_else(|| "None".into(), |n| format!("Some({n})"));
                let minimum = if owner == "None" { "0" } else { "_minimum" };
                let call = format!(
                    "c.interpret(&{},{owner},{minimum},{d})?",
                    emit_expr(e, self.ids)?
                );
                return Ok(self.charged(call));
            }
        }
        Ok(match kind {
            "literal" => {
                let text = text(&e["text"])?;
                let keyword = text.starts_with(|c: char| c.is_alphabetic() || c == '_')
                    && text.chars().all(|c| c.is_alphanumeric() || c == '_');
                self.charged(format!(
                    "c.literal::<{},{keyword}>(b\"{}\")?",
                    text.len(),
                    text.as_bytes().escape_ascii()
                ))
            }
            "ref" => {
                let id = lookup(self.ids, text(&e["name"])?)?;
                let minimum = if owner == Some(id) { "_minimum" } else { "0" };
                let (ascii, wide, nullable) = self.starts[id as usize].parts();
                let start = format!(
                    "const{{nitride_core::RuleStart::new([{:#x},{:#x}],{wide},{nullable})}}",
                    ascii[0], ascii[1]
                );
                self.charged(match self.calls[id as usize] {
                    Call::Direct => {
                        format!("c.reference({id},{start},{minimum},{d},nitride_rule_{id})?")
                    }
                    Call::Token => format!("c.token({id},{start},{d})?"),
                    Call::Point => format!("c.point({id},{start},{minimum},{d})?"),
                    Call::General => format!("c.call({id},{minimum},{d})?"),
                })
            }
            "sequence" => {
                let items = array(&e["items"])?;
                let operand = owner.filter(|_| self.arms);
                let parts = items
                    .iter()
                    .enumerate()
                    .map(|(index, e)| {
                        let owner = operand.filter(|_| index + 1 == items.len());
                        self.emit(e, owner, next)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                // An empty sequence still charges its step.
                let body = conjunction(parts);
                self.charged(body)
            }
            // Alternatives are generated; the parser picks candidates by the
            // static expression, as for an interpreted choice.
            "choice" => {
                let pending = self.pending.take();
                let operand = owner.filter(|_| self.arms);
                let arms = array(&e["items"])?
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        let body = self.block(item, operand, next)?;
                        Ok(format!("{index}=>{}", as_result(&body)))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                self.pending = pending;
                self.charged(format!(
                    "{{let matched=c.choice(&{},{d},|c,i|->Result<bool,nitride_core::Stop>{{match i{{{},_=>Ok(false)}}}})?;c.finish(matched)}}",
                    emit_expr(e, self.ids)?,
                    arms.join(",")
                ))
            }
            "context" => self.charged(format!(
                "{{let matched=c.context({});c.finish(matched)}}",
                flag_bit(e)?
            )),
            "scan" => {
                let boundary = text(&e["boundary"])?;
                let find = nitride_core::boundary::scan_finder_path(boundary)
                    .ok_or_else(|| format!("unknown scan finder {boundary}"))?;
                self.charged(format!("{{let matched=c.scan({find});c.finish(matched)}}"))
            }
            "scope" => {
                let inner = self.emit(&e["inner"], owner, next)?;
                format!(
                    "{{let saved=c.enter_scope({},{});let result=(||->Result<bool,nitride_core::Stop>{{{}}})();c.leave_scope(saved);result?}}",
                    flag_bit(e)?,
                    e["value"].as_bool().ok_or("invalid scope value")?,
                    as_result(&inner)
                )
            }
            // The steps so far are charged inside the test, at its position.
            "predicate" => {
                let inner = self.emit(&e["inner"], None, next)?;
                format!(
                    "{{let mark=c.begin_test();let result={};c.end_test(mark,result,{})?}}",
                    attempt(&inner),
                    e["positive"].as_bool().ok_or("invalid predicate")?
                )
            }
            "label" => {
                let label = text(&e["label"])?;
                let inner = self.emit(&e["inner"], owner, next)?;
                let count = self.labels.len();
                let index = *self.labels.entry(label.to_owned()).or_insert(count);
                format!(
                    "{{let from=c.children_len();let matched={inner};c.label({index},{},from,{d})?;matched}}",
                    quoted(label)
                )
            }
            _ => {
                let min = e["min"].as_u64().ok_or("invalid repeat min")?;
                let max = e["max"].as_u64().ok_or("invalid repeat max")?;
                if max == 0 {
                    return Ok(self.charged("true".into()));
                }
                let pending = self.pending.take();
                let inner = self.block(&e["inner"], None, next)?;
                let inner = attempt(&inner);
                self.pending = pending;
                // Nested repeats shadow this one's count only inside its body.
                let many = max > 1;
                let result = if min == 0 {
                    "true".into()
                } else {
                    format!("c.finish(count>={min}u32)")
                };
                self.charged(format!(
                    "{{let mut count=0u32;while count<{max}u32{{let mark=c.begin_iteration({many});let result={inner};let matched=c.end_iteration(mark,result,{many})?;if !matched{{break;}}count+=1;}}{result}}}"
                ))
            }
        })
    }
}
