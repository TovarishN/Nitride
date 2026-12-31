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

use super::{
    BoundaryAnalysis, BoundaryEvidence, CompiledPartition, CompiledTransitions, DomainSplit,
    Interval, Lowered, PartitionError, PartitionNode, PartitionOptions, TransitionError,
    TransitionOptions, TransitionStatus, certify_transitions,
    partition::{split_axis, validate_partition_request},
    transitions::{check_face, face, face_work, validate_transition_options},
};
use crate::synthesis::Request;
use std::collections::HashMap;

const MAX_CELLS: usize = 128;
const MAX_CANDIDATES: usize = 2048;
const MAX_COMBINATION_WORK: usize = 10_000_000;

#[derive(Clone, Copy, Debug)]
pub struct JointTransitionOptions<'a> {
    pub partition: PartitionOptions<'a>,
    pub transitions: TransitionOptions<'a>,
    /// Maximum cached distinct rectangular cells and total eligible ordered
    /// strategies across them. Exceeding either interrupts optimality.
    pub max_cells: usize,
    pub max_candidates: usize,
    pub combination_work_budget: usize,
    /// Added to the sum of preferred direct-core scores for each split.
    pub split_penalty: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointTransitionError {
    InvalidLimits,
    Transition(TransitionError),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointTransitionStatus {
    Compiled,
    NoCompatiblePlan,
    BudgetExceeded,
    Unconfirmed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointExhaustion {
    RegionalWork,
    CellWork,
    CellStates,
    CellLimit,
    CandidateLimit,
    CombinationWork,
    FinalBoundaryWork,
}
/// Ordered objective: score (including split penalty), declared cost sum,
/// leaf count; exact ties retain deterministic first discovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct JointObjective {
    pub score: u128,
    pub declared_cost: u64,
    pub leaves: usize,
}
#[derive(Clone, Debug)]
pub struct JointCellEvidence {
    pub domain: Vec<Interval>,
    pub status: CompileStatus,
    pub examined: usize,
    pub states: usize,
    pub proof_rejections: ProofRejections,
    pub ranking: Option<RankingStats>,
    /// Number of eligible ordered candidates encountered, possibly partial
    /// when a limit interrupted enumeration.
    pub eligible_candidates: usize,
}
#[derive(Clone, Debug, Default)]
pub struct JointTransitionStats {
    pub regional_work: usize,
    pub combination_work: usize,
    pub cached_candidates: usize,
    pub split_choices: usize,
    pub candidate_choices: usize,
    pub face_checks: usize,
    pub rejected_pairs: usize,
    pub score_pruned: usize,
    pub complete_assignments: usize,
}
/// Cell IDs index JointTransitionResult::cells. Candidate IDs are local
/// enumeration indices in those cells, not final dispatch region IDs.
#[derive(Clone, Debug)]
pub struct JointBoundaryRejection {
    pub a_cell: usize,
    pub a_candidate: usize,
    pub b_cell: usize,
    pub b_candidate: usize,
    pub evidence: BoundaryEvidence,
}
#[derive(Debug)]
pub struct JointTransitionResult {
    pub status: JointTransitionStatus,
    pub exhaustion: Option<JointExhaustion>,
    pub stats: JointTransitionStats,
    pub cells: Vec<JointCellEvidence>,
    pub first_rejection: Option<JointBoundaryRejection>,
    /// Published only after exhaustive (or soundly score-pruned) search
    /// and independent final boundary re-certification.
    pub objective: Option<JointObjective>,
    pub boundary: Option<BoundaryAnalysis>,
    pub compiled: Option<CompiledTransitions>,
}

#[derive(Clone, Copy, Debug)]
struct Choice {
    cell: usize,
    candidate: usize,
}
#[derive(Clone, Copy, Debug)]
enum Decision {
    Leaf,
    Split(DomainSplit),
}
#[derive(Clone)]
struct Pending {
    domain: Vec<Interval>,
    depth: usize,
}
#[derive(Clone)]
struct Partial {
    pending: Vec<Pending>,
    choices: Vec<Choice>,
    decisions: Vec<Decision>,
    score: u128,
    declared_cost: u64,
}
impl Partial {
    fn objective(&self) -> JointObjective {
        JointObjective {
            score: self.score,
            declared_cost: self.declared_cost,
            leaves: self.choices.len(),
        }
    }
}
enum Stop {
    Exhausted(JointExhaustion),
    Error(JointTransitionError),
}
struct Search<'a, 'b, 'c, 'd> {
    policy: &'a Policy<'b, 'c>,
    request: Request<'d>,
    options: JointTransitionOptions<'d>,
    cell_index: HashMap<Vec<(u64, u64)>, usize>,
    cells: Vec<JointCellEvidence>,
    candidates: Vec<Vec<RegionalCandidate>>,
    best: Option<Partial>,
    stats: JointTransitionStats,
    first_rejection: Option<JointBoundaryRejection>,
}
impl Search<'_, '_, '_, '_> {
    fn spend(&mut self, units: usize) -> Result<(), Stop> {
        if self.stats.combination_work + units > self.options.combination_work_budget {
            return Err(Stop::Exhausted(JointExhaustion::CombinationWork));
        }
        self.stats.combination_work += units;
        Ok(())
    }
    fn cell(&mut self, domain: &[Interval]) -> Result<usize, Stop> {
        let key: Vec<_> = domain
            .iter()
            .map(|i| (i.min().to_bits(), i.max().to_bits()))
            .collect();
        if let Some(&id) = self.cell_index.get(&key) {
            return Ok(id);
        }
        if self.cells.len() == self.options.max_cells {
            return Err(Stop::Exhausted(JointExhaustion::CellLimit));
        }
        let remaining = self.options.partition.work_budget - self.stats.regional_work;
        if remaining <= 1 {
            return Err(Stop::Exhausted(JointExhaustion::RegionalWork));
        }
        self.stats.regional_work += 1;
        let budget = (remaining - 1).min(self.request.budget);
        let collection = collect_region(
            self.policy,
            PolicyRequest {
                search: Request {
                    budget,
                    ..self.request
                },
                samples: &[],
            },
            JointOptions {
                domain,
                weights: self.options.partition.weights,
                limits: self.options.partition.limits,
            },
            self.options.max_candidates - self.stats.cached_candidates,
        )
        .map_err(|e| {
            Stop::Error(JointTransitionError::Transition(
                TransitionError::Partition(PartitionError::Compile(e)),
            ))
        })?;
        self.stats.regional_work += collection.examined;
        let id = self.cells.len();
        let eligible_candidates = collection
            .ranking
            .map_or(0, |r| r.certified_goals - r.rejected_goals);
        self.cells.push(JointCellEvidence {
            domain: domain.to_vec(),
            status: collection.status,
            examined: collection.examined,
            states: collection.states,
            proof_rejections: collection.proof_rejections,
            ranking: collection.ranking,
            eligible_candidates,
        });
        if let Some(limit) = collection.exhaustion {
            return Err(Stop::Exhausted(match limit {
                SearchLimit::States => JointExhaustion::CellStates,
                SearchLimit::Work
                    if self.stats.regional_work == self.options.partition.work_budget =>
                {
                    JointExhaustion::RegionalWork
                }
                SearchLimit::Work => JointExhaustion::CellWork,
            }));
        }
        if collection.overflow {
            return Err(Stop::Exhausted(JointExhaustion::CandidateLimit));
        }
        self.stats.cached_candidates += collection.candidates.len();
        self.candidates.push(collection.candidates);
        self.cell_index.insert(key, id);
        Ok(id)
    }
    fn compatible(&mut self, a: Choice, b: Choice) -> Result<bool, Stop> {
        let limits = self.options.transitions.boundary_limits;
        if limits.is_empty() {
            return Ok(true);
        }
        self.spend(1 + self.request.available.len())?;
        let Some(face) = face(
            a.cell,
            b.cell,
            &self.cells[a.cell].domain,
            &self.cells[b.cell].domain,
        ) else {
            return Ok(true);
        };
        let lower = if face.lower_region == a.cell { a } else { b };
        let upper = if face.upper_region == a.cell { a } else { b };
        let lowered = Lowered::new(
            self.candidates[lower.cell][lower.candidate]
                .compiled
                .as_ref()
                .unwrap()
                .selected_policy(),
        );
        let uppered = Lowered::new(
            self.candidates[upper.cell][upper.candidate]
                .compiled
                .as_ref()
                .unwrap()
                .selected_policy(),
        );
        self.spend(face_work(&lowered, &uppered, limits))?;
        self.stats.face_checks += 1;
        let evidence = check_face(face, &lowered, &uppered, self.request.goals, limits);
        if evidence.outputs.iter().any(|e| !e.proven) {
            self.stats.rejected_pairs += 1;
            if self.first_rejection.is_none() {
                self.first_rejection = Some(JointBoundaryRejection {
                    a_cell: a.cell,
                    a_candidate: a.candidate,
                    b_cell: b.cell,
                    b_candidate: b.candidate,
                    evidence,
                });
            }
            return Ok(false);
        }
        Ok(true)
    }
    fn visit(&mut self, mut partial: Partial) -> Result<(), Stop> {
        self.spend(1)?;
        // Future leaf weights, declared costs and split penalties are all
        // nonnegative. Prune only strictly worse partial scores.
        if self
            .best
            .as_ref()
            .is_some_and(|best| partial.score > best.score)
        {
            self.stats.score_pruned += 1;
            return Ok(());
        }
        let Some(next) = partial.pending.pop() else {
            self.stats.complete_assignments += 1;
            if self
                .best
                .as_ref()
                .is_none_or(|best| partial.objective() < best.objective())
            {
                self.best = Some(partial);
            }
            return Ok(());
        };
        let cell = self.cell(&next.domain)?;
        for candidate in 0..self.candidates[cell].len() {
            self.spend(1)?;
            self.stats.candidate_choices += 1;
            let c = &self.candidates[cell][candidate];
            let score = partial.score + u128::from(c.score);
            let cost = partial.declared_cost + c.cost;
            if self.best.as_ref().is_some_and(|best| score > best.score) {
                self.stats.score_pruned += 1;
                continue;
            }
            let choice = Choice { cell, candidate };
            let mut compatible = true;
            for &prior in &partial.choices {
                if !self.compatible(prior, choice)? {
                    compatible = false;
                    break;
                }
            }
            if compatible {
                let mut branch = partial.clone();
                branch.score = score;
                branch.declared_cost = cost;
                branch.choices.push(choice);
                branch.decisions.push(Decision::Leaf);
                self.visit(branch)?;
            }
        }
        // Every allowed axis is considered in caller order, even after a
        // successful terminal strategy; depth/leaf bounds define the space.
        if next.depth < self.options.partition.max_depth
            && partial.choices.len() + partial.pending.len() + 1 < self.options.partition.max_leaves
        {
            for &axis in self.options.partition.axes {
                self.spend(1)?;
                let Some((split, left, right)) = split_axis(&next.domain, axis) else {
                    continue;
                };
                self.stats.split_choices += 1;
                let mut branch = partial.clone();
                branch.score += u128::from(self.options.split_penalty);
                branch.decisions.push(Decision::Split(split));
                branch.pending.push(Pending {
                    domain: right,
                    depth: next.depth + 1,
                });
                branch.pending.push(Pending {
                    domain: left,
                    depth: next.depth + 1,
                });
                self.visit(branch)?;
            }
        }
        Ok(())
    }
}
fn tree(decisions: &mut impl Iterator<Item = Decision>, region: &mut usize) -> PartitionNode {
    match decisions.next().expect("complete preorder") {
        Decision::Leaf => {
            let id = *region;
            *region += 1;
            PartitionNode::Leaf { region: id }
        }
        Decision::Split(split) => PartitionNode::Split {
            split,
            left: Box::new(tree(decisions, region)),
            right: Box::new(tree(decisions, region)),
        },
    }
}

/// Exhaustively enumerate allowed binary64 midpoint trees up to the supplied
/// depth/leaf bounds and eligible ordered regional strategies. Check each
/// new leaf against already selected adjacent leaves. A complete optimum is
/// published only if every non-pruned search branch finishes.
pub fn compile_joint_transitions(
    policy: &Policy<'_, '_>,
    request: Request<'_>,
    options: JointTransitionOptions<'_>,
) -> Result<JointTransitionResult, JointTransitionError> {
    if !(1..=MAX_CELLS).contains(&options.max_cells)
        || !(1..=MAX_CANDIDATES).contains(&options.max_candidates)
        || !(1..=MAX_COMBINATION_WORK).contains(&options.combination_work_budget)
    {
        return Err(JointTransitionError::InvalidLimits);
    }
    validate_partition_request(policy, request, options.partition)
        .map_err(|e| JointTransitionError::Transition(TransitionError::Partition(e)))?;
    validate_transition_options(request.goals.len(), options.transitions)
        .map_err(JointTransitionError::Transition)?;
    let mut search = Search {
        policy,
        request,
        options,
        cell_index: HashMap::new(),
        cells: vec![],
        candidates: vec![],
        best: None,
        stats: JointTransitionStats::default(),
        first_rejection: None,
    };
    let outcome = search.visit(Partial {
        pending: vec![Pending {
            domain: options.partition.domain.to_vec(),
            depth: 0,
        }],
        choices: vec![],
        decisions: vec![],
        score: 0,
        declared_cost: 0,
    });
    let mut result = JointTransitionResult {
        status: JointTransitionStatus::NoCompatiblePlan,
        exhaustion: None,
        stats: search.stats,
        cells: search.cells,
        first_rejection: search.first_rejection,
        objective: None,
        boundary: None,
        compiled: None,
    };
    match outcome {
        Err(Stop::Error(e)) => return Err(e),
        Err(Stop::Exhausted(reason)) => {
            result.status = JointTransitionStatus::BudgetExceeded;
            result.exhaustion = Some(reason);
            return Ok(result);
        }
        Ok(()) => {}
    }
    let Some(best) = search.best else {
        return Ok(result);
    };
    let objective = best.objective();
    let mut decisions = best.decisions.into_iter();
    let root = tree(&mut decisions, &mut 0);
    debug_assert!(decisions.next().is_none());
    let regions = best
        .choices
        .iter()
        .map(|c| {
            search.candidates[c.cell][c.candidate]
                .compiled
                .take()
                .expect("distinct chosen boxes")
        })
        .collect();
    let partition = CompiledPartition::from_regions(
        options.partition.domain.to_vec(),
        request.available.to_vec(),
        request.goals.len(),
        root,
        regions,
    );
    let certified = certify_transitions(partition, options.transitions)
        .map_err(JointTransitionError::Transition)?;
    result.boundary = Some(certified.analysis);
    match certified.status {
        TransitionStatus::Compiled => {
            result.status = JointTransitionStatus::Compiled;
            result.objective = Some(objective);
            result.compiled = certified.compiled;
        }
        TransitionStatus::BoundaryBudgetExceeded => {
            result.status = JointTransitionStatus::BudgetExceeded;
            result.exhaustion = Some(JointExhaustion::FinalBoundaryWork);
        }
        _ => result.status = JointTransitionStatus::Unconfirmed,
    }
    Ok(result)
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
    fn joint_search_rescues_local_winner_and_explores_alternate_axes() {
        use super::super::{OutputLimit, compile_transitioned};
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}slot extra Angle\nslot middle Angle\nslot high Angle\nrule forward Error target position -> difference cost 1\nrule shift Error target middle -> difference cost 1\nrule reflect Error high target -> difference cost 3"),&algebra,&[&profile]).unwrap();
        let policy_source = "policy 1\nbudget work 1 scratch 8 steps 1\nresource forward work 1 scratch 8\nresource shift work 1 scratch 8\nresource reflect work 1 scratch 8\n";
        let policy = Policy::parse(&format!("{policy_source}range difference 0 1"), &s).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let request = Request {
            available: &[
                id("target"),
                id("extra"),
                id("position"),
                id("middle"),
                id("high"),
            ],
            goals: &[id("difference")],
            context: &[],
            budget: 10_000,
            max_states: 100,
        };
        let domain = [
            interval(0.0, 2.0),
            interval(-1.0, 1.0),
            interval(0.0, 0.0),
            interval(1.0, 1.0),
            interval(2.0, 2.0),
        ];
        let partition = PartitionOptions {
            domain: &domain,
            axes: &[1, 0],
            weights: Weights {
                operations: 10,
                checks: 1,
                scratch_slots: 1,
            },
            limits: CoreLimits::default(),
            max_depth: 1,
            max_leaves: 2,
            work_budget: 30_000,
        };
        let transitions = TransitionOptions {
            boundary_limits: &[OutputLimit {
                output: 0,
                max_delta: 1e-12,
            }],
            step_limits: &[],
            adjacent_only: true,
            min_dwell: 0,
            boundary_work_budget: 1000,
        };
        let options = JointTransitionOptions {
            partition,
            transitions,
            max_cells: 16,
            max_candidates: 64,
            combination_work_budget: 10_000,
            split_penalty: 5,
        };
        let greedy = compile_transitioned(&policy, request, partition, transitions).unwrap();
        assert_eq!(greedy.status, TransitionStatus::PartitionFailed);
        let local = compile_transitioned(
            &policy,
            request,
            PartitionOptions {
                axes: &[0],
                ..partition
            },
            transitions,
        )
        .unwrap();
        assert_eq!(local.status, TransitionStatus::BoundaryUnproven);
        let result = compile_joint_transitions(&policy, request, options).unwrap();
        assert_eq!(result.status, JointTransitionStatus::Compiled);
        assert!(result.first_rejection.is_some());
        assert_eq!(result.stats.split_choices, 2);
        let objective = result.objective.unwrap();
        assert_eq!(objective.declared_cost, 4);
        assert_eq!(objective.leaves, 2);
        let plan = result.compiled.unwrap();
        assert!(
            matches!(plan.partition().tree(),PartitionNode::Split {split,..} if split.axis==0 && split.threshold==1.0)
        );
        assert_eq!(
            plan.partition().regions()[0]
                .selected_policy()
                .plan()
                .cost(),
            1
        );
        assert_eq!(
            plan.partition().regions()[1]
                .selected_policy()
                .plan()
                .cost(),
            3
        );
        let expected_score = plan
            .partition()
            .regions()
            .iter()
            .map(|p| {
                let metrics = p
                    .variants()
                    .into_iter()
                    .find(|v| v.variant == p.preferred())
                    .unwrap()
                    .metrics;
                u128::from(partition.weights.score(metrics))
            })
            .sum::<u128>()
            + 5;
        assert_eq!(objective.score, expected_score);
        let row = |x| [x, 0.0, 0.0, 1.0, 2.0];
        let mut runner = plan.runner();
        assert_eq!(runner.evaluate(&row(1.0)).unwrap().1, [1.0]);
        assert_eq!(
            runner.evaluate(&row(1.0f64.next_up())).unwrap().1,
            [2.0 - 1.0f64.next_up()]
        );
        let repeated = compile_joint_transitions(&policy, request, options).unwrap();
        assert_eq!(repeated.objective, Some(objective));
        assert_eq!(repeated.compiled.unwrap().emit_csharp(), plan.emit_csharp());
        let none = compile_joint_transitions(
            &policy,
            request,
            JointTransitionOptions {
                transitions: TransitionOptions {
                    boundary_limits: &[OutputLimit {
                        output: 0,
                        max_delta: 0.0,
                    }],
                    ..transitions
                },
                ..options
            },
        )
        .unwrap();
        assert_eq!(none.status, JointTransitionStatus::NoCompatiblePlan);
        assert!(none.compiled.is_none() && none.objective.is_none());
        for (options, reason) in [
            (
                JointTransitionOptions {
                    max_cells: 1,
                    ..options
                },
                JointExhaustion::CellLimit,
            ),
            (
                JointTransitionOptions {
                    max_candidates: 1,
                    ..options
                },
                JointExhaustion::CandidateLimit,
            ),
            (
                JointTransitionOptions {
                    partition: PartitionOptions {
                        work_budget: result.stats.regional_work - 1,
                        ..partition
                    },
                    ..options
                },
                JointExhaustion::RegionalWork,
            ),
            (
                JointTransitionOptions {
                    transitions: TransitionOptions {
                        boundary_work_budget: 1,
                        ..transitions
                    },
                    ..options
                },
                JointExhaustion::FinalBoundaryWork,
            ),
        ] {
            let failed = compile_joint_transitions(&policy, request, options).unwrap();
            assert_eq!(failed.exhaustion, Some(reason));
            assert!(failed.compiled.is_none() && failed.objective.is_none());
        }
        let reverse = JointTransitionOptions {
            partition: PartitionOptions {
                axes: &[0, 1],
                ..partition
            },
            ..options
        };
        let full = compile_joint_transitions(&policy, request, reverse).unwrap();
        assert_eq!(full.objective, Some(objective));
        let interrupted = compile_joint_transitions(
            &policy,
            request,
            JointTransitionOptions {
                combination_work_budget: full.stats.combination_work - 1,
                ..reverse
            },
        )
        .unwrap();
        assert_eq!(
            interrupted.exhaustion,
            Some(JointExhaustion::CombinationWork)
        );
        assert!(interrupted.stats.complete_assignments > 0);
        assert!(interrupted.compiled.is_none() && interrupted.objective.is_none());
        for (request, reason) in [
            (
                Request {
                    budget: 1,
                    ..request
                },
                JointExhaustion::CellWork,
            ),
            (
                Request {
                    max_states: 1,
                    ..request
                },
                JointExhaustion::CellStates,
            ),
        ] {
            let failed = compile_joint_transitions(&policy, request, options).unwrap();
            assert_eq!(failed.exhaustion, Some(reason));
        }
        // Successful root is still considered alongside all allowed splits.
        let relaxed = Policy::parse(&format!("{policy_source}range difference -2 2"), &s).unwrap();
        let root = compile_joint_transitions(&relaxed, request, options).unwrap();
        assert_eq!(root.objective.unwrap().leaves, 1);
        assert!(root.stats.split_choices > 0);
    }
    #[test]
    fn successful_root_can_be_refined_into_a_lower_global_objective() {
        use super::super::{OutputLimit, compile_transitioned};
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}slot high Angle\nslot pA Angle\nslot pB Angle\nrule forward Error target position -> difference cost 1\nrule reflect Error high target -> difference cost 1\nrule slow-a Error target position -> pA cost 1\nrule slow-b Error pA target -> pB cost 1\nrule slow-c Error pB position -> difference cost 1"),&algebra,&[&profile]).unwrap();
        let policy=Policy::parse("policy 1\nbudget work 3 scratch 24 steps 3\nresource forward work 1 scratch 8\nresource reflect work 1 scratch 8\nresource slow-a work 1 scratch 8\nresource slow-b work 1 scratch 8\nresource slow-c work 1 scratch 8\nrange difference 0 1",&s).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let request = Request {
            available: &[id("target"), id("position"), id("high")],
            goals: &[id("difference")],
            context: &[],
            budget: 10_000,
            max_states: 100,
        };
        let domain = [interval(0.0, 2.0), interval(0.0, 0.0), interval(2.0, 2.0)];
        let partition = PartitionOptions {
            domain: &domain,
            axes: &[0],
            weights: Weights {
                operations: 1,
                checks: 0,
                scratch_slots: 0,
            },
            limits: CoreLimits::default(),
            max_depth: 1,
            max_leaves: 2,
            work_budget: 30_000,
        };
        let transitions = TransitionOptions {
            boundary_limits: &[OutputLimit {
                output: 0,
                max_delta: 1e-12,
            }],
            step_limits: &[],
            adjacent_only: false,
            min_dwell: 0,
            boundary_work_budget: 1000,
        };
        let greedy = compile_transitioned(&policy, request, partition, transitions)
            .unwrap()
            .compiled
            .unwrap();
        assert_eq!(greedy.partition().regions().len(), 1);
        let options = JointTransitionOptions {
            partition,
            transitions,
            max_cells: 8,
            max_candidates: 256,
            combination_work_budget: 30_000,
            split_penalty: 0,
        };
        let joint = compile_joint_transitions(&policy, request, options).unwrap();
        assert_eq!(
            joint.objective,
            Some(JointObjective {
                score: 2,
                declared_cost: 2,
                leaves: 2
            })
        );
        assert_eq!(joint.compiled.unwrap().partition().regions().len(), 2);
        // Increasing split cost makes the certified unsplit root optimal.
        let root = compile_joint_transitions(
            &policy,
            request,
            JointTransitionOptions {
                split_penalty: 2,
                ..options
            },
        )
        .unwrap();
        assert_eq!(
            root.objective,
            Some(JointObjective {
                score: 3,
                declared_cost: 3,
                leaves: 1
            })
        );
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
