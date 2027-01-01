//! Experimental role-aware synthesis over catalog-certified finite operations.
//! Roles distinguish semantically different values sharing a nominal type.
use crate::{
    Diagnostic,
    numeric::Intrinsic,
    relations::{
        Algebra, EntityId, EntityKind, Gate, Proof, QueryKind, QueryResult, RelationId,
        RequirementWitness, Work,
    },
    semantic_profile::SemanticProfile,
};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

pub mod constrained;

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

/// Search uses immutable role availability, not numeric values.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub available: &'a [SlotId],
    pub goals: &'a [SlotId],
    pub context: &'a [EntityId],
    pub budget: usize,
    pub max_states: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestError {
    UnknownSlot(SlotId),
    DuplicateSlot(SlotId),
    EmptyGoals,
    InvalidContext(EntityId),
    ContextTooLarge,
    InvalidBudget,
    InvalidStateLimit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchStatus {
    Found,
    NoPlan,
    BudgetExceeded,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchLimit {
    Work,
    States,
}
#[derive(Clone, Debug)]
pub struct BlockedRule {
    pub rule: RuleId,
    pub missing: EntityId,
    pub dependency: RelationId,
}
#[derive(Clone, Debug)]
pub struct Step {
    pub rule_id: RuleId,
    pub rule: Rule,
    pub requirements: Vec<RequirementWitness>,
}
#[derive(Clone, Debug)]
pub struct SynthesizedPlan {
    slots: Vec<Slot>,
    inputs: Vec<SlotId>,
    outputs: Vec<SlotId>,
    steps: Vec<Step>,
    cost: u64,
}
impl SynthesizedPlan {
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }
    pub fn inputs(&self) -> &[SlotId] {
        &self.inputs
    }
    pub fn outputs(&self) -> &[SlotId] {
        &self.outputs
    }
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
    pub fn cost(&self) -> u64 {
        self.cost
    }
}
#[derive(Clone, Debug)]
pub struct SearchResult {
    pub status: SearchStatus,
    pub plan: Option<SynthesizedPlan>,
    pub blocked: Vec<BlockedRule>,
    pub examined: usize,
    pub states: usize,
    pub exhaustion: Option<SearchLimit>,
}

fn bit(id: SlotId) -> u64 {
    1u64 << id.0
}
type Predecessor = Option<(u64, RuleId)>;

impl Synthesis<'_> {
    fn validate_request(&self, request: Request<'_>) -> Result<(u64, u64), RequestError> {
        let mask = |slots: &[SlotId]| {
            let mut mask = 0;
            for &id in slots {
                if id.0 >= self.slots.len() {
                    return Err(RequestError::UnknownSlot(id));
                }
                if mask & bit(id) != 0 {
                    return Err(RequestError::DuplicateSlot(id));
                }
                mask |= bit(id);
            }
            Ok(mask)
        };
        let start = mask(request.available)?;
        let goals = mask(request.goals)?;
        if goals == 0 {
            return Err(RequestError::EmptyGoals);
        }
        if !(1..=1_000_000).contains(&request.budget) {
            return Err(RequestError::InvalidBudget);
        }
        if !(1..=100_000).contains(&request.max_states) {
            return Err(RequestError::InvalidStateLimit);
        }
        if request.context.len() > 4096 {
            return Err(RequestError::ContextTooLarge);
        }
        for &id in request.context {
            if !self
                .algebra
                .entity(id)
                .is_some_and(|e| e.kind == EntityKind::Capability)
            {
                return Err(RequestError::InvalidContext(id));
            }
        }
        Ok((start, goals))
    }

    /// Dijkstra over role sets. A positive-cost rule adds exactly one role;
    /// each intermediate is computed at most once and can feed many consumers.
    /// Equal costs retain the first predecessor (mask/declaration order).
    pub fn plan(&self, request: Request<'_>) -> Result<SearchResult, RequestError> {
        let (start, goals) = self.validate_request(request)?;
        let mut work = Work {
            budget: request.budget,
            examined: 0,
        };
        let mut blocked = Vec::new();
        let mut visited = HashMap::<u64, (u64, Predecessor)>::from([(start, (0, None))]);
        let mut gates = HashMap::<EntityId, Gate>::new();
        let mut blocked_seen = vec![false; self.rules.len()];
        let input_masks: Vec<_> = self
            .rules
            .iter()
            .map(|r| r.inputs.iter().fold(0, |m, &id| m | bit(id)))
            .collect();
        let search = (|| {
            if start & goals == goals {
                return Ok(Some(start));
            }
            let origins = self
                .algebra
                .available_origins(request.context, &mut work)
                .map_err(|()| SearchLimit::Work)?;
            let mut queue = BinaryHeap::from([Reverse((0u64, start))]);
            while let Some(Reverse((cost, state))) = queue.pop() {
                if visited[&state].0 != cost {
                    continue;
                }
                if state & goals == goals {
                    return Ok(Some(state));
                }
                for (i, rule) in self.rules.iter().enumerate() {
                    work.spend().map_err(|()| SearchLimit::Work)?;
                    if state & input_masks[i] != input_masks[i] || state & bit(rule.output) != 0 {
                        continue;
                    }
                    let gate = match gates.entry(rule.operation) {
                        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::hash_map::Entry::Vacant(e) => e.insert(
                            self.algebra
                                .gate(rule.operation, &origins, &mut work)
                                .map_err(|()| SearchLimit::Work)?,
                        ),
                    };
                    if let Gate::Blocked {
                        missing,
                        dependency,
                    } = gate
                    {
                        if !blocked_seen[i] {
                            blocked_seen[i] = true;
                            blocked.push(BlockedRule {
                                rule: RuleId(i),
                                missing: *missing,
                                dependency: *dependency,
                            });
                        }
                        continue;
                    }
                    let next = state | bit(rule.output);
                    let next_cost = cost + u64::from(rule.cost);
                    if visited.get(&next).is_some_and(|v| v.0 <= next_cost) {
                        continue;
                    }
                    if !visited.contains_key(&next) && visited.len() == request.max_states {
                        return Err(SearchLimit::States);
                    }
                    visited.insert(next, (next_cost, Some((state, RuleId(i)))));
                    queue.push(Reverse((next_cost, next)));
                }
            }
            Ok(None)
        })();
        let (status, plan, exhaustion) = match search {
            Ok(Some(mut state)) => {
                let cost = visited[&state].0;
                let mut steps = Vec::new();
                while let Some((prior, rule_id)) = visited[&state].1 {
                    let rule = self.rules[rule_id.0].clone();
                    let Gate::Ready(requirements) = &gates[&rule.operation] else {
                        unreachable!()
                    };
                    steps.push(Step {
                        rule_id,
                        rule,
                        requirements: requirements.clone(),
                    });
                    state = prior;
                }
                steps.reverse();
                (
                    SearchStatus::Found,
                    Some(SynthesizedPlan {
                        slots: self.slots.clone(),
                        inputs: request.available.to_vec(),
                        outputs: request.goals.to_vec(),
                        steps,
                        cost,
                    }),
                    None,
                )
            }
            Ok(None) => (SearchStatus::NoPlan, None, None),
            Err(limit) => (SearchStatus::BudgetExceeded, None, Some(limit)),
        };
        Ok(SearchResult {
            status,
            plan,
            blocked,
            examined: work.examined,
            states: visited.len(),
            exhaustion,
        })
    }
}

