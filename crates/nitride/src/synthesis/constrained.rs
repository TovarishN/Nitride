//! Explicit resource budgets and sample-checked numeric predicates.
//! Resource units are author estimates, not measured execution properties.
use super::*;

const MAX_CONSTRAINTS: usize = 256;
const MAX_SAMPLES: usize = 16;
const MAX_POLICY_STATES: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resources {
    /// Additive estimated work units.
    pub work: u64,
    /// Additive estimated reserved scratch bytes (not measured peak).
    pub scratch: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub resources: Resources,
    pub steps: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Predicate {
    Range {
        slot: SlotId,
        min: f64,
        max: f64,
    },
    Within {
        slot: SlotId,
        reference: SlotId,
        tolerance: f64,
    },
}
impl Predicate {
    fn mask(self) -> u64 {
        match self {
            Self::Range { slot, .. } => bit(slot),
            Self::Within {
                slot, reference, ..
            } => bit(slot) | bit(reference),
        }
    }
    fn holds(self, values: &[f64]) -> bool {
        match self {
            Self::Range { slot, min, max } => (min..=max).contains(&values[slot.0]),
            Self::Within {
                slot,
                reference,
                tolerance,
            } => (values[slot.0] - values[reference.0]).abs() <= tolerance,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraint {
    pub predicate: Predicate,
    pub span: [u32; 2],
}
#[derive(Debug)]
pub struct Policy<'s, 'a> {
    synthesis: &'s Synthesis<'a>,
    budget: Budget,
    resources: Vec<Resources>,
    constraints: Vec<Constraint>,
}
fn error(span: [u32; 2], message: &str) -> Vec<Diagnostic> {
    vec![Diagnostic::new("synthesis-policy", span, message)]
}
fn finite(word: &str) -> Option<f64> {
    word.parse::<f64>().ok().filter(|v| v.is_finite())
}

impl<'s, 'a> Policy<'s, 'a> {
    /// One policy per synthesis declaration, with complete resource metadata.
    pub fn parse(source: &str, synthesis: &'s Synthesis<'a>) -> Result<Self, Vec<Diagnostic>> {
        if source.len() > MAX_SOURCE {
            return Err(error([0, 0], "policy exceeds 1 MiB"));
        }
        let mut budget = None;
        let mut resources = vec![None; synthesis.rules.len()];
        let mut constraints = Vec::new();
        let mut offset = 0;
        let mut header = false;
        for raw in source.split_inclusive('\n') {
            let span = [
                offset as u32,
                (offset + raw.trim_end_matches(['\r', '\n']).len()) as u32,
            ];
            offset += raw.len();
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let fail = |message: &str| error(span, message);
            let words: Vec<_> = line.split_whitespace().collect();
            if !header {
                if words != ["policy", "1"] {
                    return Err(fail("expected policy 1 header"));
                }
                header = true;
                continue;
            }
            let slot = |name| synthesis.slot_id(name).ok_or_else(|| fail("unknown role"));
            let count = |word: &str| {
                word.parse::<u32>()
                    .map(u64::from)
                    .map_err(|_| fail("expected unsigned 32-bit integer"))
            };
            let predicate = match words.as_slice() {
                ["budget", "work", work, "scratch", scratch, "steps", steps] => {
                    if budget.is_some() {
                        return Err(fail("duplicate budget"));
                    }
                    let steps = count(steps)? as usize;
                    if steps > MAX_SLOTS {
                        return Err(fail("step budget exceeds 64"));
                    }
                    budget = Some(Budget {
                        resources: Resources {
                            work: count(work)?,
                            scratch: count(scratch)?,
                        },
                        steps,
                    });
                    continue;
                }
                ["resource", name, "work", work, "scratch", scratch] => {
                    let id = synthesis
                        .rule_id(name)
                        .ok_or_else(|| fail("unknown rule"))?;
                    if resources[id.0].is_some() {
                        return Err(fail("duplicate rule resource estimate"));
                    }
                    resources[id.0] = Some(Resources {
                        work: count(work)?,
                        scratch: count(scratch)?,
                    });
                    continue;
                }
                ["range", name, min, max] => {
                    let min = finite(min).ok_or_else(|| fail("invalid finite lower bound"))?;
                    let max = finite(max).ok_or_else(|| fail("invalid finite upper bound"))?;
                    if min > max {
                        return Err(fail("reversed range bounds"));
                    }
                    Predicate::Range {
                        slot: slot(name)?,
                        min,
                        max,
                    }
                }
                ["within", name, reference, tolerance] => {
                    let slot_id = slot(name)?;
                    let reference = slot(reference)?;
                    if synthesis.slots[slot_id.0].ty != synthesis.slots[reference.0].ty {
                        return Err(fail("tolerance requires identical nominal types"));
                    }
                    let tolerance = finite(tolerance)
                        .filter(|v| *v >= 0.0)
                        .ok_or_else(|| fail("invalid nonnegative finite tolerance"))?;
                    Predicate::Within {
                        slot: slot_id,
                        reference,
                        tolerance,
                    }
                }
                _ => return Err(fail("unknown policy declaration")),
            };
            if constraints.len() == MAX_CONSTRAINTS {
                return Err(fail("constraint budget exceeded (256)"));
            }
            constraints.push(Constraint { predicate, span });
        }
        if !header {
            return Err(error([0, 0], "missing policy header"));
        }
        let budget = budget.ok_or_else(|| error([0, 0], "missing resource budget"))?;
        let resources = resources
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| error([0, 0], "every rule requires a resource estimate"))?;
        Ok(Self {
            synthesis,
            budget,
            resources,
            constraints,
        })
    }
    pub fn synthesis(&self) -> &Synthesis<'a> {
        self.synthesis
    }
    pub fn budget(&self) -> Budget {
        self.budget
    }
    pub fn resources(&self) -> &[Resources] {
        &self.resources
    }
    pub fn constraints(&self) -> &[Constraint] {
        &self.constraints
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{CATALOG, PROFILE, RELATIONS, SLOTS};
    use super::*;
    const RULES: &str = "rule error Error target position -> difference cost 1\nrule spring-force Spring gain difference -> spring cost 2\nrule negate Negate spring -> negative cost 1\n";
    const POLICY: &str = "policy 1\nbudget work 5 scratch 48 steps 3\nresource error work 1 scratch 8\nresource spring-force work 2 scratch 8\nresource negate work 1 scratch 8\n";

    #[test]
    fn exact_policy_contracts() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let p = Policy::parse(
            &format!("{POLICY}range spring -10 10\nwithin target position 0.5"),
            &s,
        )
        .unwrap();
        assert_eq!(p.budget().resources.work, 5);
        assert_eq!(p.resources()[1].scratch, 8);
        assert_eq!(p.constraints().len(), 2);
        for bad in [
            "range spring 5 1",
            "range spring NaN 5",
            "range unknown 0 1",
            "within target gain 1",
            "within target position -1",
            "within target position inf",
            "resource error work 0 scratch 0",
            "resource unknown work 0 scratch 0",
            "budget work 1 scratch 1 steps 1",
        ] {
            assert_eq!(
                Policy::parse(&format!("{POLICY}{bad}"), &s).unwrap_err()[0].category,
                "synthesis-policy",
                "{bad}"
            );
        }
        for bad in [
            POLICY.replace("policy 1", "policy 2"),
            POLICY.replace("resource negate work 1 scratch 8", ""),
            POLICY.replace("steps 3", "steps 65"),
            POLICY.replace("work 5", "work -1"),
        ] {
            assert!(Policy::parse(&bad, &s).is_err());
        }
    }
}
