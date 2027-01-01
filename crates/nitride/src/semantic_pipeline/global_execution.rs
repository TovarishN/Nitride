//! Bounded global architecture selection for independent policy instances.
//! Candidates are disjoint groups, executed by the existing guarded engines.
use super::{
    CompiledPolicy, ExecutionMode, FusedPolicyRunner, IncrementalPipelineRunner,
    ParallelPipelineRunner, PipelineRunner, PolicyBatchRunner, PolicyFusionMember,
    execution_schedule::buffer_bytes,
};
use crate::{
    semantic_optimizer::{
        BatchMode, IntrinsicCosts, ParallelCost, Variant, parallel_workers_supported,
        simd_available,
    },
    synthesis::constrained::PolicyRunError,
};

const MAX_MEMBERS: usize = 6;
const MAX_ROWS: usize = 4096;
const MAX_PROFILE_WORK: usize = 10_000_000;
const MAX_SEARCH_WORK: usize = 1_000_000;
const MAX_OUTPUT_VALUES: usize = 4_194_304;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GlobalMode {
    Sequential,
    Incremental,
    Parallel,
    ScalarBatch,
    SimdBatch,
    Fused,
}
#[derive(Clone, Copy, Debug)]
pub struct GlobalCosts {
    pub scalar_operation: u32,
    /// Per scalar lane in the packed backend (including SIMD tails).
    pub batch_scalar_operation: u32,
    pub simd_pair: u32,
    pub dependency_scan: u32,
    pub input_compare: u32,
    pub fusion_scan: u32,
    pub batch_setup: u32,
    pub worker_launch: u32,
    pub barrier: u32,
    pub buffer_byte: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct GlobalOptions {
    /// Runtime chunk capacity; profiling uses chunks of this same size.
    pub capacity: usize,
    pub costs: GlobalCosts,
    pub max_value_buffer_bytes: usize,
    /// None disables native parallel candidates.
    pub parallel_workers: Option<usize>,
    pub allow_simd: bool,
    pub profile_work_budget: usize,
    pub search_work_budget: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalError {
    InvalidOptions,
    InputMapping {
        member: usize,
    },
    InputCount {
        row: usize,
        expected: usize,
        actual: usize,
    },
    InvalidChunkSize,
    TraceRejected {
        row: usize,
        member: usize,
        error: PolicyRunError,
    },
    TraceMismatch {
        row: usize,
        member: usize,
        mode: GlobalMode,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalStatus {
    Compiled,
    NoFeasibleSchedule,
    ProfileBudgetExceeded,
    SearchBudgetExceeded,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalGroup {
    pub members: Vec<usize>,
    pub mode: GlobalMode,
    pub execution_cost: u128,
    pub value_buffer_bytes: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GlobalObjective {
    pub score: u128,
    pub value_buffer_bytes: usize,
}
pub struct GlobalReport<'a> {
    pub status: GlobalStatus,
    pub profile_work: usize,
    pub search_work: usize,
    /// All profiled candidates, only populated after profiling completes.
    pub candidates: Vec<GlobalGroup>,
    pub selected: Option<GlobalExecutionPlan<'a>>,
}
struct Member<'a> {
    policy: &'a CompiledPolicy,
    inputs: Vec<usize>,
}
pub struct GlobalExecutionPlan<'a> {
    input_count: usize,
    members: Vec<Member<'a>>,
    groups: Vec<GlobalGroup>,
    options: GlobalOptions,
    objective: GlobalObjective,
}
impl GlobalExecutionPlan<'_> {
    pub fn groups(&self) -> &[GlobalGroup] {
        &self.groups
    }
    pub fn objective(&self) -> GlobalObjective {
        self.objective
    }
    pub fn runner(&self) -> GlobalRunner<'_> {
        GlobalRunner {
            plan: self,
            engines: self
                .groups
                .iter()
                .map(|g| {
                    Engine::new(
                        self.input_count,
                        &self.members,
                        &g.members,
                        g.mode,
                        self.options,
                    )
                    .expect("profiled engine")
                    .0
                })
                .collect(),
            statuses: self
                .members
                .iter()
                .map(|_| vec![Ok(Variant::General); self.options.capacity])
                .collect(),
            values: self
                .members
                .iter()
                .map(|m| vec![0.; self.options.capacity * width(m)])
                .collect(),
        }
    }
}
fn width(m: &Member<'_>) -> usize {
    m.policy.selected_policy().plan().outputs().len()
}
fn variants(p: &CompiledPolicy) -> impl Iterator<Item = Variant> {
    [
        Some(Variant::General),
        (p.preferred() != Variant::General).then_some(p.preferred()),
    ]
    .into_iter()
    .flatten()
}
fn ops(p: &CompiledPolicy, v: Variant) -> usize {
    p.optimizer
        .candidate(v)
        .expect("selected variant")
        .operations()
        .len()
}
fn prices(c: GlobalCosts) -> IntrinsicCosts {
    IntrinsicCosts::uniform(c.scalar_operation)
}
fn cost(n: usize, price: u32) -> u128 {
    n as u128 * u128::from(price)
}
type ResultCell<'a> = Result<(Variant, &'a [f64]), PolicyRunError>;
type OwnedCell = (Variant, Vec<u64>);
enum Single<'a> {
    Sequential(PipelineRunner<'a>),
    Incremental(IncrementalPipelineRunner<'a>),
    Parallel(ParallelPipelineRunner<'a>, Vec<(Variant, ParallelCost)>),
    Batch(PolicyBatchRunner<'a>),
}
enum Engine<'a> {
    Single {
        engine: Box<Single<'a>>,
        gathered: Vec<Vec<f64>>,
    },
    Fused(Box<FusedPolicyRunner<'a>>),
}
impl<'a> Engine<'a> {
    fn new(
        input_count: usize,
        members: &[Member<'a>],
        ids: &[usize],
        mode: GlobalMode,
        options: GlobalOptions,
    ) -> Option<(Self, usize)> {
        if mode == GlobalMode::Fused {
            let descriptors: Vec<_> = ids
                .iter()
                .map(|&i| (members[i].policy, members[i].inputs.as_slice()))
                .collect();
            let runner = FusedPolicyRunner::new_mapped(input_count, &descriptors).ok()?;
            let payload = 9 * runner.stats().fused_operations
                + ids
                    .iter()
                    .map(|&i| {
                        let m = &members[i];
                        buffer_bytes(m.policy, ExecutionMode::Sequential)
                            + 8 * (m.inputs.len()
                                + width(m)
                                + m.policy
                                    .optimizer
                                    .candidate(m.policy.preferred())
                                    .unwrap()
                                    .outputs()
                                    .len())
                    })
                    .sum::<usize>();
            return Some((Self::Fused(Box::new(runner)), payload));
        }
        let m = &members[ids[0]];
        let p = m.policy;
        let (engine, bytes) = match mode {
            GlobalMode::Sequential => (
                Single::Sequential(p.runner()),
                buffer_bytes(p, ExecutionMode::Sequential),
            ),
            GlobalMode::Incremental => (
                Single::Incremental(p.incremental_runner()),
                buffer_bytes(p, ExecutionMode::Incremental),
            ),
            GlobalMode::Parallel => {
                let workers = options.parallel_workers?;
                let estimates: Vec<_> = variants(p)
                    .map(|v| {
                        let c = p
                            .optimizer
                            .candidate(v)
                            .unwrap()
                            .execution_plan()
                            .parallel_cost(workers, prices(options.costs))
                            .expect("supported workers");
                        (v, c)
                    })
                    .collect();
                let bytes = estimates.iter().map(|(_, c)| c.value_buffer_bytes).sum();
                (
                    Single::Parallel(p.parallel_runner(workers)?, estimates),
                    bytes,
                )
            }
            GlobalMode::ScalarBatch | GlobalMode::SimdBatch => {
                let mode = if mode == GlobalMode::ScalarBatch {
                    BatchMode::Scalar
                } else {
                    BatchMode::Simd
                };
                (
                    Single::Batch(p.batch_runner(options.capacity, mode).ok()?),
                    8 * p.batch_values(options.capacity),
                )
            }
            GlobalMode::Fused => unreachable!(),
        };
        let gathered = vec![vec![0.; m.inputs.len()]; options.capacity];
        Some((
            Self::Single {
                engine: Box::new(engine),
                gathered,
            },
            bytes + 8 * options.capacity * m.inputs.len(),
        ))
    }
    fn run<const PROFILE: bool>(
        &mut self,
        members: &[Member<'a>],
        ids: &[usize],
        rows: &[&[f64]],
        c: GlobalCosts,
        mut receive: impl FnMut(usize, usize, ResultCell<'_>),
    ) -> u128 {
        match self {
            Self::Fused(engine) => {
                let mut score = 0;
                for (r, row) in rows.iter().enumerate() {
                    let out = engine.evaluate(row).expect("validated input count");
                    if PROFILE {
                        score += cost(out.stats.evaluated, c.scalar_operation)
                            + cost(
                                out.stats.original_operations + out.stats.fused_operations,
                                c.fusion_scan,
                            );
                    }
                    for (local, &id) in ids.iter().enumerate() {
                        let result = out.member(local).expect("member");
                        if PROFILE
                            && let Ok((v, _)) = result
                            && v != members[id].policy.preferred()
                        {
                            score += cost(ops(members[id].policy, v), c.scalar_operation);
                        }
                        receive(r, id, result);
                    }
                }
                score
            }
            Self::Single { engine, gathered } => {
                let id = ids[0];
                let m = &members[id];
                let p = m.policy;
                for (dst, row) in gathered.iter_mut().zip(rows) {
                    for (x, &i) in dst.iter_mut().zip(&m.inputs) {
                        *x = row[i];
                    }
                }
                let mut score = 0;
                if let Single::Batch(engine) = engine.as_mut() {
                    let refs: Vec<_> = gathered[..rows.len()].iter().map(Vec::as_slice).collect();
                    let out = engine.evaluate(&refs).expect("validated capacity");
                    if PROFILE {
                        score += cost(out.stats.scalar_evaluations, c.batch_scalar_operation)
                            + cost(out.stats.simd_pairs, c.simd_pair)
                            + u128::from(c.batch_setup);
                    }
                    for r in 0..rows.len() {
                        receive(r, id, out.row(r).expect("batch row"));
                    }
                    return score;
                }
                for (r, row) in gathered[..rows.len()].iter().enumerate() {
                    let result = match engine.as_mut() {
                        Single::Sequential(e) => {
                            let out = e.evaluate(row);
                            if PROFILE && let Ok((v, _)) = out {
                                score += cost(ops(p, v), c.scalar_operation);
                            }
                            out
                        }
                        Single::Incremental(e) => e.evaluate(row).map(|(v, stats, out)| {
                            if PROFILE {
                                score += cost(stats.evaluated, c.scalar_operation)
                                    + cost(ops(p, v), c.dependency_scan)
                                    + cost(row.len(), c.input_compare);
                            }
                            (v, out)
                        }),
                        Single::Parallel(e, estimates) => {
                            let out = e.evaluate(row);
                            if PROFILE && let Ok((v, _)) = out {
                                let model = estimates
                                    .iter()
                                    .find(|(variant, _)| *variant == v)
                                    .unwrap()
                                    .1;
                                score += model.span
                                    + cost(model.worker_launches, c.worker_launch)
                                    + cost(model.barriers, c.barrier);
                            }
                            out
                        }
                        Single::Batch(_) => unreachable!(),
                    };
                    receive(r, id, result);
                }
                score
            }
        }
    }
}
pub struct GlobalRunner<'a> {
    plan: &'a GlobalExecutionPlan<'a>,
    engines: Vec<Engine<'a>>,
    statuses: Vec<Vec<Result<Variant, PolicyRunError>>>,
    values: Vec<Vec<f64>>,
}
pub struct GlobalOutput<'a> {
    rows: usize,
    statuses: &'a [Vec<Result<Variant, PolicyRunError>>],
    values: &'a [Vec<f64>],
}
impl GlobalOutput<'_> {
    pub fn rows(&self) -> usize {
        self.rows
    }
    pub fn members(&self) -> usize {
        self.statuses.len()
    }
    pub fn cell(&self, row: usize, member: usize) -> Option<ResultCell<'_>> {
        if row >= self.rows {
            return None;
        }
        let status = self.statuses.get(member)?;
        let width = self.values[member].len() / status.len();
        Some(status[row].map(|v| (v, &self.values[member][row * width..(row + 1) * width])))
    }
}
impl GlobalRunner<'_> {
    pub fn evaluate(&mut self, rows: &[&[f64]]) -> Result<GlobalOutput<'_>, GlobalError> {
        if rows.is_empty() || rows.len() > self.plan.options.capacity {
            return Err(GlobalError::InvalidChunkSize);
        }
        check_rows(self.plan.input_count, rows)?;
        for (engine, group) in self.engines.iter_mut().zip(&self.plan.groups) {
            engine.run::<false>(
                &self.plan.members,
                &group.members,
                rows,
                self.plan.options.costs,
                |row, member, result| {
                    self.statuses[member][row] = result.map(|(v, values)| {
                        let range = row * values.len()..(row + 1) * values.len();
                        self.values[member][range].copy_from_slice(values);
                        v
                    });
                },
            );
        }
        Ok(GlobalOutput {
            rows: rows.len(),
            statuses: &self.statuses,
            values: &self.values,
        })
    }
}
fn check_rows(input_count: usize, rows: &[&[f64]]) -> Result<(), GlobalError> {
    for (row, input) in rows.iter().enumerate() {
        if input.len() != input_count {
            return Err(GlobalError::InputCount {
                row,
                expected: input_count,
                actual: input.len(),
            });
        }
    }
    Ok(())
}
fn bits((v, values): (Variant, &[f64])) -> OwnedCell {
    (v, values.iter().map(|x| x.to_bits()).collect())
}
fn work_per_row(m: &Member<'_>) -> usize {
    1 + m.inputs.len()
        + width(m)
        + m.policy.selected_policy().constraints().len()
        + variants(m.policy)
            .map(|v| {
                let c = m.policy.optimizer.candidate(v).unwrap();
                c.operations().len() + c.outputs().len()
            })
            .sum::<usize>()
}
/// Profile accepted independent rows and solve a bounded exact-cover problem:
/// each policy appears in exactly one selected group.
pub fn synthesize_global_execution<'a>(
    input_count: usize,
    descriptors: &[PolicyFusionMember<'a>],
    trace: &[&[f64]],
    options: GlobalOptions,
) -> Result<GlobalReport<'a>, GlobalError> {
    if descriptors.is_empty()
        || descriptors.len() > MAX_MEMBERS
        || input_count > 4096
        || trace.is_empty()
        || trace.len() > MAX_ROWS
        || !(1..=64).contains(&options.capacity)
        || !(1..=MAX_PROFILE_WORK).contains(&options.profile_work_budget)
        || !(1..=MAX_SEARCH_WORK).contains(&options.search_work_budget)
        || options
            .parallel_workers
            .is_some_and(|w| !parallel_workers_supported(w))
    {
        return Err(GlobalError::InvalidOptions);
    }
    check_rows(input_count, trace)?;
    let mut members = Vec::new();
    for (i, d) in descriptors.iter().enumerate() {
        if d.inputs.len() != d.policy.selected_policy().plan().inputs().len()
            || d.inputs.iter().any(|&v| v >= input_count)
        {
            return Err(GlobalError::InputMapping { member: i });
        }
        members.push(Member {
            policy: d.policy,
            inputs: d.inputs.to_vec(),
        });
    }
    let output_width = members.iter().map(width).sum::<usize>();
    if trace.len() * output_width > MAX_OUTPUT_VALUES {
        return Err(GlobalError::InvalidOptions);
    }
    let shared_bytes = 8 * options.capacity * output_width;
    let mut report = GlobalReport {
        status: GlobalStatus::NoFeasibleSchedule,
        profile_work: 0,
        search_work: 0,
        candidates: Vec::new(),
        selected: None,
    };
    let baseline_work = trace.len() * members.iter().map(work_per_row).sum::<usize>();
    if baseline_work > options.profile_work_budget {
        report.status = GlobalStatus::ProfileBudgetExceeded;
        return Ok(report);
    }
    report.profile_work = baseline_work;
    let mut reference = Vec::new();
    for (i, m) in members.iter().enumerate() {
        let mut runner = m.policy.runner();
        let mut outputs = Vec::new();
        let mut local = vec![0.; m.inputs.len()];
        for (row, input) in trace.iter().enumerate() {
            for (dst, &src) in local.iter_mut().zip(&m.inputs) {
                *dst = input[src];
            }
            outputs.push(bits(runner.evaluate(&local).map_err(|error| {
                GlobalError::TraceRejected {
                    row,
                    member: i,
                    error,
                }
            })?));
        }
        reference.push(outputs);
    }
    let all = (1usize << members.len()) - 1;
    let mut candidates = Vec::new();
    for mask in 1..=all {
        let ids: Vec<_> = (0..members.len())
            .filter(|i| mask & (1 << i) != 0)
            .collect();
        let modes = if ids.len() == 1 {
            let mut modes = vec![
                GlobalMode::Sequential,
                GlobalMode::Incremental,
                GlobalMode::ScalarBatch,
            ];
            if options.parallel_workers.is_some() {
                modes.push(GlobalMode::Parallel);
            }
            if options.allow_simd && simd_available() {
                modes.push(GlobalMode::SimdBatch);
            }
            modes.sort();
            modes
        } else {
            vec![GlobalMode::Fused]
        };
        for mode in modes {
            let Some((mut engine, bytes)) = Engine::new(input_count, &members, &ids, mode, options)
            else {
                continue;
            };
            if bytes + shared_bytes > options.max_value_buffer_bytes {
                continue;
            }
            let work = trace.len()
                * ids
                    .iter()
                    .map(|&i| work_per_row(&members[i]))
                    .sum::<usize>();
            if report.profile_work + work > options.profile_work_budget {
                report.status = GlobalStatus::ProfileBudgetExceeded;
                return Ok(report);
            }
            report.profile_work += work;
            let mut execution_cost = 0;
            for (chunk, rows) in trace.chunks(options.capacity).enumerate() {
                let mut mismatch = None;
                execution_cost +=
                    engine.run::<true>(&members, &ids, rows, options.costs, |r, member, result| {
                        let row = chunk * options.capacity + r;
                        if result.map(bits).ok().as_ref() != Some(&reference[member][row]) {
                            mismatch.get_or_insert(GlobalError::TraceMismatch {
                                row,
                                member,
                                mode,
                            });
                        }
                    });
                if let Some(error) = mismatch {
                    return Err(error);
                }
            }
            candidates.push((
                mask,
                GlobalGroup {
                    members: ids.clone(),
                    mode,
                    execution_cost,
                    value_buffer_bytes: bytes,
                },
            ));
        }
    }
    report.candidates = candidates.iter().map(|(_, g)| g.clone()).collect();
    let mut search = Search {
        candidates: &candidates,
        options,
        all,
        work: 0,
        best: None,
        exhausted: false,
    };
    search.visit(
        0,
        GlobalObjective {
            score: cost(shared_bytes, options.costs.buffer_byte),
            value_buffer_bytes: shared_bytes,
        },
        &mut Vec::new(),
    );
    report.search_work = search.work;
    if search.exhausted {
        report.status = GlobalStatus::SearchBudgetExceeded;
    } else if let Some((objective, chosen)) = search.best {
        report.status = GlobalStatus::Compiled;
        report.selected = Some(GlobalExecutionPlan {
            input_count,
            members,
            groups: chosen.iter().map(|&i| candidates[i].1.clone()).collect(),
            options,
            objective,
        });
    }
    Ok(report)
}
struct Search<'a> {
    candidates: &'a [(usize, GlobalGroup)],
    options: GlobalOptions,
    all: usize,
    work: usize,
    best: Option<(GlobalObjective, Vec<usize>)>,
    exhausted: bool,
}
impl Search<'_> {
    fn visit(&mut self, mask: usize, objective: GlobalObjective, chosen: &mut Vec<usize>) {
        if self.exhausted {
            return;
        }
        if self.work == self.options.search_work_budget {
            self.exhausted = true;
            return;
        }
        self.work += 1;
        if objective.value_buffer_bytes > self.options.max_value_buffer_bytes
            || self
                .best
                .as_ref()
                .is_some_and(|(best, _)| objective > *best)
        {
            return;
        }
        if mask == self.all {
            let key = (objective, chosen.clone());
            if self.best.as_ref().is_none_or(|b| key < *b) {
                self.best = Some(key);
            }
            return;
        }
        let first = 1usize << (self.all & !mask).trailing_zeros();
        for (i, (coverage, group)) in self.candidates.iter().enumerate() {
            if coverage & mask != 0 || coverage & first == 0 {
                continue;
            }
            let next = GlobalObjective {
                score: objective.score
                    + group.execution_cost
                    + cost(group.value_buffer_bytes, self.options.costs.buffer_byte),
                value_buffer_bytes: objective.value_buffer_bytes + group.value_buffer_bytes,
            };
            chosen.push(i);
            self.visit(mask | coverage, next, chosen);
            chosen.pop();
            if self.exhausted {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_cover_chooses_non_greedy_groups_and_obeys_shared_cap() {
        let group = |mask: usize, score, bytes| {
            (
                mask,
                GlobalGroup {
                    members: (0..3).filter(|i| mask & (1 << i) != 0).collect(),
                    mode: if mask.count_ones() == 1 {
                        GlobalMode::Sequential
                    } else {
                        GlobalMode::Fused
                    },
                    execution_cost: score,
                    value_buffer_bytes: bytes,
                },
            )
        };
        let candidates = [
            group(1, 10, 4),
            group(2, 10, 4),
            group(4, 50, 4),
            group(3, 1, 4),
            group(6, 8, 8),
            group(7, 9, 20),
        ];
        let options = GlobalOptions {
            capacity: 1,
            costs: GlobalCosts {
                scalar_operation: 1,
                batch_scalar_operation: 1,
                simd_pair: 1,
                dependency_scan: 0,
                input_compare: 0,
                fusion_scan: 0,
                batch_setup: 0,
                worker_launch: 0,
                barrier: 0,
                buffer_byte: 0,
            },
            max_value_buffer_bytes: 14,
            parallel_workers: None,
            allow_simd: false,
            profile_work_budget: 100,
            search_work_budget: 100,
        };
        let solve = |cap| {
            let mut s = Search {
                candidates: &candidates,
                options: GlobalOptions {
                    max_value_buffer_bytes: cap,
                    ..options
                },
                all: 7,
                work: 0,
                best: None,
                exhausted: false,
            };
            s.visit(
                0,
                GlobalObjective {
                    score: 0,
                    value_buffer_bytes: 2,
                },
                &mut Vec::new(),
            );
            assert!(!s.exhausted);
            s.best.unwrap()
        };
        assert_eq!(
            solve(14),
            (
                GlobalObjective {
                    score: 18,
                    value_buffer_bytes: 14
                },
                vec![0, 4]
            )
        );
        assert_eq!(
            solve(10),
            (
                GlobalObjective {
                    score: 51,
                    value_buffer_bytes: 10
                },
                vec![3, 2]
            )
        );
        assert_eq!(
            solve(22),
            (
                GlobalObjective {
                    score: 9,
                    value_buffer_bytes: 22
                },
                vec![5]
            )
        );
    }
}
