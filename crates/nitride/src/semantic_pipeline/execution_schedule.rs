//! Bounded architecture selection for an already certified transition plan.
//! Replay the exact accepted trace with both existing guarded engines,
//! then search mixed per-region schedules under a shared buffer budget.
use super::{
    CompiledPolicy, CompiledTransitions, IncrementalPipelineRunner, ParallelPipelineRunner,
    PartitionRunError, PipelineRunner, RegionSelection, TransitionRunError, TransitionState,
    transitions::next_state,
};
use crate::semantic_optimizer::{
    IntrinsicCosts, IntrinsicCounts, ParallelCost, Variant, parallel_workers_supported,
};

const MAX_ROWS: usize = 16_384;
const MAX_PROFILE_WORK: usize = 10_000_000;
const MAX_SEARCH_WORK: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExecutionMode {
    Sequential,
    Incremental,
    Parallel,
}
#[derive(Clone, Copy, Debug)]
pub struct ScheduleCosts {
    pub intrinsics: IntrinsicCosts,
    /// Per visited operation in the incremental dependency scan, including
    /// cached operations. This is separate from intrinsic evaluation.
    pub scan: u32,
    /// Per supplied input in the incremental change scan.
    pub input_compare: u32,
    /// One-time cost per retained mutable value-buffer byte.
    pub buffer_byte: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct ScheduleOptions {
    pub costs: ScheduleCosts,
    pub max_value_buffer_bytes: usize,
    pub profile_work_budget: usize,
    pub search_work_budget: usize,
}
/// Opt-in native parallel candidate. Worker count includes the caller.
#[derive(Clone, Copy, Debug)]
pub struct ParallelScheduleOptions {
    pub workers: usize,
    pub worker_launch: u32,
    pub barrier: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScheduleEstimate {
    pub evaluated: usize,
    pub reused: usize,
    pub intrinsic_cost: u128,
    pub scan_cost: u128,
    /// Sum of maximum weighted lane costs for the parallel alternative.
    pub parallel_span_cost: Option<u128>,
    pub scheduling_cost: u128,
    pub value_buffer_bytes: usize,
    pub score: u128,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionScheduleEvidence {
    pub visits: usize,
    pub sequential: ScheduleEstimate,
    pub incremental: ScheduleEstimate,
    pub parallel: Option<ScheduleEstimate>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleError {
    InvalidOptions,
    TraceRejected {
        row: usize,
        error: TransitionRunError,
    },
    TraceMismatch {
        row: usize,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleStatus {
    Compiled,
    NoFeasibleSchedule,
    ProfileBudgetExceeded,
    SearchBudgetExceeded,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScheduleObjective {
    pub score: u128,
    pub value_buffer_bytes: usize,
}
pub struct ScheduleReport<'a> {
    pub status: ScheduleStatus,
    pub profile_work: usize,
    pub search_work: usize,
    /// Complete only after both replays finish; otherwise empty.
    pub regions: Vec<RegionScheduleEvidence>,
    pub selected: Option<SynthesizedSchedule<'a>>,
}
/// Borrow the original certified plan; no new arithmetic strategy is created.
pub struct SynthesizedSchedule<'a> {
    compiled: &'a CompiledTransitions,
    modes: Vec<ExecutionMode>,
    objective: ScheduleObjective,
    parallel_workers: Option<usize>,
}
impl SynthesizedSchedule<'_> {
    pub fn modes(&self) -> &[ExecutionMode] {
        &self.modes
    }
    pub fn objective(&self) -> ScheduleObjective {
        self.objective
    }
    pub fn runner(&self) -> ScheduledTransitionRunner<'_> {
        ScheduledTransitionRunner {
            compiled: self.compiled,
            regions: self
                .compiled
                .partition()
                .regions()
                .iter()
                .zip(&self.modes)
                .map(|(p, mode)| match mode {
                    ExecutionMode::Sequential => RegionRunner::Sequential(p.runner()),
                    ExecutionMode::Incremental => {
                        RegionRunner::Incremental(Box::new(p.incremental_runner()))
                    }
                    ExecutionMode::Parallel => RegionRunner::Parallel(Box::new(
                        p.parallel_runner(self.parallel_workers.expect("parallel selected"))
                            .expect("validated workers"),
                    )),
                })
                .collect(),
            state: None,
            last: vec![0.0; self.compiled.partition().output_count()],
        }
    }
}
enum RegionRunner<'a> {
    Sequential(PipelineRunner<'a>),
    Incremental(Box<IncrementalPipelineRunner<'a>>),
    Parallel(Box<ParallelPipelineRunner<'a>>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduledStep {
    pub mode: ExecutionMode,
    pub evaluated: usize,
    pub reused: usize,
}
pub struct ScheduledTransitionRunner<'a> {
    compiled: &'a CompiledTransitions,
    regions: Vec<RegionRunner<'a>>,
    state: Option<TransitionState>,
    last: Vec<f64>,
}
impl ScheduledTransitionRunner<'_> {
    pub fn state(&self) -> Option<TransitionState> {
        self.state
    }
    pub fn last_output(&self) -> Option<&[f64]> {
        self.state.map(|_| self.last.as_slice())
    }
    pub fn reset(&mut self) {
        self.state = None;
        for runner in &mut self.regions {
            if let RegionRunner::Incremental(r) = runner {
                r.reset();
            }
        }
    }
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<(RegionSelection, ScheduledStep, &[f64]), TransitionRunError> {
        let region = self
            .compiled
            .partition()
            .select_region(input)
            .map_err(TransitionRunError::Partition)?;
        let runner = &mut self.regions[region];
        let (variant, out) = match runner {
            RegionRunner::Sequential(r) => r.evaluate(input),
            RegionRunner::Incremental(r) => r.prepare(input),
            RegionRunner::Parallel(r) => r.evaluate(input),
        }
        .map_err(|error| {
            TransitionRunError::Partition(PartitionRunError::Region { region, error })
        })?;
        let selection = RegionSelection { region, variant };
        let next = next_state(self.compiled, self.state, &self.last, selection, out)?;
        self.last.copy_from_slice(out);
        let step = match runner {
            RegionRunner::Sequential(_) => ScheduledStep {
                mode: ExecutionMode::Sequential,
                evaluated: candidate(self.compiled, selection).metrics().operations,
                reused: 0,
            },
            RegionRunner::Parallel(_) => ScheduledStep {
                mode: ExecutionMode::Parallel,
                evaluated: candidate(self.compiled, selection).metrics().operations,
                reused: 0,
            },
            RegionRunner::Incremental(r) => {
                let (stats, _) = r.commit(variant, input);
                ScheduledStep {
                    mode: ExecutionMode::Incremental,
                    evaluated: stats.evaluated,
                    reused: stats.reused,
                }
            }
        };
        self.state = Some(next);
        Ok((selection, step, &self.last))
    }
}
fn candidate(
    plan: &CompiledTransitions,
    selection: RegionSelection,
) -> &crate::semantic_optimizer::Candidate {
    plan.partition().regions()[selection.region]
        .optimizer
        .candidate(selection.variant)
        .expect("selected candidate")
}
/// Mutable numeric/flag buffer payload only. The runner also retains graph
/// metadata, Vec headers, allocator overhead and control state, unpriced here.
pub(super) fn buffer_bytes(p: &CompiledPolicy, mode: ExecutionMode) -> usize {
    let variants = [Variant::General, p.preferred()];
    let count = if p.preferred() == Variant::General {
        1
    } else {
        2
    };
    variants[..count]
        .iter()
        .map(|&v| {
            let c = p.optimizer.candidate(v).expect("admitted");
            let n = c.operations().len();
            let inputs = p.policy.plan().inputs().len();
            let outputs = c.outputs().len();
            match mode {
                ExecutionMode::Sequential => 8 * (c.metrics().scratch_slots + outputs),
                ExecutionMode::Incremental => 8 * (inputs + 2 * n + 2 * outputs) + inputs + n,
                ExecutionMode::Parallel => unreachable!("parallel payload from layer model"),
            }
        })
        .sum()
}
fn regular_counts(c: &crate::semantic_optimizer::Candidate) -> IntrinsicCounts {
    let mut counts = IntrinsicCounts::default();
    for op in c.operations() {
        counts.record(op.intrinsic);
    }
    counts
}
impl CompiledTransitions {
    /// Find a globally minimum modeled score among sequential/incremental
    /// modes per existing region, subject to a shared buffer payload cap.
    /// The trace must be nonempty and accepted by the original guards.
    pub fn synthesize_schedule(
        &self,
        trace: &[&[f64]],
        options: ScheduleOptions,
    ) -> Result<ScheduleReport<'_>, ScheduleError> {
        self.synthesize_schedule_impl(trace, options, None)
    }

    /// Opt in to a third, native parallel mode with explicit worker and
    /// synchronization prices. Existing two-mode API remains unchanged.
    pub fn synthesize_parallel_schedule(
        &self,
        trace: &[&[f64]],
        options: ScheduleOptions,
        parallel: ParallelScheduleOptions,
    ) -> Result<ScheduleReport<'_>, ScheduleError> {
        self.synthesize_schedule_impl(trace, options, Some(parallel))
    }
    fn synthesize_schedule_impl(
        &self,
        trace: &[&[f64]],
        options: ScheduleOptions,
        parallel: Option<ParallelScheduleOptions>,
    ) -> Result<ScheduleReport<'_>, ScheduleError> {
        if parallel.is_some_and(|p| !parallel_workers_supported(p.workers))
            || trace.is_empty()
            || trace.len() > MAX_ROWS
            || !(1..=MAX_PROFILE_WORK).contains(&options.profile_work_budget)
            || !(1..=MAX_SEARCH_WORK).contains(&options.search_work_budget)
        {
            return Err(ScheduleError::InvalidOptions);
        }
        let regions = self.partition().regions();
        let mut report = ScheduleReport {
            status: ScheduleStatus::ProfileBudgetExceeded,
            profile_work: 0,
            search_work: 0,
            regions: vec![],
            selected: None,
        };
        let mut evidence: Vec<_> = regions
            .iter()
            .map(|p| RegionScheduleEvidence {
                visits: 0,
                sequential: ScheduleEstimate {
                    value_buffer_bytes: buffer_bytes(p, ExecutionMode::Sequential),
                    ..Default::default()
                },
                incremental: ScheduleEstimate {
                    value_buffer_bytes: buffer_bytes(p, ExecutionMode::Incremental),
                    ..Default::default()
                },
                parallel: None,
            })
            .collect();
        // Cache ordinary intrinsic counts once per active candidate.
        // Precharge candidate enumeration and then a bounded replay unit
        // per row; these are abstract work units, not timing guarantees.
        let mut counts = Vec::with_capacity(regions.len());
        let mut max_core = 0;
        let mut parallel_models: Vec<(ParallelCost, ParallelCost)> = Vec::new();
        for (region, p) in regions.iter().enumerate() {
            let g = p.optimizer.candidate(Variant::General).unwrap();
            let c = p.optimizer.candidate(p.preferred()).unwrap();
            let work = 1
                + g.operations().len()
                + if p.preferred() == Variant::General {
                    0
                } else {
                    c.operations().len()
                };
            let work = if parallel.is_some() { 2 * work } else { work };
            if report.profile_work + work > options.profile_work_budget {
                return Ok(report);
            }
            report.profile_work += work;
            let general = regular_counts(g);
            let preferred = if p.preferred() == Variant::General {
                general
            } else {
                regular_counts(c)
            };
            max_core = max_core.max(general.total()).max(preferred.total());
            counts.push((general, preferred));
            if let Some(popts) = parallel {
                let general = g
                    .execution_plan()
                    .parallel_cost(popts.workers, options.costs.intrinsics)
                    .unwrap();
                let preferred = if p.preferred() == Variant::General {
                    general
                } else {
                    c.execution_plan()
                        .parallel_cost(popts.workers, options.costs.intrinsics)
                        .unwrap()
                };
                evidence[region].parallel = Some(ScheduleEstimate {
                    value_buffer_bytes: general.value_buffer_bytes
                        + if p.preferred() == Variant::General {
                            0
                        } else {
                            preferred.value_buffer_bytes
                        },
                    parallel_span_cost: Some(0),
                    ..Default::default()
                });
                parallel_models.push((general, preferred));
            }
        }
        let parallel_plan = parallel.map(|p| SynthesizedSchedule {
            compiled: self,
            modes: vec![ExecutionMode::Parallel; regions.len()],
            objective: ScheduleObjective {
                score: 0,
                value_buffer_bytes: 0,
            },
            parallel_workers: Some(p.workers),
        });
        let mut parallel_runner = parallel_plan.as_ref().map(SynthesizedSchedule::runner);
        let mut ordinary = self.runner();
        let mut incremental = self.incremental_runner();
        let inputs = regions[0].policy.plan().inputs().len();
        let engines = if parallel.is_some() { 3 } else { 2 };
        let per_row = 1 + engines * max_core + engines * inputs;
        for (row, input) in trace.iter().enumerate() {
            if report.profile_work + per_row > options.profile_work_budget {
                return Ok(report);
            }
            report.profile_work += per_row;
            let (selected, out) = ordinary
                .evaluate(input)
                .map_err(|error| ScheduleError::TraceRejected { row, error })?;
            let (other, stats, inc_out) = incremental
                .evaluate(input)
                .map_err(|_| ScheduleError::TraceMismatch { row })?;
            if selected != other
                || out.len() != inc_out.len()
                || !out
                    .iter()
                    .zip(inc_out)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
                || stats.evaluated + stats.reused != candidate(self, selected).operations().len()
                || stats.evaluated != stats.intrinsics.total()
            {
                return Err(ScheduleError::TraceMismatch { row });
            }
            let e = &mut evidence[selected.region];
            if let (Some(r), Some(popts), Some(estimate)) =
                (&mut parallel_runner, parallel, &mut e.parallel)
            {
                let (choice, step, p_out) = r
                    .evaluate(input)
                    .map_err(|_| ScheduleError::TraceMismatch { row })?;
                if choice != selected
                    || step.evaluated != candidate(self, selected).operations().len()
                    || p_out.len() != out.len()
                    || !p_out
                        .iter()
                        .zip(out)
                        .all(|(a, b)| a.to_bits() == b.to_bits())
                {
                    return Err(ScheduleError::TraceMismatch { row });
                }
                // Compare state after the ordinary output borrow ends.
                let (g, p) = parallel_models[selected.region];
                let model = if selected.variant == Variant::General {
                    g
                } else {
                    p
                };
                estimate.evaluated += step.evaluated;
                estimate.intrinsic_cost += model.intrinsic_work;
                *estimate.parallel_span_cost.as_mut().unwrap() += model.span;
                estimate.scheduling_cost += model.worker_launches as u128
                    * u128::from(popts.worker_launch)
                    + model.barriers as u128 * u128::from(popts.barrier);
                if r.state() != ordinary.state() {
                    return Err(ScheduleError::TraceMismatch { row });
                }
            }
            if ordinary.state() != incremental.state() {
                return Err(ScheduleError::TraceMismatch { row });
            }
            e.visits += 1;
            let (general, preferred) = counts[selected.region];
            let regular = if selected.variant == Variant::General {
                general
            } else {
                preferred
            };
            e.sequential.evaluated += regular.total();
            e.sequential.intrinsic_cost += regular.cost(options.costs.intrinsics);
            e.incremental.evaluated += stats.evaluated;
            e.incremental.reused += stats.reused;
            e.incremental.intrinsic_cost += stats.intrinsics.cost(options.costs.intrinsics);
            e.incremental.scan_cost += regular.total() as u128 * u128::from(options.costs.scan)
                + input.len() as u128 * u128::from(options.costs.input_compare);
        }
        for region in &mut evidence {
            for e in [&mut region.sequential, &mut region.incremental]
                .into_iter()
                .chain(region.parallel.iter_mut())
            {
                e.score = e.parallel_span_cost.unwrap_or(e.intrinsic_cost)
                    + e.scan_cost
                    + e.scheduling_cost
                    + e.value_buffer_bytes as u128 * u128::from(options.costs.buffer_byte);
            }
        }
        let shared_bytes = 8 * self.partition().output_count();
        let base = ScheduleObjective {
            score: shared_bytes as u128 * u128::from(options.costs.buffer_byte),
            value_buffer_bytes: shared_bytes,
        };
        let mut search = Search::new(&evidence, options);
        let completed = search.visit(0, base, &mut vec![]);
        report.search_work = search.work;
        report.status = if !completed {
            ScheduleStatus::SearchBudgetExceeded
        } else if let Some((objective, modes)) = search.best {
            report.selected = Some(SynthesizedSchedule {
                compiled: self,
                modes,
                objective,
                parallel_workers: parallel.map(|p| p.workers),
            });
            ScheduleStatus::Compiled
        } else {
            ScheduleStatus::NoFeasibleSchedule
        };
        report.regions = evidence;
        Ok(report)
    }
}
fn alternatives(
    r: RegionScheduleEvidence,
) -> impl Iterator<Item = (ExecutionMode, ScheduleEstimate)> {
    [
        Some((ExecutionMode::Sequential, r.sequential)),
        Some((ExecutionMode::Incremental, r.incremental)),
        r.parallel.map(|e| (ExecutionMode::Parallel, e)),
    ]
    .into_iter()
    .flatten()
}
struct Search<'a> {
    regions: &'a [RegionScheduleEvidence],
    options: ScheduleOptions,
    suffix_score: Vec<u128>,
    suffix_bytes: Vec<usize>,
    work: usize,
    best: Option<(ScheduleObjective, Vec<ExecutionMode>)>,
}
impl<'a> Search<'a> {
    fn new(regions: &'a [RegionScheduleEvidence], options: ScheduleOptions) -> Self {
        let mut suffix_score = vec![0; regions.len() + 1];
        let mut suffix_bytes = vec![0; regions.len() + 1];
        for i in (0..regions.len()).rev() {
            let r = regions[i];
            suffix_score[i] =
                suffix_score[i + 1] + alternatives(r).map(|(_, e)| e.score).min().unwrap();
            suffix_bytes[i] = suffix_bytes[i + 1]
                + alternatives(r)
                    .map(|(_, e)| e.value_buffer_bytes)
                    .min()
                    .unwrap();
        }
        Self {
            regions,
            options,
            suffix_score,
            suffix_bytes,
            work: 0,
            best: None,
        }
    }
    fn visit(
        &mut self,
        i: usize,
        objective: ScheduleObjective,
        modes: &mut Vec<ExecutionMode>,
    ) -> bool {
        if self.work == self.options.search_work_budget {
            return false;
        }
        self.work += 1;
        let bound = ScheduleObjective {
            score: objective.score + self.suffix_score[i],
            value_buffer_bytes: objective.value_buffer_bytes + self.suffix_bytes[i],
        };
        if bound.value_buffer_bytes > self.options.max_value_buffer_bytes
            || self.best.as_ref().is_some_and(|(best, _)| bound >= *best)
        {
            return true;
        }
        if i == self.regions.len() {
            self.best = Some((objective, modes.clone()));
            return true;
        }
        let r = self.regions[i];
        for (mode, estimate) in alternatives(r) {
            modes.push(mode);
            let completed = self.visit(
                i + 1,
                ScheduleObjective {
                    score: objective.score + estimate.score,
                    value_buffer_bytes: objective.value_buffer_bytes + estimate.value_buffer_bytes,
                },
                modes,
            );
            modes.pop();
            if !completed {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn estimate(score: u128, bytes: usize) -> ScheduleEstimate {
        ScheduleEstimate {
            score,
            value_buffer_bytes: bytes,
            ..Default::default()
        }
    }
    fn options(bytes: usize, budget: usize) -> ScheduleOptions {
        ScheduleOptions {
            costs: ScheduleCosts {
                intrinsics: IntrinsicCosts::uniform(1),
                scan: 1,
                input_compare: 1,
                buffer_byte: 0,
            },
            max_value_buffer_bytes: bytes,
            profile_work_budget: 100,
            search_work_budget: budget,
        }
    }

    #[test]
    fn bounded_search_matches_exhaustive_masks_and_beats_greedy() {
        // Region 0 has largest local saving, but choosing regions 1 and 2
        // is better under the shared memory constraint.
        let regions = [
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(10, 9),
                visits: 1,
                parallel: None,
            },
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(14, 5),
                visits: 1,
                parallel: None,
            },
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(14, 5),
                visits: 1,
                parallel: None,
            },
        ];
        for cap in 0..=21 {
            let base = ScheduleObjective {
                score: 0,
                value_buffer_bytes: 0,
            };
            let mut s = Search::new(&regions, options(cap, 100));
            assert!(s.visit(0, base, &mut vec![]));
            let mut expected = None;
            for mask in 0..8 {
                let mut modes = vec![];
                let mut objective = base;
                for (i, r) in regions.iter().enumerate() {
                    let (mode, e) = if mask & (1 << (2 - i)) != 0 {
                        (ExecutionMode::Incremental, r.incremental)
                    } else {
                        (ExecutionMode::Sequential, r.sequential)
                    };
                    modes.push(mode);
                    objective.score += e.score;
                    objective.value_buffer_bytes += e.value_buffer_bytes;
                }
                if objective.value_buffer_bytes <= cap
                    && expected.as_ref().is_none_or(|(best, _)| objective < *best)
                {
                    expected = Some((objective, modes));
                }
            }
            assert_eq!(s.best, expected);
            if cap == 11 {
                assert_eq!(
                    s.best.unwrap().1,
                    [
                        ExecutionMode::Sequential,
                        ExecutionMode::Incremental,
                        ExecutionMode::Incremental
                    ]
                );
            }
        }
        let base = ScheduleObjective {
            score: 0,
            value_buffer_bytes: 0,
        };
        let mut interrupted = Search::new(&regions, options(11, 4));
        assert!(!interrupted.visit(0, base, &mut vec![]));
        assert!(interrupted.best.is_some()); // incumbent must not escape on interruption
    }

