//! Unified policy synthesis and domain-certified optimization.
//! The selected strategy is a validated typed DAG; no DSL spelling, parsing,
//! generated host callable or untrusted executable source is involved.
use crate::{
    numeric::{Instruction, Node as NumericNode},
    semantic_graph::TermId,
    semantic_optimizer::{
        Elimination, Interval, Metrics, Optimizer, ProofError, TargetCost, TargetCosts, Unknown,
        Variant, Weights,
    },
    synthesis::{
        RuleId, SearchStatus, SlotId,
        constrained::{
            CertifiedStatus, Policy, PolicyPlan, PolicyRequest, PolicyRequestError, PolicyResult,
            ProofRejections, RankingStats,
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
    /// Continue searching when a producer cannot be certified over the domain.
    SearchProven,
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
    NoCertifiedPlan,
    NoOptimizedPlan,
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
    let stage = |role: SlotId| lowered.stage_index[role.0].expect("constraint root");
    let bound = |role| proof.output_bound(stage(role));
    let difference = |left, right| proof.output_difference_bound(stage(left), stage(right));
    let predicates = plan
        .constraints()
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let (bound, required) = c.predicate.interval_bounds(bound, difference);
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

/// Maximum direct-core structural counts for an in-domain preference.
/// General fallback outside the domain may exceed these limits; policy
/// estimates and runtime predicate guards are separate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoreLimits {
    pub operations: Option<usize>,
    pub checks: Option<usize>,
    pub scratch_slots: Option<usize>,
}
impl CoreLimits {
    pub fn allows(self, m: Metrics) -> bool {
        self.operations.is_none_or(|max| m.operations <= max)
            && self.checks.is_none_or(|max| m.checks <= max)
            && self.scratch_slots.is_none_or(|max| m.scratch_slots <= max)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct JointOptions<'a> {
    pub domain: &'a [Interval],
    pub weights: Weights,
    pub limits: CoreLimits,
}
fn choose_core(
    optimizer: &Optimizer,
    weights: Weights,
    limits: CoreLimits,
) -> Option<(u64, Variant)> {
    optimizer
        .pareto()
        .into_iter()
        .filter_map(|variant| {
            let metrics = optimizer
                .candidate(variant)
                .expect("known variant")
                .metrics();
            limits
                .allows(metrics)
                .then_some((weights.score(metrics), variant))
        })
        .min()
}

#[derive(Clone, Copy)]
enum CoreCost {
    Generic(Weights),
    Target(TargetCosts),
}
impl CoreCost {
    fn choose(self, optimizer: &Optimizer, limits: CoreLimits) -> Option<(u64, Variant)> {
        match self {
            Self::Generic(weights) => choose_core(optimizer, weights, limits),
            Self::Target(target) => optimizer
                .candidates()
                .iter()
                .filter(|c| limits.allows(c.metrics()))
                .map(|c| (c.target_cost(target).total(), c.variant()))
                .min(),
        }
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
    limits: CoreLimits,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VariantInfo {
    pub variant: Variant,
    pub metrics: Metrics,
    pub policy_predicates: usize,
    pub staged_slots: usize,
    pub eligible_preference: bool,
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
                eligible_preference: self.preference_allowed(c.variant()),
            })
            .collect()
    }
    pub fn core_limits(&self) -> CoreLimits {
        self.limits
    }
    pub fn preference_allowed(&self, variant: Variant) -> bool {
        self.optimizer
            .candidate(variant)
            .is_some_and(|c| self.limits.allows(c.metrics()))
    }
    pub fn pareto(&self) -> Vec<Variant> {
        self.optimizer
            .pareto()
            .into_iter()
            .filter(|&v| self.preference_allowed(v))
            .collect()
    }
    pub fn eliminations(&self, variant: Variant) -> Option<&[Elimination]> {
        self.optimizer.candidate(variant).map(|c| c.evidence())
    }
    pub fn choose(&self, weights: Weights) -> Variant {
        choose_core(&self.optimizer, weights, self.limits)
            .expect("at least one eligible variant")
            .1
    }
    /// Re-rank equivalent eligible cores for a different target; does not
    /// re-synthesize the strategy. Use compile_joint_for_target for that.
    pub fn choose_for_target(&self, target: TargetCosts) -> Variant {
        CoreCost::Target(target)
            .choose(&self.optimizer, self.limits)
            .expect("at least one eligible variant")
            .1
    }
    pub fn target_cost(&self, variant: Variant, target: TargetCosts) -> Option<TargetCost> {
        self.optimizer
            .candidate(variant)
            .map(|c| c.target_cost(target))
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
    pub proof_rejections: Option<ProofRejections>,
    pub ranking: Option<RankingStats>,
}

/// Search the supplied rule library using declared cost. RuntimeGuarded
/// and RequireProven select by samples first; SearchProven proves during
/// search and selects the least declared-cost certified strategy.
pub fn compile(
    policy: &Policy<'_, '_>,
    request: PolicyRequest<'_>,
    options: CompileOptions<'_>,
) -> Result<CompileResult, CompileError> {
    validate_domain(request, options.domain)?;
    let (search, failure, proof_rejections) = if options.proof_mode == ProofMode::SearchProven {
        let result = policy
            .plan_certified(request, options.domain)
            .map_err(CompileError::Search)?;
        (
            result.search,
            certified_status(result.status),
            Some(result.proof_rejections),
        )
    } else {
        let search = policy.plan(request).map_err(CompileError::Search)?;
        let failure = match search.status {
            SearchStatus::NoPlan => CompileStatus::NoPlan,
            SearchStatus::BudgetExceeded => CompileStatus::BudgetExceeded,
            SearchStatus::Found => CompileStatus::Compiled,
        };
        (search, failure, None)
    };
    finish(
        search,
        failure,
        options,
        CoreLimits::default(),
        proof_rejections,
        None,
        CoreCost::Generic(options.weights),
    )
}

/// Exhaustively rank certified **ordered goal-prefix DAGs** under a shared
/// bounded search. Minimize weighted structural core score, then declared
/// cost, then deterministic discovery order. No partial winner on exhaustion.
pub fn compile_joint(
    policy: &Policy<'_, '_>,
    request: PolicyRequest<'_>,
    options: JointOptions<'_>,
) -> Result<CompileResult, CompileError> {
    compile_joint_costed(policy, request, options, CoreCost::Generic(options.weights))
}

/// Exhaustively rank certified strategies and all eligible derived cores
/// using the caller's target costs rather than generic structural weights.
pub fn compile_joint_for_target(
    policy: &Policy<'_, '_>,
    request: PolicyRequest<'_>,
    options: JointOptions<'_>,
    target: TargetCosts,
) -> Result<CompileResult, CompileError> {
    compile_joint_costed(policy, request, options, CoreCost::Target(target))
}

fn compile_joint_costed(
    policy: &Policy<'_, '_>,
    request: PolicyRequest<'_>,
    options: JointOptions<'_>,
    cost: CoreCost,
) -> Result<CompileResult, CompileError> {
    validate_domain(request, options.domain)?;
    let mut rank =
        |plan: &PolicyPlan| prepare_certified_candidate(plan, options, cost).map(|p| p.score);
    let result = policy
        .plan_certified_ranked(request, options.domain, &mut rank)
        .map_err(CompileError::Search)?;
    finish(
        result.search,
        certified_status(result.status),
        CompileOptions {
            domain: options.domain,
            weights: options.weights,
            proof_mode: ProofMode::SearchProven,
        },
        options.limits,
        Some(result.proof_rejections),
        result.ranking,
        cost,
    )
}

struct PreparedCandidate {
    lowered: Lowered,
    optimizer: Optimizer,
    certificate: DomainCertificate,
    score: u64,
    preferred: Variant,
}
fn prepare_certified_candidate(
    plan: &PolicyPlan,
    options: JointOptions<'_>,
    cost: CoreCost,
) -> Option<PreparedCandidate> {
    let lowered = Lowered::new(plan);
    let optimizer = lowered
        .optimize(options.domain)
        .expect("bounded validated numeric plan");
    let certificate = certificate(plan, &lowered, &optimizer);
    if !certificate.all_proven() {
        return None;
    }
    let (score, preferred) = cost.choose(&optimizer, options.limits)?;
    Some(PreparedCandidate {
        lowered,
        optimizer,
        certificate,
        score,
        preferred,
    })
}
fn assemble_policy(
    selected: &PolicyPlan,
    lowered: Lowered,
    optimizer: Optimizer,
    certificate: DomainCertificate,
    preferred: Variant,
    limits: CoreLimits,
) -> CompiledPolicy {
    CompiledPolicy {
        policy: selected.clone(),
        optimizer,
        origins: lowered.origins,
        staged_roles: lowered.staged_roles,
        stage_index: lowered.stage_index,
        certificate,
        preferred,
        limits,
    }
}

fn validate_domain(request: PolicyRequest<'_>, domain: &[Interval]) -> Result<(), CompileError> {
    if domain.len() != request.search.available.len() {
        return Err(CompileError::Domain(ProofError::InputCount {
            expected: request.search.available.len(),
            actual: domain.len(),
        }));
    }
    Ok(())
}
fn certified_status(status: CertifiedStatus) -> CompileStatus {
    match status {
        CertifiedStatus::Found => CompileStatus::Compiled,
        CertifiedStatus::NoCertifiedPlan => CompileStatus::NoCertifiedPlan,
        CertifiedStatus::NoOptimizedPlan => CompileStatus::NoOptimizedPlan,
        CertifiedStatus::BudgetExceeded => CompileStatus::BudgetExceeded,
    }
}
fn finish(
    search: PolicyResult,
    failure: CompileStatus,
    options: CompileOptions<'_>,
    limits: CoreLimits,
    proof_rejections: Option<ProofRejections>,
    ranking: Option<RankingStats>,
    cost: CoreCost,
) -> Result<CompileResult, CompileError> {
    if search.status != SearchStatus::Found {
        return Ok(CompileResult {
            status: failure,
            search,
            certificate: None,
            compiled: None,
            proof_rejections,
            ranking,
        });
    }
    let selected = search.plan.as_ref().expect("found plan");
    let lowered = Lowered::new(selected);
    let optimizer = lowered
        .optimize(options.domain)
        .map_err(CompileError::Domain)?;
    let cert = certificate(selected, &lowered, &optimizer);
    if options.proof_mode != ProofMode::RuntimeGuarded && !cert.all_proven() {
        return Ok(CompileResult {
            status: CompileStatus::SelectedPlanUnproven,
            search,
            certificate: Some(cert),
            compiled: None,
            proof_rejections,
            ranking,
        });
    }
    let Some((score, preferred)) = cost.choose(&optimizer, limits) else {
        return Ok(CompileResult {
            status: CompileStatus::NoOptimizedPlan,
            search,
            certificate: Some(cert),
            compiled: None,
            proof_rejections,
            ranking,
        });
    };
    debug_assert!(ranking.is_none_or(|r| r.best_score == Some(score)));
    let compiled = assemble_policy(
        selected,
        lowered,
        optimizer,
        cert.clone(),
        preferred,
        limits,
    );
    Ok(CompileResult {
        status: CompileStatus::Compiled,
        search,
        certificate: Some(cert),
        compiled: Some(compiled),
        proof_rejections,
        ranking,
    })
}

mod batch_execution;
pub use batch_execution::*;
mod global_execution;
pub use global_execution::*;
mod fusion_execution;
pub use fusion_execution::*;

mod execution_schedule;
pub use execution_schedule::*;

mod joint_transitions;
pub use joint_transitions::*;

mod transitions;
pub use transitions::*;

mod partition;
pub use partition::*;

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
    fn fused_policies_share_staged_roots_without_sharing_guards_or_abi() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let synthesis =
            Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let policy_a = Policy::parse(POLICY, &synthesis).unwrap();
        let policy_b = Policy::parse(
            &POLICY
                .replace("range spring -2 2", "range spring -4 4")
                .replace("within spring negative 4", "within spring negative 8"),
            &synthesis,
        )
        .unwrap();
        let id = |n| synthesis.slot_id(n).unwrap();
        let domain = [interval(2., 2.), interval(0., 0.), interval(-1., 1.)];
        let build = |policy: &Policy, goal| {
            compile(
                policy,
                PolicyRequest {
                    search: Request {
                        available: &[id("gain"), id("position"), id("target")],
                        goals: &[id(goal)],
                        context: &[algebra.id("Ready").unwrap()],
                        budget: 10000,
                        max_states: 100,
                    },
                    samples: &[],
                },
                CompileOptions {
                    domain: &domain,
                    weights: Weights {
                        operations: 10,
                        checks: 1,
                        scratch_slots: 1,
                    },
                    proof_mode: ProofMode::SearchProven,
                },
            )
            .unwrap()
            .compiled
            .unwrap()
        };
        let mut a = build(&policy_a, "target");
        let mut b = build(&policy_b, "negative");
        assert!(a.preference_allowed(Variant::DomainSpecialized));
        assert!(b.preference_allowed(Variant::DomainSpecialized));
        a.preferred = Variant::DomainSpecialized;
        b.preferred = Variant::DomainSpecialized;
        let mut fused = FusedPolicyRunner::new(
            3,
            &[
                PolicyFusionMember {
                    policy: &a,
                    inputs: &[0, 1, 2],
                },
                PolicyFusionMember {
                    policy: &b,
                    inputs: &[0, 1, 2],
                },
            ],
        )
        .unwrap();
        let mut run_a = a.runner();
        let mut run_b = b.runner();
        for row in [
            [2., 0., -0.],
            [2., 0., 1.],
            [2., 0., 1.5],
            [2., 0., 3.],
            [f64::NAN, 0., 0.],
            [2., 0., 0.5],
        ] {
            let result = fused.evaluate(&row).unwrap();
            assert_eq!(result.stats.original_operations, 6);
            assert_eq!(result.stats.fused_operations, 3);
            for (i, runner) in [&mut run_a, &mut run_b].into_iter().enumerate() {
                let bits = |(v, x): (Variant, &[f64])| {
                    (v, x.iter().map(|x| x.to_bits()).collect::<Vec<_>>())
                };
                assert_eq!(
                    result.member(i).unwrap().map(bits),
                    runner.evaluate(&row).map(bits)
                );
            }
            if row[2] == 1.5 {
                assert_eq!(result.stats.fallback_members, 2);
                assert!(result.member(0).unwrap().is_err());
                assert!(result.member(1).unwrap().is_ok());
            }
        }
        let result = fused.evaluate(&[2., 0., 1.]).unwrap();
        assert_eq!(result.stats.evaluated, 3);
    }

    #[test]
    fn global_planner_mixes_fusion_and_incremental_under_explicit_costs() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let synthesis =
            Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let policy = Policy::parse(POLICY, &synthesis).unwrap();
        let id = |n| synthesis.slot_id(n).unwrap();
        let domain = [interval(2., 2.), interval(0., 0.), interval(-1., 1.)];
        let build = |goal| {
            compile(
                &policy,
                PolicyRequest {
                    search: Request {
                        available: &[id("gain"), id("position"), id("target")],
                        goals: &[id(goal)],
                        context: &[algebra.id("Ready").unwrap()],
                        budget: 10000,
                        max_states: 100,
                    },
                    samples: &[],
                },
                CompileOptions {
                    domain: &domain,
                    weights: Weights {
                        operations: 10,
                        checks: 1,
                        scratch_slots: 1,
                    },
                    proof_mode: ProofMode::SearchProven,
                },
            )
            .unwrap()
            .compiled
            .unwrap()
        };
        let a = build("target");
        let b = build("negative");
        let c = build("spring");
        let descriptors = [
            PolicyFusionMember {
                policy: &a,
                inputs: &[0, 1, 2],
            },
            PolicyFusionMember {
                policy: &b,
                inputs: &[0, 1, 2],
            },
            PolicyFusionMember {
                policy: &c,
                inputs: &[0, 1, 3],
            },
        ];
        let rows: Vec<_> = (0..32)
            .map(|i| [2., 0., (i as f64 - 16.) / 16., 0.5])
            .collect();
        let refs: Vec<_> = rows.iter().map(|x| x.as_slice()).collect();
        let options = GlobalOptions {
            capacity: 7,
            costs: GlobalCosts {
                scalar_operation: 100,
                batch_scalar_operation: 100,
                simd_pair: 200,
                dependency_scan: 1,
                input_compare: 1,
                fusion_scan: 1,
                batch_setup: 10,
                worker_launch: 100,
                barrier: 100,
                buffer_byte: 0,
            },
            max_value_buffer_bytes: 4096,
            parallel_workers: None,
            allow_simd: false,
            profile_work_budget: 1_000_000,
            search_work_budget: 10000,
        };
        let report = synthesize_global_execution(4, &descriptors, &refs, options).unwrap();
        assert_eq!(report.status, GlobalStatus::Compiled);
        let plan = report.selected.unwrap();
        assert_eq!(
            plan.groups()
                .iter()
                .map(|g| (&g.members, g.mode))
                .collect::<Vec<_>>(),
            [
                (&vec![0, 1], GlobalMode::Fused),
                (&vec![2], GlobalMode::Incremental)
            ]
        );
        let mut runner = plan.runner();
        let mut ordinary = [a.runner(), b.runner(), c.runner()];
        let extra = [
            [2., 0., 1.5, 0.5],
            [2., 0., 0.5, f64::NAN],
            [2., 0., -0., 0.5],
        ];
        let extra_refs: Vec<_> = extra.iter().map(|x| x.as_slice()).collect();
        for chunk in refs.chunks(7).chain([extra_refs.as_slice()]) {
            let actual = runner.evaluate(chunk).unwrap();
            assert_eq!(actual.rows(), chunk.len());
            assert_eq!(actual.members(), 3);
            for (r, row) in chunk.iter().enumerate() {
                for (m, base) in ordinary.iter_mut().enumerate() {
                    let local = [row[0], row[1], row[if m == 2 { 3 } else { 2 }]];
                    let bits = |(v, x): (Variant, &[f64])| {
                        (v, x.iter().map(|x| x.to_bits()).collect::<Vec<_>>())
                    };
                    assert_eq!(
                        actual.cell(r, m).unwrap().map(bits),
                        base.evaluate(&local).map(bits)
                    );
                }
            }
            assert!(actual.cell(chunk.len(), 0).is_none());
        }
        assert!(runner.evaluate(&[&[]]).is_err());
        assert_eq!(
            synthesize_global_execution(
                4,
                &descriptors,
                &refs,
                GlobalOptions {
                    profile_work_budget: 1,
                    ..options
                }
            )
            .unwrap()
            .status,
            GlobalStatus::ProfileBudgetExceeded
        );
        assert_eq!(
            synthesize_global_execution(
                4,
                &descriptors,
                &refs,
                GlobalOptions {
                    search_work_budget: 1,
                    ..options
                }
            )
            .unwrap()
            .status,
            GlobalStatus::SearchBudgetExceeded
        );
        assert_eq!(
            synthesize_global_execution(
                4,
                &descriptors,
                &refs,
                GlobalOptions {
                    max_value_buffer_bytes: 1,
                    ..options
                }
            )
            .unwrap()
            .status,
            GlobalStatus::NoFeasibleSchedule
        );
        assert!(matches!(
            synthesize_global_execution(4, &descriptors, &extra_refs, options),
            Err(GlobalError::TraceRejected {
                row: 0,
                member: 0,
                ..
            })
        ));
        let scalar_batch = synthesize_global_execution(
            4,
            &descriptors[..1],
            &refs,
            GlobalOptions {
                costs: GlobalCosts {
                    batch_scalar_operation: 1,
                    dependency_scan: 1000,
                    input_compare: 1000,
                    ..options.costs
                },
                ..options
            },
        )
        .unwrap()
        .selected
        .unwrap();
        assert_eq!(scalar_batch.groups()[0].mode, GlobalMode::ScalarBatch);
        let mut batch = scalar_batch.runner();
        let actual = batch.evaluate(&extra_refs).unwrap();
        let mut base = a.runner();
        for (i, row) in extra_refs.iter().enumerate() {
            assert_eq!(
                actual.cell(i, 0).unwrap().map(|(v, x)| (v, x[0].to_bits())),
                base.evaluate(&row[..3]).map(|(v, x)| (v, x[0].to_bits()))
            );
        }
        if crate::semantic_optimizer::simd_available() {
            let report = synthesize_global_execution(
                4,
                &descriptors[..1],
                &refs,
                GlobalOptions {
                    allow_simd: true,
                    costs: GlobalCosts {
                        simd_pair: 1,
                        dependency_scan: 1000,
                        input_compare: 1000,
                        ..options.costs
                    },
                    ..options
                },
            )
            .unwrap();
            let plan = report.selected.unwrap();
            assert_eq!(plan.groups()[0].mode, GlobalMode::SimdBatch);
            let mut runner = plan.runner();
            let actual = runner.evaluate(&extra_refs).unwrap();
            let mut base = a.runner();
            for (i, row) in extra_refs.iter().enumerate() {
                assert_eq!(
                    actual.cell(i, 0).unwrap().map(|(v, x)| (v, x[0].to_bits())),
                    base.evaluate(&row[..3]).map(|(v, x)| (v, x[0].to_bits()))
                );
            }
        }
    }

    #[test]
    fn correlated_tolerance_is_shared_by_search_joint_and_certificate() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(&format!("{SLOTS}{RULES}"), &algebra, &[&profile]).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let policy_source = POLICY.split("range spring").next().unwrap();
        let policy = Policy::parse(
            &format!("{policy_source}within target difference 0.250000000001"),
            &s,
        )
        .unwrap();
        let request = PolicyRequest {
            search: Request {
                available: &[id("target"), id("position"), id("gain")],
                goals: &[id("difference")],
                context: &[algebra.id("Ready").unwrap()],
                budget: 10000,
                max_states: 100,
            },
            samples: &[],
        };
        let domain = [
            interval(-100.0, 100.0),
            interval(0.25, 0.25),
            interval(2.0, 2.0),
        ];
        let weights = Weights {
            operations: 10,
            checks: 1,
            scratch_slots: 1,
        };
        assert_eq!(
            policy.plan_certified(request, &domain).unwrap().status,
            CertifiedStatus::Found
        );
        let result = compile(
            &policy,
            request,
            CompileOptions {
                domain: &domain,
                weights,
                proof_mode: ProofMode::SearchProven,
            },
        )
        .unwrap();
        let compiled = result.compiled.unwrap();
        let bound = compiled.certificate().predicates()[0].bound.unwrap();
        assert!(interval(0.249999999999, 0.250000000001).encloses(bound));
        let joint = compile_joint(
            &policy,
            request,
            JointOptions {
                domain: &domain,
                weights,
                limits: CoreLimits::default(),
            },
        )
        .unwrap()
        .compiled
        .unwrap();
        assert_eq!(joint.certificate().predicates()[0].bound, Some(bound));
        let mut run = joint.runner();
        assert_eq!(run.evaluate(&[100.0, 0.25, 2.0]).unwrap().1, [99.75]);
        assert!(run.evaluate(&[100.0, 0.5, 2.0]).is_err());
        let tight = Policy::parse(
            &format!("{policy_source}within target difference 0.249"),
            &s,
        )
        .unwrap();
        assert_eq!(
            tight.plan_certified(request, &domain).unwrap().status,
            CertifiedStatus::NoCertifiedPlan
        );
        // Equal ranges of distinct input roles are not a relationship.
        let wide = [domain[0], domain[0], domain[2]];
        assert_eq!(
            policy.plan_certified(request, &wide).unwrap().status,
            CertifiedStatus::NoCertifiedPlan
        );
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
        let mut incremental = compiled.incremental_runner();
        let mut normal = compiled.runner();
        let accepted = [1., 0., 1.]; // general fallback
        let (v, _, out) = incremental.evaluate(&accepted).unwrap();
        assert_eq!((v, out), normal.evaluate(&accepted).unwrap());
        for input in [
            &[2., 0., 2.][..],
            &[f64::MAX, 0., 2.],
            &[f64::NAN, 0., 0.],
            &[],
        ] {
            assert_eq!(
                incremental.evaluate(input).unwrap_err(),
                normal.evaluate(input).unwrap_err()
            );
        }
        // No cache warming by rejected general-fallback policy/numeric calls.
        let (v, stats, out) = incremental.evaluate(&accepted).unwrap();
        assert_eq!(stats.evaluated, 0);
        assert_eq!((v, out), normal.evaluate(&accepted).unwrap());
        for input in [[2., 0., -0.], [2., 0., 0.], [1., 0., 1.]] {
            let (v, _, out) = incremental.evaluate(&input).unwrap();
            let (expected, raw) = normal.evaluate(&input).unwrap();
            assert_eq!(v, expected);
            assert_eq!(out[0].to_bits(), raw[0].to_bits());
        }
        use crate::semantic_optimizer::{BatchMode, simd_available};
        let inputs: &[&[f64]] = &[
            &[2., 0., -0.],
            &[1., 0., 1.],
            &[2., 0., 2.],
            &[f64::MAX, 0., 2.],
            &[f64::NAN, 0., 0.],
            &[],
            &[2., 0., 0.],
        ];
        let mut batch = compiled
            .batch_runner(
                7,
                if simd_available() {
                    BatchMode::Simd
                } else {
                    BatchMode::Scalar
                },
            )
            .unwrap();
        let out = batch.evaluate(inputs).unwrap();
        for (i, input) in inputs.iter().enumerate() {
            match normal.evaluate(input) {
                Ok((v, expected)) => {
                    let (actual_v, actual) = out.row(i).unwrap().unwrap();
                    assert_eq!(v, actual_v);
                    assert_eq!(actual[0].to_bits(), expected[0].to_bits());
                    assert_eq!(actual.len(), 1);
                }
                Err(e) => assert_eq!(out.row(i).unwrap().unwrap_err(), e),
            }
        }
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
    #[test]
    fn search_proven_continues_after_cheaper_unproven_candidate() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let rules = RULES.replace("difference cost 1", "difference cost 3");
        let s = Synthesis::parse(&format!("{SLOTS}slot approx Angle\n{rules}rule cheap Error target approx -> difference cost 1\n"), &algebra, &[&profile]).unwrap();
        let p = Policy::parse(&format!("{POLICY}resource cheap work 0 scratch 2\n"), &s).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let inputs = [id("target"), id("position"), id("gain"), id("approx")];
        let goals = [id("negative")];
        let context = [algebra.id("Ready").unwrap()];
        let request = PolicyRequest {
            search: Request {
                available: &inputs,
                goals: &goals,
                context: &context,
                budget: 10000,
                max_states: 100,
            },
            samples: &[&[1.0, 0.5, 2.0, 0.5]],
        };
        let domain = [
            interval(1.0, 1.0),
            interval(0.5, 1.0),
            interval(2.0, 2.0),
            interval(-1.0, 1.0),
        ];
        let options = CompileOptions {
            domain: &domain,
            weights: Weights {
                operations: 10,
                checks: 1,
                scratch_slots: 1,
            },
            proof_mode: ProofMode::RequireProven,
        };
        assert_eq!(
            compile(&p, request, options).unwrap().status,
            CompileStatus::SelectedPlanUnproven
        );
        let result = compile(
            &p,
            request,
            CompileOptions {
                proof_mode: ProofMode::SearchProven,
                ..options
            },
        )
        .unwrap();
        assert_eq!(result.status, CompileStatus::Compiled);
        assert!(result.proof_rejections.unwrap().predicate > 0);
        let compiled = result.compiled.unwrap();
        assert!(compiled.certificate().all_proven());
        assert_eq!(compiled.selected_policy().plan().cost(), 6);
        let mut wide = domain;
        wide[2] = interval(2.0, f64::MAX);
        let result = compile(
            &p,
            request,
            CompileOptions {
                domain: &wide,
                proof_mode: ProofMode::SearchProven,
                ..options
            },
        )
        .unwrap();
        assert_eq!(result.status, CompileStatus::NoCertifiedPlan);
        assert!(result.compiled.is_none());
    }

    #[test]
    fn joint_ranking_prefers_smaller_core_and_withholds_partial_winner() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s = Synthesis::parse(
            &format!("{SLOTS}{RULES}rule direct Spring gain target -> spring cost 8\n"),
            &algebra,
            &[&profile],
        )
        .unwrap();
        let p = Policy::parse(
            &format!(
                "{}resource direct work 2 scratch 8\nrange spring -2 2",
                POLICY.split("range spring").next().unwrap()
            ),
            &s,
        )
        .unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let inputs = [id("target"), id("position"), id("gain")];
        let goals = [id("spring")];
        let context = [algebra.id("Ready").unwrap()];
        let search = Request {
            available: &inputs,
            goals: &goals,
            context: &context,
            budget: 10000,
            max_states: 100,
        };
        let request = PolicyRequest {
            search,
            samples: &[],
        };
        let domain = [interval(-1.0, 1.0), interval(0.0, 0.0), interval(1.0, 2.0)];
        let weights = Weights {
            operations: 10,
            checks: 1,
            scratch_slots: 1,
        };
        let declared = compile(
            &p,
            request,
            CompileOptions {
                domain: &domain,
                weights,
                proof_mode: ProofMode::SearchProven,
            },
        )
        .unwrap()
        .compiled
        .unwrap();
        assert_eq!(declared.selected_policy().plan().cost(), 3);
        let options = JointOptions {
            domain: &domain,
            weights,
            limits: CoreLimits {
                operations: Some(1),
                ..CoreLimits::default()
            },
        };
        let result = compile_joint(&p, request, options).unwrap();
        assert_eq!(result.status, CompileStatus::Compiled);
        let ranking = result.ranking.unwrap();
        assert!(ranking.certified_goals >= 2 && ranking.rejected_goals >= 1);
        assert_eq!(
            result
                .compiled
                .as_ref()
                .unwrap()
                .selected_policy()
                .plan()
                .cost(),
            8
        );
        let compiled = result.compiled.unwrap();
        assert_eq!(compiled.variants()[0].metrics.operations, 1);
        assert!(compiled.certificate().all_proven());
        assert_eq!(
            compiled.runner().evaluate(&[0.5, 0.0, 2.0]).unwrap().1,
            [1.0]
        );
        let budget = result.search.examined - 1;
        let interrupted = compile_joint(
            &p,
            PolicyRequest {
                search: Request { budget, ..search },
                ..request
            },
            options,
        )
        .unwrap();
        assert_eq!(interrupted.status, CompileStatus::BudgetExceeded);
        assert!(interrupted.ranking.unwrap().certified_goals > 0);
        assert_eq!(interrupted.ranking.unwrap().best_score, None);
        assert!(interrupted.compiled.is_none() && interrupted.search.plan.is_none());
        let impossible = compile_joint(
            &p,
            request,
            JointOptions {
                limits: CoreLimits {
                    operations: Some(0),
                    ..CoreLimits::default()
                },
                ..options
            },
        )
        .unwrap();
        assert_eq!(impossible.status, CompileStatus::NoOptimizedPlan);
        assert!(impossible.ranking.unwrap().certified_goals > 0);
        assert!(impossible.compiled.is_none());
        let again = compile_joint(
            &p,
            request,
            JointOptions {
                limits: CoreLimits::default(),
                ..options
            },
        )
        .unwrap();
        assert_eq!(again.compiled.unwrap().selected_policy().plan().cost(), 8);
        assert_eq!(again.ranking.unwrap().best_score, ranking.best_score);
    }
}
