//! Experimental role-aware synthesis over catalog-certified finite operations.
//! Roles distinguish semantically different values sharing a nominal type.
use crate::{
    Diagnostic,
    numeric::Intrinsic,
    relations::{Algebra, EntityId, EntityKind, Proof, QueryKind, QueryResult},
    semantic_profile::SemanticProfile,
};
use std::collections::HashMap;

const MAX_SOURCE: usize = 1024 * 1024;
const MAX_SLOTS: usize = 64;
const MAX_RULES: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlotId(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleId(pub usize);

#[derive(Clone, Debug)]
pub struct Slot {
    pub name: String,
    pub ty: EntityId,
    pub type_name: String,
    /// Optional capability that every producing rule must implement.
    pub capability: Option<EntityId>,
    pub span: [u32; 2],
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    pub operation: EntityId,
    pub catalog_id: String,
    pub inputs: Vec<SlotId>,
    pub output: SlotId,
    pub intrinsic: Intrinsic,
    pub cost: u32,
    pub capability_proof: Option<Proof>,
    pub span: [u32; 2],
}

#[derive(Debug)]
pub struct Synthesis<'a> {
    algebra: &'a Algebra,
    slots: Vec<Slot>,
    rules: Vec<Rule>,
    slot_names: HashMap<String, SlotId>,
    rule_names: HashMap<String, RuleId>,
}

fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}
fn diagnostic(span: [u32; 2], message: impl Into<String>) -> Vec<Diagnostic> {
    vec![Diagnostic::new("synthesis", span, message)]
}

