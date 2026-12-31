//! Unified policy synthesis and domain-certified optimization.
//! The selected strategy is a validated typed DAG; no DSL spelling, parsing,
//! generated host callable or untrusted executable source is involved.
use crate::{
    numeric::{Instruction, Node as NumericNode},
    semantic_graph::TermId,
    semantic_optimizer::{Interval, Optimizer, ProofError},
    synthesis::{RuleId, SlotId, constrained::PolicyPlan},
};

/// Original source identity of a lowered numeric term. Rule and input spans
/// refer to the .nsynth declaration, not HIR or policy source coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermOrigin {
    Input {
        slot: SlotId,
        span: [u32; 2],
    },
    Rule {
        rule: RuleId,
        output: SlotId,
        span: [u32; 2],
    },
}

/// Internal validated bridge. Public outputs are first; hidden policy
/// operands are appended once and must never be published through the ABI.
struct Lowered {
    nodes: Vec<NumericNode>,
    origins: Vec<TermOrigin>,
    staged_roles: Vec<SlotId>,
    stage_index: Vec<Option<usize>>,
    outputs: Vec<TermId>,
    input_count: usize,
}
impl Lowered {
    fn new(policy: &PolicyPlan) -> Self {
        let plan = policy.plan();
        let mut nodes: Vec<NumericNode> =
            Vec::with_capacity(plan.inputs().len() + plan.steps().len());
        let mut origins = Vec::with_capacity(nodes.capacity());
        let mut terms = vec![None; plan.slots().len()];
        for (index, &slot) in plan.inputs().iter().enumerate() {
            let declaration = &plan.slots()[slot.0];
            terms[slot.0] = Some(nodes.len());
            nodes.push(NumericNode {
                instruction: Instruction::Input(index),
                dependencies: 1u64 << index,
                ty: declaration.type_name.clone(),
                span: declaration.span,
                origins: vec![(declaration.span, false)],
            });
            origins.push(TermOrigin::Input {
                slot,
                span: declaration.span,
            });
        }
        for step in plan.steps() {
            let rule = &step.rule;
            let a = terms[rule.inputs[0].0].expect("selected rule input");
            let b = terms[rule.inputs.last().unwrap().0].expect("selected rule input");
            let slot = &plan.slots()[rule.output.0];
            terms[rule.output.0] = Some(nodes.len());
            nodes.push(NumericNode {
                instruction: Instruction::Compute(rule.intrinsic, a, b),
                dependencies: nodes[a].dependencies | nodes[b].dependencies,
                ty: slot.type_name.clone(),
                span: rule.span,
                origins: vec![(rule.span, false)],
            });
            origins.push(TermOrigin::Rule {
                rule: step.rule_id,
                output: rule.output,
                span: rule.span,
            });
        }
        let mut staged_roles = Vec::new();
        let mut stage_index = vec![None; plan.slots().len()];
        for slot in plan.outputs().iter().copied().chain(
            policy
                .constraints()
                .iter()
                .flat_map(|c| c.predicate.slots()),
        ) {
            if stage_index[slot.0].is_none() {
                stage_index[slot.0] = Some(staged_roles.len());
                staged_roles.push(slot);
            }
        }
        let outputs = staged_roles
            .iter()
            .map(|s| terms[s.0].expect("constraint role is mandatory"))
            .collect();
        Self {
            nodes,
            origins,
            staged_roles,
            stage_index,
            outputs,
            input_count: plan.inputs().len(),
        }
    }
    fn optimize(&self, domain: &[Interval]) -> Result<Optimizer, ProofError> {
        Optimizer::derive_numeric(&self.nodes, &self.outputs, self.input_count, domain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        relations::Algebra,
        semantic_optimizer::Variant,
        semantic_profile::SemanticProfile,
        synthesis::{
            Request, Synthesis,
            constrained::{Policy, PolicyRequest},
            tests::{CATALOG, PROFILE, RELATIONS, SLOTS},
        },
    };
    const RULES: &str = "rule error Error target position -> difference cost 1\nrule spring-force Spring gain difference -> spring cost 2\nrule negate Negate spring -> negative cost 1\n";
    const POLICY: &str = "policy 1\nbudget work 5 scratch 48 steps 3\nresource error work 1 scratch 8\nresource spring-force work 2 scratch 8\nresource negate work 1 scratch 8\nrange spring -2 2\nwithin spring negative 4\n";
    fn interval(min: f64, max: f64) -> Interval {
        Interval::new(min, max).unwrap()
    }

    #[test]
    fn direct_lowering_keeps_abi_hidden_policy_roots_and_provenance() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let synthesis =
            Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let policy = Policy::parse(POLICY, &synthesis).unwrap();
        let id = |n| synthesis.slot_id(n).unwrap();
        let search = Request {
            available: &[id("gain"), id("position"), id("target")],
            goals: &[id("target")],
            context: &[algebra.id("Ready").unwrap()],
            budget: 10000,
            max_states: 100,
        };
        let request = PolicyRequest {
            search,
            samples: &[&[2.0, 0.0, 1.0]],
        };
        let plan = policy.plan(request).unwrap().plan.unwrap();
        let lowered = Lowered::new(&plan);
        assert_eq!(
            lowered.staged_roles,
            [id("target"), id("spring"), id("negative")]
        );
        assert_eq!(lowered.stage_index[id("difference").0], None);
        assert_eq!(lowered.stage_index[id("spring").0], Some(1));
        assert_eq!(
            lowered.origins[0],
            TermOrigin::Input {
                slot: id("gain"),
                span: synthesis.slots()[id("gain").0].span
            }
        );
        assert_eq!(
            lowered.origins[4],
            TermOrigin::Rule {
                rule: synthesis.rule_id("spring-force").unwrap(),
                output: id("spring"),
                span: synthesis.rules()[1].span
            }
        );
        assert!(plan.plan().steps()[1].rule.capability_proof.is_some());
        assert_eq!(
            plan.plan().steps()[1].requirements[0].supplied,
            search.context[0]
        );
        let optimizer = lowered
            .optimize(&[interval(2.0, 2.0), interval(0.0, 0.0), interval(-1.0, 1.0)])
            .unwrap();
        assert_eq!(
            optimizer
                .candidate(Variant::DomainSpecialized)
                .unwrap()
                .operations()
                .len(),
            3
        ); // hidden roots cannot be pruned
        assert_eq!(
            optimizer
                .dispatcher(Variant::DomainSpecialized)
                .unwrap()
                .evaluate(&[2.0, 0.0, 1.0])
                .unwrap()
                .1,
            [1.0, 2.0, -2.0]
        );
        assert_eq!(plan.runner().evaluate(&[2.0, 0.0, 1.0]).unwrap(), [1.0]);
    }
}
