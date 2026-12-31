//! Bounded architecture selection for an already certified transition plan.
//! Replay the exact accepted trace with both existing guarded engines,
//! then search mixed per-region schedules under a shared buffer budget.
use super::{
    CompiledPolicy, CompiledTransitions, IncrementalPipelineRunner, PartitionRunError,
    PipelineRunner, RegionSelection, TransitionRunError, TransitionState, transitions::next_state,
};
use crate::semantic_optimizer::{IntrinsicCosts, IntrinsicCounts, Variant};

const MAX_ROWS: usize = 16_384;
const MAX_PROFILE_WORK: usize = 10_000_000;
const MAX_SEARCH_WORK: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExecutionMode {
    Sequential,
    Incremental,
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScheduleEstimate {
    pub evaluated: usize,
    pub reused: usize,
    pub intrinsic_cost: u128,
    pub scan_cost: u128,
    pub value_buffer_bytes: usize,
    pub score: u128,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionScheduleEvidence {
    pub visits: usize,
    pub sequential: ScheduleEstimate,
    pub incremental: ScheduleEstimate,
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
fn buffer_bytes(p: &CompiledPolicy, mode: ExecutionMode) -> usize {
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
        if trace.is_empty()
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
            })
            .collect();
        // Cache ordinary intrinsic counts once per active candidate.
        // Precharge candidate enumeration and then a bounded replay unit
        // per row; these are abstract work units, not timing guarantees.
        let mut counts = Vec::with_capacity(regions.len());
        let mut max_core = 0;
        for p in regions {
            let g = p.optimizer.candidate(Variant::General).unwrap();
            let c = p.optimizer.candidate(p.preferred()).unwrap();
            let work = 1
                + g.operations().len()
                + if p.preferred() == Variant::General {
                    0
                } else {
                    c.operations().len()
                };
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
        }
        let mut ordinary = self.runner();
        let mut incremental = self.incremental_runner();
        let inputs = regions[0].policy.plan().inputs().len();
        let per_row = 1 + 2 * max_core + 2 * inputs;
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
            if ordinary.state() != incremental.state() {
                return Err(ScheduleError::TraceMismatch { row });
            }
            let e = &mut evidence[selected.region];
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
            for e in [&mut region.sequential, &mut region.incremental] {
                e.score = e.intrinsic_cost
                    + e.scan_cost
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
            });
            ScheduleStatus::Compiled
        } else {
            ScheduleStatus::NoFeasibleSchedule
        };
        report.regions = evidence;
        Ok(report)
    }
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
            suffix_score[i] = suffix_score[i + 1] + r.sequential.score.min(r.incremental.score);
            suffix_bytes[i] = suffix_bytes[i + 1]
                + r.sequential
                    .value_buffer_bytes
                    .min(r.incremental.value_buffer_bytes);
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
        for (mode, estimate) in [
            (ExecutionMode::Sequential, r.sequential),
            (ExecutionMode::Incremental, r.incremental),
        ] {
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
            },
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(14, 5),
                visits: 1,
            },
            RegionScheduleEvidence {
                sequential: estimate(20, 1),
                incremental: estimate(14, 5),
                visits: 1,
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
    fn deterministic_tie_prefers_sequential_then_lower_payload() {
        let region = RegionScheduleEvidence {
            sequential: estimate(10, 1),
            incremental: estimate(10, 1),
            visits: 0,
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
