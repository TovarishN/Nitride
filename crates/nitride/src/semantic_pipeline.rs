//! Unified policy synthesis and domain-certified optimization.
//! The selected strategy is a validated typed DAG; no DSL spelling, parsing,
//! generated host callable or untrusted executable source is involved.
use crate::{
    numeric::{Instruction, Intrinsic, Node as NumericNode},
    semantic_graph::TermId,
    semantic_optimizer::{
        Elimination, Interval, Metrics, Optimizer, ProofError, Unknown, Variant, Weights, transfer,
    },
    synthesis::{
        RuleId, SearchStatus, SlotId,
        constrained::{
            Policy, PolicyPlan, PolicyRequest, PolicyRequestError, PolicyResult, Predicate,
        },
    },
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

/// The domain is an optimization certificate scope, not a restriction on
/// checked fallback. RequireProven admits only a wholly certified selected plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofMode {
    RuntimeGuarded,
    RequireProven,
}
#[derive(Clone, Copy, Debug)]
pub struct CompileOptions<'a> {
    pub domain: &'a [Interval],
    pub weights: Weights,
    pub proof_mode: ProofMode,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileError {
    Search(PolicyRequestError),
    Domain(ProofError),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileStatus {
    Compiled,
    NoPlan,
    BudgetExceeded,
    /// The sample-optimal selected plan was not proven over the domain.
    /// No claim that every possible alternative is unprovable.
    SelectedPlanUnproven,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredicateStatus {
    Proven,
    Unproven,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PredicateCertificate {
    pub index: usize,
    pub span: [u32; 2],
    pub status: PredicateStatus,
    /// Value bound for a range or signed difference bound for a tolerance.
    /// None means unknown, not a demonstrated violation.
    pub bound: Option<Interval>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoleBound {
    pub role: SlotId,
    pub bound: Option<Interval>,
}
#[derive(Clone, Debug)]
pub struct DomainCertificate {
    domain: Vec<Interval>,
    roles: Vec<RoleBound>,
    unknown: Vec<Unknown>,
    predicates: Vec<PredicateCertificate>,
}
impl DomainCertificate {
    pub fn domain(&self) -> &[Interval] {
        &self.domain
    }
    pub fn roles(&self) -> &[RoleBound] {
        &self.roles
    }
    pub fn unknown(&self) -> &[Unknown] {
        &self.unknown
    }
    pub fn predicates(&self) -> &[PredicateCertificate] {
        &self.predicates
    }
    pub fn all_finite(&self) -> bool {
        self.unknown.is_empty()
    }
    pub fn all_proven(&self) -> bool {
        self.all_finite()
            && self
                .predicates
                .iter()
                .all(|c| c.status == PredicateStatus::Proven)
    }
}
fn certificate(plan: &PolicyPlan, lowered: &Lowered, optimizer: &Optimizer) -> DomainCertificate {
    let proof = optimizer.proof();
    let roles = lowered
        .origins
        .iter()
        .zip(proof.bounds())
        .map(|(&origin, &bound)| RoleBound {
            role: match origin {
                TermOrigin::Input { slot, .. } => slot,
                TermOrigin::Rule { output, .. } => output,
            },
            bound,
        })
        .collect();
    let bound =
        |role: SlotId| proof.output_bound(lowered.stage_index[role.0].expect("constraint root"));
    let predicates = plan
        .constraints()
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let (bound, required) = match c.predicate {
                Predicate::Range { slot, min, max } => (
                    bound(slot),
                    Interval::new(min, max).expect("validated policy"),
                ),
                Predicate::Within {
                    slot,
                    reference,
                    tolerance,
                } => {
                    let difference = match (bound(slot), bound(reference)) {
                        (Some(_), Some(_)) if slot == reference => Interval::new(0.0, 0.0),
                        (Some(a), Some(b)) => transfer(Intrinsic::Sub, a, b).ok(),
                        _ => None,
                    };
                    (
                        difference,
                        Interval::new(-tolerance, tolerance).expect("validated policy"),
                    )
                }
            };
            let status = if proof.all_finite() && bound.is_some_and(|b| required.encloses(b)) {
                PredicateStatus::Proven
            } else {
                PredicateStatus::Unproven
            };
            PredicateCertificate {
                index,
                span: c.span,
                status,
                bound,
            }
        })
        .collect();
    DomainCertificate {
        domain: proof.domain().to_vec(),
        roles,
        unknown: proof.unknown().to_vec(),
        predicates,
    }
}

/// A compiled policy retains the original author resource estimates and proof
/// witnesses. Optimizer metrics are separate, structural core counts.
#[derive(Debug)]
pub struct CompiledPolicy {
    policy: PolicyPlan,
    optimizer: Optimizer,
    origins: Vec<TermOrigin>,
    staged_roles: Vec<SlotId>,
    stage_index: Vec<Option<usize>>,
    certificate: DomainCertificate,
    preferred: Variant,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VariantInfo {
    pub variant: Variant,
    pub metrics: Metrics,
    pub policy_predicates: usize,
    pub staged_slots: usize,
}
impl CompiledPolicy {
    /// Original strategy and proofs, for inspection. Its raw plan does not
    /// execute optimizer dispatch or enforce the unified policy API.
    pub fn selected_policy(&self) -> &PolicyPlan {
        &self.policy
    }
    pub fn certificate(&self) -> &DomainCertificate {
        &self.certificate
    }
    pub fn origins(&self) -> &[TermOrigin] {
        &self.origins
    }
    pub fn staged_roles(&self) -> &[SlotId] {
        &self.staged_roles
    }
    pub fn preferred(&self) -> Variant {
        self.preferred
    }
    pub fn variants(&self) -> Vec<VariantInfo> {
        self.optimizer
            .candidates()
            .iter()
            .map(|c| VariantInfo {
                variant: c.variant(),
                metrics: c.metrics(),
                policy_predicates: self.policy.constraints().len(),
                staged_slots: self.staged_roles.len(),
            })
            .collect()
    }
    pub fn pareto(&self) -> Vec<Variant> {
        self.optimizer.pareto()
    }
    pub fn eliminations(&self, variant: Variant) -> Option<&[Elimination]> {
        self.optimizer.candidate(variant).map(|c| c.evidence())
    }
    pub fn choose(&self, weights: Weights) -> Variant {
        self.optimizer.choose(weights)
    }
    pub fn stage_index(&self, role: SlotId) -> Option<usize> {
        self.stage_index.get(role.0).copied().flatten()
    }
}
#[derive(Debug)]
pub struct CompileResult {
    pub status: CompileStatus,
    pub search: PolicyResult,
    pub certificate: Option<DomainCertificate>,
    pub compiled: Option<CompiledPolicy>,
}

/// Search the supplied rule library using declared costs and policy samples,
/// then derive and select variants of that one chosen strategy. This is not a
/// joint global optimum over every possible optimized strategy.
pub fn compile(
    policy: &Policy<'_, '_>,
    request: PolicyRequest<'_>,
    options: CompileOptions<'_>,
) -> Result<CompileResult, CompileError> {
    if options.domain.len() != request.search.available.len() {
        return Err(CompileError::Domain(ProofError::InputCount {
            expected: request.search.available.len(),
            actual: options.domain.len(),
        }));
    }
    let search = policy.plan(request).map_err(CompileError::Search)?;
    if search.status != SearchStatus::Found {
        let status = match search.status {
            SearchStatus::NoPlan => CompileStatus::NoPlan,
            SearchStatus::BudgetExceeded => CompileStatus::BudgetExceeded,
            SearchStatus::Found => unreachable!(),
        };
        return Ok(CompileResult {
            status,
            search,
            certificate: None,
            compiled: None,
        });
    }
    let selected = search.plan.as_ref().expect("found plan");
    let lowered = Lowered::new(selected);
    let optimizer = lowered
        .optimize(options.domain)
        .map_err(CompileError::Domain)?;
    let cert = certificate(selected, &lowered, &optimizer);
    if options.proof_mode == ProofMode::RequireProven && !cert.all_proven() {
        return Ok(CompileResult {
            status: CompileStatus::SelectedPlanUnproven,
            search,
            certificate: Some(cert),
            compiled: None,
        });
    }
    let preferred = optimizer.choose(options.weights);
    let compiled = CompiledPolicy {
        policy: selected.clone(),
        optimizer,
        origins: lowered.origins,
        staged_roles: lowered.staged_roles,
        stage_index: lowered.stage_index,
        certificate: cert.clone(),
        preferred,
    };
    Ok(CompileResult {
        status: CompileStatus::Compiled,
        search,
        certificate: Some(cert),
        compiled: Some(compiled),
    })
}

mod execution;
pub use execution::*;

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
    #[test]
    fn compile_distinguishes_search_failure_and_unproven_selected_plan() {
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
        let domain = [interval(2.0, 2.0), interval(0.0, 0.0), interval(-1.0, 1.0)];
        let options = CompileOptions {
            domain: &domain,
            weights: Weights {
                operations: 10,
                checks: 1,
                scratch_slots: 1,
            },
            proof_mode: ProofMode::RequireProven,
        };
        let result = compile(&policy, request, options).unwrap();
        assert_eq!(result.status, CompileStatus::Compiled);
        let compiled = result.compiled.unwrap();
        assert!(compiled.certificate().all_proven());
        assert_eq!(
            compiled.certificate().predicates()[1].bound,
            Some(interval(-4.0, 4.0))
        );
        assert_eq!(compiled.selected_policy().resources().work, 4);
        assert_eq!(compiled.variants()[0].staged_slots, 3);
        let wide = [domain[0], domain[1], interval(-2.0, 2.0)];
        let unproven = compile(
            &policy,
            request,
            CompileOptions {
                domain: &wide,
                ..options
            },
        )
        .unwrap();
        assert_eq!(unproven.status, CompileStatus::SelectedPlanUnproven);
        assert_eq!(unproven.search.status, SearchStatus::Found);
        assert!(unproven.compiled.is_none());
        assert!(unproven.certificate.as_ref().unwrap().all_finite());
        assert!(!unproven.certificate.unwrap().all_proven());
        let guarded = compile(
            &policy,
            request,
            CompileOptions {
                domain: &wide,
                proof_mode: ProofMode::RuntimeGuarded,
                ..options
            },
        )
        .unwrap()
        .compiled
        .unwrap();
        assert!(!guarded.certificate().all_proven());
        let overflow = [interval(2.0, f64::MAX), domain[1], wide[2]];
        let guarded = compile(
            &policy,
            request,
            CompileOptions {
                domain: &overflow,
                proof_mode: ProofMode::RuntimeGuarded,
                ..options
            },
        )
        .unwrap()
        .compiled
        .unwrap();
        assert!(!guarded.certificate().all_finite());
        assert_eq!(guarded.variants().len(), 1);
        for (search, status) in [
            (
                Request {
                    context: &[],
                    ..search
                },
                CompileStatus::NoPlan,
            ),
            (
                Request {
                    budget: 1,
                    ..search
                },
                CompileStatus::BudgetExceeded,
            ),
        ] {
            let result = compile(&policy, PolicyRequest { search, ..request }, options).unwrap();
            assert_eq!(result.status, status);
            assert!(result.compiled.is_none() && result.certificate.is_none());
        }
        assert!(matches!(
            compile(
                &policy,
                request,
                CompileOptions {
                    domain: &domain[..2],
                    ..options
                }
            ),
            Err(CompileError::Domain(ProofError::InputCount { .. }))
        ));
    }
    #[test]
    fn unified_guards_match_original_policy_and_hide_intermediates() {
        use crate::synthesis::{RunError, constrained::PolicyRunError};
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
        let domain = [interval(2.0, 2.0), interval(0.0, 0.0), interval(-1.0, 1.0)];
        let compiled = compile(
            &policy,
            request,
            CompileOptions {
                domain: &domain,
                weights: Weights {
                    operations: 10,
                    checks: 1,
                    scratch_slots: 1,
                },
                proof_mode: ProofMode::RequireProven,
            },
        )
        .unwrap()
        .compiled
        .unwrap();
        let mut runner = compiled
            .runner_with_variant(Variant::DomainSpecialized)
            .unwrap();
        let mut original = compiled.selected_policy().runner();
        let (variant, result) = runner.evaluate(&[2.0, 0.0, -0.0]).unwrap();
        assert_eq!(variant, Variant::DomainSpecialized);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].to_bits(), (-0.0f64).to_bits());
        let (variant, result) = runner.evaluate(&[1.0, 0.0, 1.0]).unwrap();
        assert_eq!(variant, Variant::General);
        assert_eq!(result, [1.0]);
        for input in [
            &[2.0, 0.0, 2.0][..],
            &[f64::MAX, 0.0, 2.0],
            &[f64::NAN, 0.0, 0.0],
            &[],
        ] {
            assert_eq!(
                runner.evaluate(input).unwrap_err(),
                original.evaluate(input).unwrap_err()
            );
        }
        assert_eq!(
            runner.evaluate(&[f64::MAX, 0.0, 2.0]).unwrap_err(),
            PolicyRunError::Numeric(RunError::NonfiniteRule {
                rule: synthesis.rule_id("spring-force").unwrap(),
                span: synthesis.rules()[1].span
            })
        );
        let cs = compiled
            .emit_csharp_with_variant(Variant::DomainSpecialized)
            .unwrap();
        assert!(cs.contains("private static class Core"));
        assert!(cs.contains("stackalloc double[3]"));
        assert!(cs.contains("staged[..1].CopyTo(output)"));
        assert!(cs.find("policy constraint 1").unwrap() < cs.find("CopyTo(output)").unwrap());
        assert!(cs.contains("nonfinite rule 1"));
        assert!(cs.contains(&format!("nonfinite input slot {}", id("gain").0)));
        assert!(matches!(
            compiled.calibrate(&[&[2.0, 0.0, 2.0]], 3),
            Err(PipelineCalibrationError::Policy { sample: 0, .. })
        ));
        let cal = compiled.calibrate(&[&[2.0, 0.0, 0.0]], 3).unwrap();
        assert!(compiled.runner_with_variant(cal.fastest()).is_some());
    }
    #[test]
    fn zero_step_plan_and_self_tolerance_are_exact_at_finite_extremes() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let synthesis =
            Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let target = synthesis.slot_id("target").unwrap();
        let source = POLICY.replace(
            "range spring -2 2\nwithin spring negative 4\n",
            "within target target 0\n",
        );
        let policy = Policy::parse(&source, &synthesis).unwrap();
        let search = Request {
            available: &[target],
            goals: &[target],
            context: &[],
            budget: 10000,
            max_states: 100,
        };
        let request = PolicyRequest {
            search,
            samples: &[&[f64::MAX]],
        };
        let domain = [interval(-f64::MAX, f64::MAX)];
        let options = CompileOptions {
            domain: &domain,
            weights: Weights {
                operations: 10,
                checks: 1,
                scratch_slots: 1,
            },
            proof_mode: ProofMode::RequireProven,
        };
        let compiled = compile(&policy, request, options)
            .unwrap()
            .compiled
            .unwrap();
        assert_eq!(compiled.selected_policy().plan().cost(), 0);
        assert!(compiled.certificate().all_proven());
        assert_eq!(
            compiled.certificate().predicates()[0].bound,
            Some(interval(0.0, 0.0))
        );
        assert_eq!(compiled.staged_roles(), [target]);
        let mut runner = compiled.runner();
        for x in [f64::MAX, -f64::MAX, -0.0, 0.0, f64::from_bits(1)] {
            let (_, result) = runner.evaluate(&[x]).unwrap();
            assert_eq!(result[0].to_bits(), x.to_bits());
        }
        let no_constraints =
            Policy::parse(&source.replace("within target target 0\n", ""), &synthesis).unwrap();
        let compiled = compile(
            &no_constraints,
            PolicyRequest {
                samples: &[],
                ..request
            },
            options,
        )
        .unwrap()
        .compiled
        .unwrap();
        assert!(compiled.certificate().all_proven());
        assert_eq!(compiled.selected_policy().sample_count(), 0);
    }
}