impl<'a> Synthesis<'a> {
    /// One declaration per line; # comments. Every rule is explicitly bound
    /// to an admitted finite intrinsic, never an arbitrary host callable.
    pub fn parse(
        source: &str,
        algebra: &'a Algebra,
        profiles: &[&SemanticProfile<'_>],
    ) -> Result<Self, Vec<Diagnostic>> {
        if source.len() > MAX_SOURCE {
            return Err(diagnostic([0, 0], "synthesis source exceeds 1 MiB"));
        }
        let mut result = Self {
            algebra,
            slots: vec![],
            rules: vec![],
            slot_names: HashMap::new(),
            rule_names: HashMap::new(),
        };
        let mut offset = 0;
        let mut header = false;
        for raw in source.split_inclusive('\n') {
            let line = raw.split('#').next().unwrap_or("").trim();
            let span = [
                offset as u32,
                (offset + raw.trim_end_matches(['\r', '\n']).len()) as u32,
            ];
            offset += raw.len();
            if line.is_empty() {
                continue;
            }
            let fail = |message: &str| diagnostic(span, message);
            let words: Vec<_> = line.split_whitespace().collect();
            if !header {
                if words != ["synthesis", "1"] {
                    return Err(fail("expected synthesis 1 header"));
                }
                header = true;
                continue;
            }
            match words.as_slice() {
                ["slot", name, ty, rest @ ..] => {
                    if result.slots.len() == MAX_SLOTS {
                        return Err(fail("slot budget exceeded (64)"));
                    }
                    if !valid_name(name) || result.slot_names.contains_key(*name) {
                        return Err(fail("invalid or duplicate slot name"));
                    }
                    let type_id = algebra.id(ty).ok_or_else(|| fail("unknown slot type"))?;
                    if algebra.entity(type_id).unwrap().kind != EntityKind::Type
                        || !profiles.iter().any(|p| p.numeric_types().contains(ty))
                    {
                        return Err(fail("slot requires an admitted finite nominal type"));
                    }
                    let capability = match rest {
                        [] => None,
                        ["capability", cap] => {
                            let id = algebra
                                .id(cap)
                                .ok_or_else(|| fail("unknown slot capability"))?;
                            if algebra.entity(id).unwrap().kind != EntityKind::Capability {
                                return Err(fail("expected capability entity"));
                            }
                            Some(id)
                        }
                        _ => return Err(fail("expected optional capability NAME")),
                    };
                    let id = SlotId(result.slots.len());
                    result.slot_names.insert((*name).to_owned(), id);
                    result.slots.push(Slot {
                        name: (*name).to_owned(),
                        ty: type_id,
                        type_name: (*ty).to_owned(),
                        capability,
                        span,
                    });
                }
                ["rule", name, operation, rest @ ..] => {
                    if result.rules.len() == MAX_RULES {
                        return Err(fail("rule budget exceeded (1024)"));
                    }
                    if !valid_name(name) || result.rule_names.contains_key(*name) {
                        return Err(fail("invalid or duplicate rule name"));
                    }
                    let op = algebra
                        .id(operation)
                        .ok_or_else(|| fail("unknown declared operation"))?;
                    let EntityKind::Operation {
                        catalog_id,
                        inputs,
                        output,
                        handler,
                    } = &algebra.entity(op).unwrap().kind
                    else {
                        return Err(fail("rule requires operation entity"));
                    };
                    let Some(arrow) = rest.iter().position(|w| *w == "->") else {
                        return Err(fail("expected -> after ordered input roles"));
                    };
                    let [out, "cost", cost] = &rest[arrow + 1..] else {
                        return Err(fail("expected output role cost POSITIVE_U32"));
                    };
                    let cost = cost
                        .parse::<u32>()
                        .ok()
                        .filter(|&v| v > 0)
                        .ok_or_else(|| fail("invalid positive rule cost"))?;
                    let arguments = rest[..arrow]
                        .iter()
                        .map(|name| {
                            result
                                .slot_id(name)
                                .ok_or_else(|| fail("unknown input role"))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let goal = result
                        .slot_id(out)
                        .ok_or_else(|| fail("unknown output role"))?;
                    if arguments.len() != inputs.len()
                        || !inputs
                            .iter()
                            .zip(&arguments)
                            .all(|(&ty, slot)| result.slots[slot.0].ty == ty)
                        || result.slots[goal.0].ty != *output
                    {
                        return Err(fail(
                            "rule role types or arity do not match ordered catalog signature",
                        ));
                    }
                    if arguments.contains(&goal) {
                        return Err(fail("immutable output role cannot be its own input"));
                    }
                    let mut intrinsic = None;
                    for p in profiles {
                        for spec in p
                            .operations()
                            .iter()
                            .filter(|o| o.signature.id == catalog_id)
                        {
                            if spec.handler != handler
                                || spec.signature.inputs.len() != inputs.len()
                                || !spec
                                    .signature
                                    .inputs
                                    .iter()
                                    .zip(inputs)
                                    .all(|(name, &id)| *name == algebra.entity(id).unwrap().name)
                                || spec.signature.result != algebra.entity(*output).unwrap().name
                                || spec.intrinsic.arity() != inputs.len()
                                || spec.intrinsic.handler() != handler
                                || intrinsic.is_some_and(|prior| prior != spec.intrinsic)
                            {
                                return Err(fail("conflicting finite operation contract"));
                            }
                            intrinsic = Some(spec.intrinsic);
                        }
                    }
                    let intrinsic = intrinsic.ok_or_else(|| {
                        fail("operation is not certified by a finite semantic profile")
                    })?;
                    if result
                        .rules
                        .iter()
                        .any(|r| r.operation == op && r.inputs == arguments && r.output == goal)
                    {
                        return Err(fail("duplicate synthesis rule shape"));
                    }
                    let capability_proof = if let Some(cap) = result.slots[goal.0].capability {
                        match algebra.query(QueryKind::Implements, op, cap, 1_000_000) {
                            Ok(QueryResult::Proven(p)) => Some(p),
                            _ => return Err(fail("rule cannot prove output role capability")),
                        }
                    } else {
                        None
                    };
                    let id = RuleId(result.rules.len());
                    result.rule_names.insert((*name).to_owned(), id);
                    result.rules.push(Rule {
                        name: (*name).to_owned(),
                        operation: op,
                        catalog_id: catalog_id.clone(),
                        inputs: arguments,
                        output: goal,
                        intrinsic,
                        cost,
                        capability_proof,
                        span,
                    });
                }
                _ => return Err(fail("unknown synthesis declaration")),
            }
        }
        if !header {
            return Err(diagnostic([0, 0], "missing synthesis 1 header"));
        }
        Ok(result)
    }

    pub fn algebra(&self) -> &Algebra {
        self.algebra
    }
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }
    pub fn slot_id(&self, name: &str) -> Option<SlotId> {
        self.slot_names.get(name).copied()
    }
    pub fn rule_id(&self, name: &str) -> Option<RuleId> {
        self.rule_names.get(name).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Language, Profile, Signature, TriviaPolicy};

    const CATALOG: Language<'static> = Language {
        trivia: TriviaPolicy::Nitrogen,
        profile: Profile::Typed,
        rules: &[],
        start: 0,
        types: &["Angle", "Gain", "Torque"],
        operations: &[
            Signature {
                id: "Error",
                inputs: &["Angle", "Angle"],
                result: "Angle",
            },
            Signature {
                id: "Spring",
                inputs: &["Gain", "Angle"],
                result: "Torque",
            },
            Signature {
                id: "Negate",
                inputs: &["Torque"],
                result: "Torque",
            },
            Signature {
                id: "Subtract",
                inputs: &["Torque", "Torque"],
                result: "Torque",
            },
            Signature {
                id: "Uncertified",
                inputs: &["Angle"],
                result: "Angle",
            },
        ],
        handlers: &["sub", "mul", "neg", "sub", "identity"],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "",
    };
    const RELATIONS: &str = "relations 1\ntype Angle\ntype Gain\ntype Torque\noperation Error Angle Angle -> Angle\noperation Spring Gain Angle -> Torque\noperation Negate Torque -> Torque\noperation Subtract Torque Torque -> Torque\noperation Uncertified Angle -> Angle\ncapability Effort\ncapability Ready\nrelation spring implements Spring Effort\nrelation spring-req depends Spring Ready\n";
    const PROFILE: &str = "semantic 1\nfinite Angle\nfinite Gain\nfinite Torque\noperation Error Angle Angle -> Angle = sub smooth\noperation Spring Gain Angle -> Torque = mul smooth\noperation Negate Torque -> Torque = neg smooth\noperation Subtract Torque Torque -> Torque = sub smooth\n";
    const SLOTS: &str = "synthesis 1\nslot target Angle\nslot position Angle\nslot gain Gain\nslot difference Angle\nslot spring Torque capability Effort\nslot negative Torque\n";

    #[test]
    fn exact_roles_and_capabilities_are_checked() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let make =
            |extra: &str| Synthesis::parse(&format!("{SLOTS}{extra}"), &algebra, &[&profile]);
        let s = make("rule error Error target position -> difference cost 1\nrule spring-force Spring gain difference -> spring cost 2\nrule negate Negate spring -> negative cost 1").unwrap();
        assert_ne!(s.slot_id("target"), s.slot_id("position"));
        assert_eq!(
            s.rules()[0].inputs,
            [s.slot_id("target").unwrap(), s.slot_id("position").unwrap()]
        );
        assert!(s.rules()[1].capability_proof.is_some());
        assert_eq!(s.rules()[1].cost, 2);
        for bad in [
            "rule bad Spring difference gain -> spring cost 1",
            "rule bad Negate negative -> spring cost 1",
            "rule bad Error target position -> target cost 1",
            "rule bad Error target -> difference cost 1",
            "rule bad Error target position -> difference cost 0",
            "rule bad Uncertified target -> difference cost 1",
            "rule bad Error target unknown -> difference cost 1",
            "slot target Angle",
            "slot wrong Ready",
            "slot wrong Angle capability Gain",
            "rule a Error target position -> difference cost 1\nrule b Error target position -> difference cost 2",
        ] {
            let d = make(bad).unwrap_err();
            assert_eq!(d[0].category, "synthesis");
            assert!(d[0].span[0] >= SLOTS.len() as u32, "{bad}");
        }
    }
}
