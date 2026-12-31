//! Bounded joint search over midpoint partition trees, regional strategies
//! and adjacent-face compatibility. No partial optimum on exhaustion.
use super::{
    CompileError, CompileStatus, CompiledPolicy, JointOptions, assemble_policy, certified_status,
    prepare_certified_candidate, validate_domain,
};
use crate::synthesis::{
    SearchLimit,
    constrained::{Policy, PolicyRequest, ProofRejections, RankingStats},
};

struct RegionalCandidate {
    score: u64,
    cost: u64,
    compiled: Option<CompiledPolicy>,
}
struct RegionalCollection {
    status: CompileStatus,
    examined: usize,
    states: usize,
    exhaustion: Option<SearchLimit>,
    proof_rejections: ProofRejections,
    ranking: Option<RankingStats>,
    overflow: bool,
    candidates: Vec<RegionalCandidate>,
}

/// Retain *all* eligible ordered goal-prefix DAGs, not just the local
/// winner. Each plan keeps its best eligible equivalent core variant.
/// Limits are fail-closed rather than a top-K truncation.
fn collect_region(
    policy: &Policy<'_, '_>,
    request: PolicyRequest<'_>,
    options: JointOptions<'_>,
    capacity: usize,
) -> Result<RegionalCollection, CompileError> {
    validate_domain(request, options.domain)?;
    let mut candidates = Vec::new();
    let mut overflow = false;
    let mut rank = |plan: &crate::synthesis::constrained::PolicyPlan| {
        let p = prepare_certified_candidate(plan, options)?;
        let score = p.score;
        if candidates.len() == capacity {
            overflow = true;
        } else {
            let compiled = assemble_policy(
                plan,
                p.lowered,
                p.optimizer,
                p.certificate,
                p.preferred,
                options.limits,
            );
            candidates.push(RegionalCandidate {
                score,
                cost: plan.plan().cost(),
                compiled: Some(compiled),
            });
        }
        Some(score)
    };
    let result = policy
        .plan_certified_ranked(request, options.domain, &mut rank)
        .map_err(CompileError::Search)?;
    if overflow || result.search.exhaustion.is_some() {
        candidates.clear();
    }
    Ok(RegionalCollection {
        status: certified_status(result.status),
        examined: result.search.examined,
        states: result.search.states,
        exhaustion: result.search.exhaustion,
        proof_rejections: result.proof_rejections,
        ranking: result.ranking,
        overflow,
        candidates,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        relations::Algebra,
        semantic_optimizer::{Interval, Weights},
        semantic_pipeline::{CoreLimits, compile_joint},
        semantic_profile::SemanticProfile,
        synthesis::{
            Request, Synthesis,
            tests::{CATALOG, PROFILE, RELATIONS, SLOTS},
        },
    };
    fn interval(a: f64, b: f64) -> Interval {
        Interval::new(a, b).unwrap()
    }
    #[test]
    fn regional_collection_retains_alternatives_and_fails_closed() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}rule forward Error target position -> difference cost 1\nrule reverse Error position target -> difference cost 2"),&algebra,&[&profile]).unwrap();
        let policy=Policy::parse("policy 1\nbudget work 1 scratch 8 steps 1\nresource forward work 1 scratch 8\nresource reverse work 1 scratch 8\nrange difference -1 1",&s).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let request = PolicyRequest {
            search: Request {
                available: &[id("target"), id("position")],
                goals: &[id("difference")],
                context: &[],
                budget: 10_000,
                max_states: 100,
            },
            samples: &[],
        };
        let domain = [interval(-1.0, 1.0), interval(0.0, 0.0)];
        let options = JointOptions {
            domain: &domain,
            weights: Weights {
                operations: 10,
                checks: 1,
                scratch_slots: 1,
            },
            limits: CoreLimits::default(),
        };
        let result = collect_region(&policy, request, options, 2).unwrap();
        assert_eq!(result.status, CompileStatus::Compiled);
        assert_eq!(result.candidates.len(), 2);
        assert!(
            result.candidates.iter().all(|c| c
                .compiled
                .as_ref()
                .unwrap()
                .certificate()
                .all_proven())
        );
        let min = result
            .candidates
            .iter()
            .map(|c| (c.score, c.cost))
            .min()
            .unwrap();
        let joint = compile_joint(&policy, request, options).unwrap();
        assert_eq!(
            min,
            (
                joint.ranking.unwrap().best_score.unwrap(),
                joint.compiled.unwrap().selected_policy().plan().cost()
            )
        );
        let cap = collect_region(&policy, request, options, 1).unwrap();
        assert!(cap.overflow && cap.candidates.is_empty());
        let interrupted = collect_region(
            &policy,
            PolicyRequest {
                search: Request {
                    budget: result.examined - 1,
                    ..request.search
                },
                ..request
            },
            options,
            2,
        )
        .unwrap();
        assert_eq!(interrupted.status, CompileStatus::BudgetExceeded);
        assert!(interrupted.candidates.is_empty());
    }
}