/// Runtime failures identify the exact rule and declaration span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    InputCount { expected: usize, actual: usize },
    NonfiniteInput { slot: SlotId },
    NonfiniteRule { rule: RuleId, span: [u32; 2] },
}

/// Reusable buffers; successful evaluation performs no allocation.
pub struct Runner<'a> {
    plan: &'a SynthesizedPlan,
    values: Vec<f64>,
    outputs: Vec<f64>,
}
impl SynthesizedPlan {
    pub fn runner(&self) -> Runner<'_> {
        Runner {
            plan: self,
            values: vec![0.0; self.slots.len()],
            outputs: vec![0.0; self.outputs.len()],
        }
    }
    /// Standalone C# with exact finite checks and no source identifiers injected.
    /// Input/output spans may overlap: publish only after all computations succeed.
    pub fn emit_csharp(&self) -> String {
        self.emit_csharp_with_guards("NitrideSynthesizedPlan", "")
    }

    fn emit_csharp_with_guards(&self, class_name: &str, guards: &str) -> String {
        use std::fmt::Write as _;
        let mut code = format!(
            "// Generated by Nitride synthesis; input/output order follows the plan.\nusing System;\npublic static class {class_name} {{\n    public static void Evaluate(ReadOnlySpan<double> input, Span<double> output) {{\n",
        );
        writeln!(code, "        if (input.Length != {} || output.Length != {}) throw new ArgumentException(\"span length mismatch\");", self.inputs.len(), self.outputs.len()).unwrap();
        for (index, slot) in self.inputs.iter().enumerate() {
            writeln!(code, "        double v{} = input[{index}];", slot.0).unwrap();
            writeln!(code, "        if (!double.IsFinite(v{})) throw new ArithmeticException(\"nonfinite input slot {}\");", slot.0, slot.0).unwrap();
        }
        for step in &self.steps {
            let rule = &step.rule;
            let a = format!("v{}", rule.inputs[0].0);
            let b = format!("v{}", rule.inputs.last().unwrap().0);
            let expr = rule.intrinsic.emit(&a, &b);
            writeln!(code, "        double v{} = {expr};", rule.output.0).unwrap();
            writeln!(code, "        if (!double.IsFinite(v{})) throw new ArithmeticException(\"nonfinite rule {}\");", rule.output.0, step.rule_id.0).unwrap();
        }
        code.push_str(guards);
        for (index, slot) in self.outputs.iter().enumerate() {
            writeln!(code, "        output[{index}] = v{};", slot.0).unwrap();
        }
        code.push_str("    }\n}\n");
        code
    }
}
impl Runner<'_> {
    pub fn evaluate(&mut self, input: &[f64]) -> Result<&[f64], RunError> {
        self.compute(input)?;
        Ok(self.publish())
    }

    fn compute(&mut self, input: &[f64]) -> Result<(), RunError> {
        if input.len() != self.plan.inputs.len() {
            return Err(RunError::InputCount {
                expected: self.plan.inputs.len(),
                actual: input.len(),
            });
        }
        for (&slot, &value) in self.plan.inputs.iter().zip(input) {
            if !value.is_finite() {
                return Err(RunError::NonfiniteInput { slot });
            }
            self.values[slot.0] = value;
        }
        for step in &self.plan.steps {
            let rule = &step.rule;
            let value = rule.intrinsic.apply(
                self.values[rule.inputs[0].0],
                self.values[rule.inputs.last().unwrap().0],
            );
            if !value.is_finite() {
                return Err(RunError::NonfiniteRule {
                    rule: step.rule_id,
                    span: rule.span,
                });
            }
            self.values[rule.output.0] = value;
        }
        Ok(())
    }

    fn publish(&mut self) -> &[f64] {
        for (output, slot) in self.outputs.iter_mut().zip(&self.plan.outputs) {
            *output = self.values[slot.0];
        }
        &self.outputs
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Language, Profile, Signature, TriviaPolicy};

    pub(crate) const CATALOG: Language<'static> = Language {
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
    pub(crate) const RELATIONS: &str = "relations 1\ntype Angle\ntype Gain\ntype Torque\noperation Error Angle Angle -> Angle\noperation Spring Gain Angle -> Torque\noperation Negate Torque -> Torque\noperation Subtract Torque Torque -> Torque\noperation Uncertified Angle -> Angle\ncapability Effort\ncapability Ready\nrelation spring implements Spring Effort\nrelation spring-req depends Spring Ready\n";
    pub(crate) const PROFILE: &str = "semantic 1\nfinite Angle\nfinite Gain\nfinite Torque\noperation Error Angle Angle -> Angle = sub smooth\noperation Spring Gain Angle -> Torque = mul smooth\noperation Negate Torque -> Torque = neg smooth\noperation Subtract Torque Torque -> Torque = sub smooth\n";
    pub(crate) const SLOTS: &str = "synthesis 1\nslot target Angle\nslot position Angle\nslot gain Gain\nslot difference Angle\nslot spring Torque capability Effort\nslot negative Torque\n";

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
    #[test]
    fn least_cost_shared_plan_context_and_limits() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(&format!("{SLOTS}slot negative2 Torque\nslot alt Angle\nrule expensive Error target alt -> difference cost 10\nrule error Error target position -> difference cost 1\nrule spring-force Spring gain difference -> spring cost 2\nrule negate Negate spring -> negative cost 1\nrule negate2 Negate spring -> negative2 cost 1\nrule cycle Negate negative -> negative2 cost 8"), &algebra, &[&profile]).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let available = [id("target"), id("position"), id("gain"), id("alt")];
        let goals = [id("negative2"), id("negative")];
        let context = [algebra.id("Ready").unwrap()];
        let request = Request {
            available: &available,
            goals: &goals,
            context: &context,
            budget: 1000,
            max_states: 100,
        };
        let result = s.plan(request).unwrap();
        assert_eq!(result.status, SearchStatus::Found);
        let plan = result.plan.unwrap();
        assert_eq!(plan.cost(), 5);
        assert_eq!(plan.steps().len(), 4);
        assert_eq!(plan.steps()[0].rule.name, "error");
        assert_eq!(plan.steps()[1].requirements[0].supplied, context[0]);
        assert_eq!(plan.outputs(), goals);
        let again = s.plan(request).unwrap().plan.unwrap();
        assert_eq!(
            again.steps().iter().map(|s| s.rule_id).collect::<Vec<_>>(),
            plan.steps().iter().map(|s| s.rule_id).collect::<Vec<_>>()
        );
        let blocked = s
            .plan(Request {
                context: &[],
                ..request
            })
            .unwrap();
        assert_eq!(blocked.status, SearchStatus::NoPlan);
        assert_eq!(blocked.blocked[0].missing, context[0]);
        assert_eq!(
            s.plan(Request {
                available: &available[..1],
                ..request
            })
            .unwrap()
            .status,
            SearchStatus::NoPlan
        );
        let zero = s
            .plan(Request {
                available: &goals,
                ..request
            })
            .unwrap()
            .plan
            .unwrap();
        assert_eq!(zero.cost(), 0);
        assert!(zero.steps().is_empty());
        for (r, limit) in [
            (
                Request {
                    budget: 1,
                    ..request
                },
                SearchLimit::Work,
            ),
            (
                Request {
                    max_states: 1,
                    ..request
                },
                SearchLimit::States,
            ),
        ] {
            let result = s.plan(r).unwrap();
            assert_eq!(result.status, SearchStatus::BudgetExceeded);
            assert_eq!(result.exhaustion, Some(limit));
            assert!(result.plan.is_none());
        }
        assert_eq!(
            s.plan(Request {
                goals: &[goals[0], goals[0]],
                ..request
            })
            .unwrap_err(),
            RequestError::DuplicateSlot(goals[0])
        );
    }
    #[test]
    fn reusable_runner_and_checked_emission() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(&format!("{SLOTS}rule error Error target position -> difference cost 1\nrule spring-force Spring gain difference -> spring cost 2\nrule negate Negate spring -> negative cost 1"), &algebra, &[&profile]).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let plan = s
            .plan(Request {
                available: &[id("target"), id("position"), id("gain")],
                goals: &[id("spring"), id("negative")],
                context: &[algebra.id("Ready").unwrap()],
                budget: 1000,
                max_states: 100,
            })
            .unwrap()
            .plan
            .unwrap();
        let mut runner = plan.runner();
        assert_eq!(runner.evaluate(&[0.5, 0.25, 16.0]).unwrap(), &[4.0, -4.0]);
        assert_eq!(
            runner.evaluate(&[]).unwrap_err(),
            RunError::InputCount {
                expected: 3,
                actual: 0
            }
        );
        assert_eq!(
            runner.evaluate(&[f64::NAN, 1.0, 1.0]).unwrap_err(),
            RunError::NonfiniteInput { slot: id("target") }
        );
        assert_eq!(
            runner.evaluate(&[2.0, 0.0, f64::MAX]).unwrap_err(),
            RunError::NonfiniteRule {
                rule: s.rule_id("spring-force").unwrap(),
                span: s.rules()[1].span
            }
        );
        assert_eq!(runner.evaluate(&[0.25, 0.5, 16.0]).unwrap(), &[-4.0, 4.0]);
        let emitted = plan.emit_csharp();
        assert!(emitted.contains("double v3 = v0 - v1;"));
        assert!(emitted.contains("double v4 = v2 * v3;"));
        assert!(emitted.rfind("double.IsFinite").unwrap() < emitted.find("output[0]").unwrap());
    }
}