    #[test]
    fn three_mode_search_matches_exhaustive_ternary_assignments() {
        let regions = [
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(12, 5),
                parallel: Some(estimate(10, 9)),
                visits: 2,
            },
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(14, 3),
                parallel: Some(estimate(9, 6)),
                visits: 2,
            },
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(14, 3),
                parallel: Some(estimate(14, 2)),
                visits: 2,
            },
        ];
        let base = ScheduleObjective {
            score: 0,
            value_buffer_bytes: 0,
        };
        for cap in 0..=21 {
            let mut s = Search::new(&regions, options(cap, 100));
            assert!(s.visit(0, base, &mut vec![]));
            let mut expected = None;
            for a in alternatives(regions[0]) {
                for b in alternatives(regions[1]) {
                    for c in alternatives(regions[2]) {
                        let modes = vec![a.0, b.0, c.0];
                        let objective = ScheduleObjective {
                            score: a.1.score + b.1.score + c.1.score,
                            value_buffer_bytes: a.1.value_buffer_bytes
                                + b.1.value_buffer_bytes
                                + c.1.value_buffer_bytes,
                        };
                        if objective.value_buffer_bytes <= cap
                            && expected.as_ref().is_none_or(|(best, _)| objective < *best)
                        {
                            expected = Some((objective, modes));
                        }
                    }
                }
            }
            assert_eq!(s.best, expected);
        }
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn parallel_selected_for_independent_certified_operations() {
        use crate::{
            relations::Algebra,
            semantic_optimizer::{Interval, Weights},
            semantic_pipeline::{
                CoreLimits, OutputLimit, PartitionOptions, TransitionOptions, compile_transitioned,
            },
            semantic_profile::SemanticProfile,
            synthesis::{
                Request, Synthesis,
                constrained::Policy,
                tests::{CATALOG, PROFILE, RELATIONS, SLOTS},
            },
        };
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}rule difference Error target position -> difference cost 1\nrule spring-force Spring gain target -> spring cost 1"),&algebra,&[&profile]).unwrap();
        let policy=Policy::parse("policy 1\nbudget work 2 scratch 16 steps 2\nresource difference work 1 scratch 8\nresource spring-force work 1 scratch 8\nrange difference 1 2\nrange spring 1 4",&s).unwrap();
        let id = |n| s.slot_id(n).unwrap();
        let ready = algebra.id("Ready").unwrap();
        let request = Request {
            available: &[id("target"), id("position"), id("gain")],
            goals: &[id("difference"), id("spring")],
            context: &[ready],
            budget: 10000,
            max_states: 100,
        };
        let domain = [
            Interval::new(1., 2.).unwrap(),
            Interval::new(0., 0.).unwrap(),
            Interval::new(1., 2.).unwrap(),
        ];
        let plan = compile_transitioned(
            &policy,
            request,
            PartitionOptions {
                domain: &domain,
                axes: &[],
                weights: Weights {
                    operations: 1,
                    checks: 1,
                    scratch_slots: 1,
                },
                limits: CoreLimits::default(),
                max_depth: 0,
                max_leaves: 1,
                work_budget: 10000,
            },
            TransitionOptions {
                boundary_limits: &[],
                step_limits: &[OutputLimit {
                    output: 0,
                    max_delta: 0.25,
                }],
                adjacent_only: false,
                min_dwell: 0,
                boundary_work_budget: 100,
            },
        )
        .unwrap()
        .compiled
        .unwrap();
        let rows: Vec<_> = (0..64)
            .map(|i| [1. + f64::from(i) / 64., 0., 1.5])
            .collect();
        let trace: Vec<&[f64]> = rows.iter().map(|r| r.as_slice()).collect();
        // The global planner must also be able to select this singleton
        // parallel backend, independently of transition-state semantics.
        use crate::semantic_pipeline::{
            GlobalCosts, GlobalMode, GlobalOptions, PolicyFusionMember, synthesize_global_execution,
        };
        let region = &plan.partition().regions()[0];
        let global = synthesize_global_execution(
            3,
            &[PolicyFusionMember {
                policy: region,
                inputs: &[0, 1, 2],
            }],
            &trace,
            GlobalOptions {
                capacity: 8,
                costs: GlobalCosts {
                    scalar_operation: 100,
                    batch_scalar_operation: 100,
                    simd_pair: 200,
                    dependency_scan: 1,
                    input_compare: 1,
                    fusion_scan: 1,
                    batch_setup: 10,
                    worker_launch: 1,
                    barrier: 1,
                    buffer_byte: 0,
                },
                max_value_buffer_bytes: 4096,
                parallel_workers: Some(2),
                allow_simd: false,
                profile_work_budget: 10000,
                search_work_budget: 100,
            },
        )
        .unwrap()
        .selected
        .unwrap();
        assert_eq!(global.groups()[0].mode, GlobalMode::Parallel);
        assert_eq!(global.objective().score, 64 * 102);
        let mut global_runner = global.runner();
        let mut base = region.runner();
        for chunk in trace.chunks(8) {
            let actual = global_runner.evaluate(chunk).unwrap();
            for (i, row) in chunk.iter().enumerate() {
                let (v, expected) = base.evaluate(row).unwrap();
                let (av, got) = actual.cell(i, 0).unwrap().unwrap();
                assert_eq!(v, av);
                assert!(
                    expected
                        .iter()
                        .zip(got)
                        .all(|(a, b)| a.to_bits() == b.to_bits())
                );
            }
        }
        let opts = ScheduleOptions {
            costs: ScheduleCosts {
                intrinsics: IntrinsicCosts::uniform(100),
                scan: 1,
                input_compare: 1,
                buffer_byte: 0,
            },
            max_value_buffer_bytes: 1024,
            profile_work_budget: 10000,
            search_work_budget: 100,
        };
        let pops = ParallelScheduleOptions {
            workers: 2,
            worker_launch: 1,
            barrier: 1,
        };
        let report = plan
            .synthesize_parallel_schedule(&trace, opts, pops)
            .unwrap();
        let chosen = report.selected.unwrap();
        assert_eq!(chosen.modes(), [ExecutionMode::Parallel]);
        assert_eq!(chosen.objective().score, 64 * 102);
        assert_eq!(report.regions[0].sequential.score, 64 * 200);
        assert_eq!(report.regions[0].parallel.unwrap().intrinsic_cost, 64 * 200);
        let mut parallel = chosen.runner();
        let mut serial = plan.runner();
        for input in &trace {
            let (s, step, o) = parallel.evaluate(input).unwrap();
            let (ss, oo) = serial.evaluate(input).unwrap();
            assert_eq!(s, ss);
            assert_eq!(step.evaluated, 2);
            assert!(o.iter().zip(oo).all(|(a, b)| a.to_bits() == b.to_bits()));
            assert_eq!(parallel.state(), serial.state());
        }
        parallel.reset();
        parallel.evaluate(&rows[0]).unwrap();
        let state = parallel.state();
        assert!(matches!(
            parallel.evaluate(&rows[63]),
            Err(TransitionRunError::StepDelta { .. })
        ));
        assert_eq!(parallel.state(), state);
        assert_eq!(parallel.last_output().unwrap(), [1., 1.5]);
        parallel.evaluate(&rows[1]).unwrap();
        let expensive = plan
            .synthesize_parallel_schedule(
                &trace,
                opts,
                ParallelScheduleOptions {
                    worker_launch: 200,
                    ..pops
                },
            )
            .unwrap();
        assert_eq!(
            expensive.selected.unwrap().modes(),
            [ExecutionMode::Sequential]
        );
        let limited = plan
            .synthesize_parallel_schedule(
                &trace,
                ScheduleOptions {
                    max_value_buffer_bytes: report.regions[0].sequential.value_buffer_bytes + 16,
                    ..opts
                },
                pops,
            )
            .unwrap();
        assert_eq!(
            limited.selected.unwrap().modes(),
            [ExecutionMode::Sequential]
        );
        let interrupted = plan
            .synthesize_parallel_schedule(
                &trace,
                ScheduleOptions {
                    search_work_budget: 1,
                    ..opts
                },
                pops,
            )
            .unwrap();
        assert_eq!(interrupted.status, ScheduleStatus::SearchBudgetExceeded);
        assert!(interrupted.selected.is_none());
        println!(
            "parallel regression: {} ordinary vs {} parallel model units, {} rows",
            report.regions[0].sequential.score,
            chosen.objective().score,
            trace.len()
        );
    }

    #[test]
    fn deterministic_tie_prefers_sequential_then_lower_payload() {
        let region = RegionScheduleEvidence {
            sequential: estimate(10, 1),
            incremental: estimate(10, 1),
            visits: 0,
            parallel: None,
        };
        let mut s = Search::new(std::slice::from_ref(&region), options(1, 10));
        assert!(s.visit(
            0,
            ScheduleObjective {
                score: 0,
                value_buffer_bytes: 0
            },
            &mut vec![]
        ));
        assert_eq!(s.best.unwrap().1, [ExecutionMode::Sequential]);
        let region = RegionScheduleEvidence {
            incremental: estimate(10, 0),
            ..region
        };
        let mut s = Search::new(std::slice::from_ref(&region), options(1, 10));
        assert!(s.visit(
            0,
            ScheduleObjective {
                score: 0,
                value_buffer_bytes: 0
            },
            &mut vec![]
        ));
        assert_eq!(s.best.unwrap().1, [ExecutionMode::Incremental]);
    }
}
