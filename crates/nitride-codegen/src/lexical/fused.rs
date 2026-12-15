//! Exact first-byte traces. Unknown suffixes decline.
use serde_json::Value;
use std::collections::HashMap;

/// The rules a trace may call: the same ones the emitted scanners call.
pub(super) struct Rules<'a> {
    pub rules: &'a [Value],
    pub ids: &'a HashMap<&'a str, u16>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Decision {
    pub work: u16,
    pub depth: u8,
    pub observed: u32,
    pub matched: bool,
    pub advance: bool,
}
impl Decision {
    fn absorb(&mut self, other: Self) -> Option<()> {
        self.work = self.work.checked_add(other.work)?;
        self.depth = self.depth.max(other.depth);
        self.observed = self.observed.max(other.observed);
        Some(())
    }
}
pub(super) fn plan(expr: &Value, rules: &Rules) -> Option<[Decision; 128]> {
    let entries: [Decision; 128] = std::array::from_fn(|byte| {
        trace(expr, byte as u8, rules)
            .filter(|d| d.work >= 4)
            .unwrap_or_default()
    });
    entries.iter().any(|d| d.work != 0).then_some(entries)
}
/// A repeat's batched iterations: the bytes that share one successful
/// single-byte trace, and that trace.
pub(super) struct Run {
    pub mask: [u64; 2],
    pub work: u16,
    pub depth: u8,
    pub observed: u32,
}
/// Largest uniform group of successful single-byte traces.
pub(super) fn run_plan(expr: &Value, rules: &Rules) -> Option<Run> {
    let mut groups = std::collections::BTreeMap::<(u16, u8, u32), [u64; 2]>::new();
    for byte in 0..128u8 {
        if let Some(t) = trace(expr, byte, rules)
            .filter(|t| t.matched && t.advance && t.observed != 0 && t.work != 0)
        {
            let mask = groups.entry((t.work, t.depth, t.observed)).or_default();
            mask[byte as usize / 64] |= 1u64 << (byte % 64);
        }
    }
    groups
        .into_iter()
        .max_by_key(|(_, m)| m[0].count_ones() + m[1].count_ones())
        .filter(|(_, m)| m[0].count_ones() + m[1].count_ones() >= 4)
        .map(|((work, depth, observed), mask)| Run {
            mask,
            work,
            depth,
            observed,
        })
}
fn trace(expr: &Value, byte: u8, rules: &Rules) -> Option<Decision> {
    if !byte.is_ascii() {
        return None;
    }
    eval(expr, byte, 0, &mut 4096, rules)
}
fn eval(
    expr: &Value,
    byte: u8,
    depth: u8,
    remaining: &mut usize,
    rules: &Rules,
) -> Option<Decision> {
    if depth > 64 || *remaining == 0 {
        return None;
    }
    *remaining -= 1;
    let mut result = Decision {
        work: 1,
        depth,
        ..Default::default()
    };
    let next = depth.checked_add(1)?;
    match expr["kind"].as_str()? {
        "class" => {
            let mut hit = false;
            for range in expr["ranges"].as_array()? {
                let low = range.get(0)?.as_u64()?;
                let high = range.get(1)?.as_u64()?;
                hit |= low <= u64::from(byte) && u64::from(byte) <= high;
            }
            result.observed = 1;
            result.matched = hit != (expr["negated"] == true);
            result.advance = result.matched;
        }
        "any" => {
            result.observed = 1;
            result.matched = true;
            result.advance = true;
        }
        "literal" => {
            let text = expr["text"].as_str()?;
            result.observed = u32::try_from(text.len()).ok()?;
            if text.is_empty() {
                result.matched = true;
            } else if text.as_bytes()[0] == byte {
                if text.len() != 1 {
                    return None;
                }
                result.matched = true;
                result.advance = true;
            }
        }
        "sequence" => {
            result.matched = true;
            for part in expr["items"].as_array()? {
                if result.advance {
                    return None;
                }
                let child = eval(part, byte, next, remaining, rules)?;
                result.absorb(child)?;
                result.advance = child.advance;
                if !child.matched {
                    result.matched = false;
                    break;
                }
            }
        }
        "choice" => {
            for part in expr["items"].as_array()? {
                let child = eval(part, byte, next, remaining, rules)?;
                result.absorb(child)?;
                if child.matched {
                    result.matched = true;
                    result.advance = child.advance;
                    break;
                }
                if child.advance {
                    return None;
                }
            }
        }
        "label" => {
            let child = eval(&expr["inner"], byte, next, remaining, rules)?;
            result.absorb(child)?;
            result.matched = child.matched;
            result.advance = child.advance;
        }
        "predicate" => {
            let child = eval(&expr["inner"], byte, next, remaining, rules)?;
            result.absorb(child)?;
            result.matched = child.matched == (expr["positive"] == true);
        }
        "repeat" => {
            let min = expr["min"].as_u64()?;
            let max = expr["max"].as_u64()?;
            if min > max || max > u64::from(u32::MAX) {
                return None;
            }
            if max == 0 {
                result.matched = true;
            } else {
                let child = eval(&expr["inner"], byte, next, remaining, rules)?;
                result.absorb(child)?;
                if !child.matched {
                    result.matched = min == 0;
                } else if max == 1 {
                    result.matched = true;
                    result.advance = child.advance;
                } else {
                    return None;
                }
            }
        }
        "ref" => {
            let rule = &rules.rules[*rules.ids.get(expr["name"].as_str()?)? as usize];
            // The callback excludes spellings after its body; one that a
            // single byte or nothing can spell would change the outcome.
            if rule["except"]
                .as_array()?
                .iter()
                .any(|text| text.as_str().is_none_or(|t| t.len() < 2))
            {
                return None;
            }
            // The callback's entry, then its body one level deeper.
            result.absorb(Decision {
                work: 1,
                depth: next,
                ..Default::default()
            })?;
            let child = eval(&rule["expr"], byte, next.checked_add(1)?, remaining, rules)?;
            result.absorb(child)?;
            result.matched = child.matched;
            // A callback that matched nothing restores its start.
            result.advance = child.advance;
        }
        _ => return None,
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::{Decision, Rules};
    use serde_json::{Value, json};
    use std::collections::HashMap;
    fn with<R>(rules: &[(&str, Value)], run: impl FnOnce(&Rules) -> R) -> R {
        let ids: HashMap<_, _> = rules.iter().map(|(name, _)| *name).zip(0..).collect();
        let rules: Vec<_> = rules.iter().map(|(_, rule)| rule.clone()).collect();
        run(&Rules {
            rules: &rules,
            ids: &ids,
        })
    }
    fn trace(e: &Value, byte: u8) -> Option<Decision> {
        with(&[], |rules| super::trace(e, byte, rules))
    }
    fn plan(e: &Value) -> Option<[Decision; 128]> {
        with(&[], |rules| super::plan(e, rules))
    }
    /// A run's mask, work, depth and reach.
    type Run = ([u64; 2], u16, u8, u32);
    fn run_in(rules: &[(&str, Value)], e: &Value) -> Option<Run> {
        with(rules, |rules| super::run_plan(e, rules))
            .map(|run| (run.mask, run.work, run.depth, run.observed))
    }
    fn run_plan(e: &Value) -> Option<Run> {
        run_in(&[], e)
    }
    fn class() -> serde_json::Value {
        json!({"kind":"class","ranges":[[97,97]],"negated":false})
    }
    #[test]
    fn runs_group_exact_advancing_traces() {
        let lower = json!({"kind":"class","ranges":[[97,122]],"negated":false});
        assert_eq!(
            run_plan(&lower),
            Some(([0, ((1u64 << 26) - 1) << 33], 1, 0, 1))
        );
        let e = json!({"kind":"choice","items":[lower,{"kind":"ref","name":"Escape"}]});
        assert_eq!(run_plan(&e), Some(([0, ((1u64 << 26) - 1) << 33], 2, 1, 1)));
        assert!(run_plan(&json!({"kind":"ref","name":"Lower"})).is_none());
        assert!(run_plan(&json!({"kind":"literal","text":""})).is_none());
        // A failed two-byte lookahead reads past the byte it lets through.
        let e = json!({"kind":"sequence","items":[{"kind":"predicate","positive":false,"inner":{"kind":"literal","text":"ab"}}, {"kind":"any"}]});
        let all_but_a = [u64::MAX, !(1 << 33)];
        assert_eq!(run_plan(&e), Some((all_but_a, 4, 2, 2)));
    }
    #[test]
    fn runs_follow_called_rules_unless_an_exclusion_could_decide() {
        let lower = json!({"kind":"class","ranges":[[97,122]],"negated":false});
        let call = json!({"kind":"ref","name":"Lower"});
        let run = |except: Value| {
            run_in(
                &[("Lower", json!({"expr": lower, "except": except}))],
                &call,
            )
        };
        // The call, the callback's entry and its class.
        let expected = Some(([0, ((1u64 << 26) - 1) << 33], 3, 2, 1));
        assert_eq!(run(json!([])), expected);
        assert_eq!(run(json!(["ab"])), expected);
        assert_eq!(run(json!(["a"])), None);
        assert_eq!(run(json!([""])), None);
    }
    #[test]
    fn ordered_decisions_preserve_work_depth_and_unknown_suffixes() {
        let e = json!({"kind":"choice","items":[class(),{"kind":"sequence","items":[{"kind":"literal","text":"b"},{"kind":"literal","text":"c"}]}]});
        let a = trace(&e, b'a').unwrap();
        assert_eq!(
            (a.work, a.depth, a.observed, a.matched, a.advance),
            (2, 1, 1, true, true)
        );
        let dot = trace(&e, b'.').unwrap();
        assert_eq!(
            (dot.work, dot.depth, dot.observed, dot.matched, dot.advance),
            (4, 2, 1, false, false)
        );
        assert!(trace(&e, b'b').is_none());
        let table = plan(&e).unwrap();
        assert_eq!(table[b'a' as usize].work, 0);
        assert_eq!(table[b'.' as usize].work, 4);
        assert_eq!(table[b'b' as usize].work, 0);
    }
    #[test]
    fn predicates_and_empty_success_keep_failed_literal_reach() {
        let e = json!({"kind":"choice","items":[{"kind":"literal","text":"😀x"},{"kind":"label","label":"x","inner":{"kind":"literal","text":""}}]});
        let t = trace(&e, b'a').unwrap();
        assert_eq!(
            (t.work, t.depth, t.observed, t.matched, t.advance),
            (4, 2, 5, true, false)
        );
        let e = json!({"kind":"sequence","items":[{"kind":"predicate","positive":false,"inner":{"kind":"literal","text":"?"}},{"kind":"predicate","positive":true,"inner":class()},class()]});
        let t = trace(&e, b'a').unwrap();
        assert_eq!(
            (t.work, t.depth, t.observed, t.matched, t.advance),
            (6, 2, 1, true, true)
        );
        let t = trace(&e, b'?').unwrap();
        assert_eq!(
            (t.work, t.depth, t.observed, t.matched, t.advance),
            (3, 2, 1, false, false)
        );
    }
    #[test]
    fn repeat_zero_optional_failed_and_unknown_iteration_follow_emitter() {
        let mut e = json!({"kind":"repeat","min":0,"max":0,"inner":{"kind":"literal","text":""}});
        assert_eq!(trace(&e, b'a').unwrap().work, 1);
        e["max"] = 1.into();
        let t = trace(&e, b'a').unwrap();
        assert_eq!((t.work, t.depth, t.matched, t.advance), (2, 1, true, false));
        e["max"] = 2.into();
        assert!(trace(&e, b'a').is_none());
        e["inner"] = class();
        let t = trace(&e, b'b').unwrap();
        assert_eq!((t.work, t.matched, t.advance), (2, true, false));
        assert!(trace(&e, b'a').is_none());
        e["max"] = 1.into();
        assert!(trace(&e, b'a').unwrap().advance);
        e["min"] = 1.into();
        assert!(!trace(&e, b'b').unwrap().matched);
    }
    #[test]
    fn only_executed_refs_decline_and_class_negation_is_exact() {
        let e = json!({"kind":"choice","items":[{"kind":"literal","text":"x"},{"kind":"ref","name":"Unknown"}]});
        assert!(trace(&e, b'x').unwrap().matched);
        assert!(trace(&e, b'y').is_none());
        let mut e = class();
        e["negated"] = true.into();
        assert!(!trace(&e, b'a').unwrap().matched);
        assert!(trace(&e, b'b').unwrap().matched);
    }
    #[test]
    fn resource_bounds_decline_without_approximation() {
        let mut deep = class();
        for _ in 0..65 {
            deep = json!({"kind":"label","label":"x","inner":deep});
        }
        assert!(trace(&deep, b'a').is_none());
        let huge = json!({"kind":"choice","items":vec![json!({"kind":"literal","text":"!"});5000]});
        assert!(trace(&huge, b'a').is_none());
        assert!(plan(&huge).is_none());
        assert!(trace(&json!({"kind":"literal","text":"ab"}), b'a').is_none());
    }
}
