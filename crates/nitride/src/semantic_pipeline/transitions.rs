//! Boundary contracts for disjoint certified numerical regions. This proves
//! adjacent representable row pairs, not real-number continuity or arbitrary
//! stateful controller stability.
use super::{CompiledPartition, IncrementalPartitionRunner, Interval, Lowered};
use crate::semantic_optimizer::RecomputeStats;
use crate::{
    numeric::{Instruction, Intrinsic},
    semantic_optimizer::{UnknownReason, correlation::Fact},
    synthesis::SlotId,
};
use std::collections::HashMap;

const MAX_BOUNDARY_WORK: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputLimit {
    /// Index in the public output ABI, not a private staged role.
    pub output: usize,
    /// Inclusive absolute rounded binary64 difference in the role's units.
    pub max_delta: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryError {
    InvalidBudget,
    InvalidOutput(usize),
    InvalidDelta(usize),
    DuplicateOutput(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryStatus {
    Proven,
    Unproven,
    BudgetExceeded,
}
#[derive(Clone, Debug)]
pub struct BoundaryFace {
    pub lower_region: usize,
    pub upper_region: usize,
    pub axis: usize,
    /// Axis is a singleton in each face; all tangential inputs have the
    /// same overlap bounds and denote the same runtime value on both sides.
    pub lower_domain: Vec<Interval>,
    pub upper_domain: Vec<Interval>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundaryUnknown {
    pub region: usize,
    pub term: usize,
    pub span: [u32; 2],
    pub reason: UnknownReason,
}
#[derive(Clone, Debug)]
pub struct BoundaryOutputEvidence {
    pub output: usize,
    pub role: SlotId,
    /// Rounded upper output minus lower output. Numeric equality does not
    /// imply equal signed-zero bit patterns.
    pub difference: Option<Interval>,
    pub max_delta: f64,
    pub proven: bool,
}
#[derive(Clone, Debug)]
pub struct BoundaryEvidence {
    pub face: BoundaryFace,
    pub outputs: Vec<BoundaryOutputEvidence>,
    pub unknown: Option<BoundaryUnknown>,
}
#[derive(Clone, Debug)]
pub struct BoundaryAnalysis {
    pub status: BoundaryStatus,
    pub work: usize,
    pub examined_pairs: usize,
    pub faces: Vec<BoundaryEvidence>,
}

fn validate_limits(output_count: usize, limits: &[OutputLimit]) -> Result<(), BoundaryError> {
    let mut seen = vec![false; output_count];
    for limit in limits {
        let Some(seen) = seen.get_mut(limit.output) else {
            return Err(BoundaryError::InvalidOutput(limit.output));
        };
        if *seen {
            return Err(BoundaryError::DuplicateOutput(limit.output));
        }
        if !limit.max_delta.is_finite() || limit.max_delta < 0.0 {
            return Err(BoundaryError::InvalidDelta(limit.output));
        }
        *seen = true;
    }
    Ok(())
}

// Face adjacency requires exactly one disjoint axis and overlap on every
// other axis. Diagonal-only contact is not a face transition.
pub(super) fn face(
    a_id: usize,
    b_id: usize,
    a: &[Interval],
    b: &[Interval],
) -> Option<BoundaryFace> {
    let mut split = None;
    let mut common = Vec::with_capacity(a.len());
    for (axis, (&x, &y)) in a.iter().zip(b).enumerate() {
        if let Some(overlap) = Interval::new(x.min().max(y.min()), x.max().min(y.max())) {
            common.push(overlap);
            continue;
        }
        let (reverse, lower, upper) = if x.max().next_up() == y.min() {
            (false, x.max(), y.min())
        } else if y.max().next_up() == x.min() {
            (true, y.max(), x.min())
        } else {
            return None;
        };
        if split.replace((axis, reverse, upper)).is_some() {
            return None;
        }
        common.push(Interval::new(lower, lower).unwrap());
    }
    let (axis, reverse, upper) = split?;
    let (lower_region, upper_region) = if reverse { (b_id, a_id) } else { (a_id, b_id) };
    let mut upper_domain = common.clone();
    upper_domain[axis] = Interval::new(upper, upper).unwrap();
    Some(BoundaryFace {
        lower_region,
        upper_region,
        axis,
        lower_domain: common,
        upper_domain,
    })
}

// One fact arena for the *pair*. Identical inputs on tangential axes use
// exactly the same atom. Side-specific face coordinates use distinct atoms.
// Identical ordered intrinsic applications on identical expression IDs reuse
// one fact, including opaque nonlinear computations and rounding residuals.
#[derive(Default)]
struct PairFacts {
    facts: Vec<Fact>,
    compute: HashMap<(Intrinsic, usize, usize), usize>,
}
impl PairFacts {
    fn atom(&mut self, bound: Interval) -> usize {
        let id = self.facts.len();
        self.facts.push(Fact::atom(id, bound));
        id
    }
    fn side(
        &mut self,
        region: usize,
        plan: &Lowered,
        inputs: &[usize],
    ) -> Result<Vec<Fact>, BoundaryUnknown> {
        let mut terms = Vec::with_capacity(plan.nodes.len());
        for (term, node) in plan.nodes.iter().enumerate() {
            let id = match node.instruction {
                Instruction::Input(index) => inputs[index],
                Instruction::Alias(source) => terms[source],
                Instruction::Constant(value) => {
                    self.atom(Interval::new(value, value).ok_or(BoundaryUnknown {
                        region,
                        term,
                        span: node.span,
                        reason: UnknownReason::NonfiniteConstant,
                    })?)
                }
                Instruction::Compute(op, a, b) => {
                    let key = (op, terms[a], terms[b]);
                    if let Some(&id) = self.compute.get(&key) {
                        id
                    } else {
                        let id = self.facts.len();
                        let fact = Fact::compute(id, op, self.facts[key.1], self.facts[key.2])
                            .map_err(|reason| BoundaryUnknown {
                                region,
                                term,
                                span: node.span,
                                reason,
                            })?;
                        self.facts.push(fact);
                        self.compute.insert(key, id);
                        id
                    }
                }
            };
            terms.push(id);
        }
        Ok(plan
            .outputs
            .iter()
            .map(|&term| self.facts[terms[term]])
            .collect())
    }
}
fn prove_face(
    face: &BoundaryFace,
    lower: &Lowered,
    upper: &Lowered,
) -> Result<(Vec<Fact>, Vec<Fact>), BoundaryUnknown> {
    let mut arena = PairFacts::default();
    let left: Vec<_> = face.lower_domain.iter().map(|&i| arena.atom(i)).collect();
    let mut right = left.clone();
    right[face.axis] = arena.atom(face.upper_domain[face.axis]);
    let lower = arena.side(face.lower_region, lower, &left)?;
    let upper = arena.side(face.upper_region, upper, &right)?;
    Ok((lower, upper))
}

pub(super) fn face_work(lower: &Lowered, upper: &Lowered, limits: &[OutputLimit]) -> usize {
    if limits.is_empty() {
        0
    } else {
        1 + lower.nodes.len() + upper.nodes.len() + limits.len()
    }
}
pub(super) fn check_face(
    face: BoundaryFace,
    lower: &Lowered,
    upper: &Lowered,
    roles: &[SlotId],
    limits: &[OutputLimit],
) -> BoundaryEvidence {
    let mut evidence = BoundaryEvidence {
        face,
        outputs: vec![],
        unknown: None,
    };
    if limits.is_empty() {
        return evidence;
    }
    let facts = prove_face(&evidence.face, lower, upper);
    if let Err(unknown) = &facts {
        evidence.unknown = Some(*unknown);
    }
    for limit in limits {
        let difference = facts
            .as_ref()
            .ok()
            .and_then(|(left, right)| right[limit.output].difference(left[limit.output]));
        let required = Interval::new(-limit.max_delta, limit.max_delta).unwrap();
        evidence.outputs.push(BoundaryOutputEvidence {
            output: limit.output,
            role: roles[limit.output],
            difference,
            max_delta: limit.max_delta,
            proven: difference.is_some_and(|d| required.encloses(d)),
        });
    }
    evidence
}

/// Enumerate all adjacent region faces and check requested bounds. One work
/// charge per pair/axis and per admitted face node/output; no provisional
/// proof on exhaustion. An unproven bound is not a counterexample.
pub fn analyze_boundaries(
    plan: &CompiledPartition,
    limits: &[OutputLimit],
    budget: usize,
) -> Result<BoundaryAnalysis, BoundaryError> {
    validate_limits(plan.output_count(), limits)?;
    if !(1..=MAX_BOUNDARY_WORK).contains(&budget) {
        return Err(BoundaryError::InvalidBudget);
    }
    let mut result = BoundaryAnalysis {
        status: BoundaryStatus::Proven,
        work: 0,
        examined_pairs: 0,
        faces: vec![],
    };
    let lowered: Vec<_> = plan
        .regions()
        .iter()
        .map(|p| Lowered::new(p.selected_policy()))
        .collect();
    for a in 0..lowered.len() {
        for b in a + 1..lowered.len() {
            let pair_work = 1 + plan.inputs().len();
            if result.work + pair_work > budget {
                result.status = BoundaryStatus::BudgetExceeded;
                return Ok(result);
            }
            result.work += pair_work;
            result.examined_pairs += 1;
            let Some(face) = face(
                a,
                b,
                plan.regions()[a].certificate().domain(),
                plan.regions()[b].certificate().domain(),
            ) else {
                continue;
            };
            let lower = &lowered[face.lower_region];
            let upper = &lowered[face.upper_region];
            let work = face_work(lower, upper, limits);
            if result.work + work > budget {
                result.status = BoundaryStatus::BudgetExceeded;
                return Ok(result);
            }
            result.work += work;
            let evidence = check_face(
                face,
                lower,
                upper,
                plan.regions()[a].selected_policy().plan().outputs(),
                limits,
            );
            if evidence.outputs.iter().any(|e| !e.proven) {
                result.status = BoundaryStatus::Unproven;
            }
            result.faces.push(evidence);
        }
    }
    Ok(result)
}

use super::{
    PartitionError, PartitionOptions, PartitionResult, PartitionRunError, PartitionRunner,
    RegionSelection, compile_partitioned,
};
use crate::synthesis::{Request, constrained::Policy};

/// Boundary limits are compile-time adjacent-face requirements. Step limits
/// are runtime requirements on successive accepted outputs (even within one
/// region). Dwell counts accepted calls, not elapsed time or rejected calls.
#[derive(Clone, Copy, Debug)]
pub struct TransitionOptions<'a> {
    pub boundary_limits: &'a [OutputLimit],
    pub step_limits: &'a [OutputLimit],
    pub adjacent_only: bool,
    pub min_dwell: u32,
    pub boundary_work_budget: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionError {
    Partition(PartitionError),
    Boundary(BoundaryError),
    Step(BoundaryError),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionStatus {
    Compiled,
    PartitionFailed,
    BoundaryUnproven,
    BoundaryBudgetExceeded,
}
#[derive(Debug)]
pub struct TransitionCertification {
    pub status: TransitionStatus,
    pub analysis: BoundaryAnalysis,
    pub compiled: Option<CompiledTransitions>,
}
#[derive(Debug)]
pub struct TransitionCompilation {
    pub status: TransitionStatus,
    /// Partition search evidence. The bare partition executable is always
    /// taken out before returning, even when transition certification fails.
    pub partition: PartitionResult,
    pub boundary: Option<BoundaryAnalysis>,
    pub compiled: Option<CompiledTransitions>,
}

pub(super) fn validate_transition_options(
    count: usize,
    options: TransitionOptions<'_>,
) -> Result<(), TransitionError> {
    validate_limits(count, options.boundary_limits).map_err(TransitionError::Boundary)?;
    validate_limits(count, options.step_limits).map_err(TransitionError::Step)?;
    if !(1..=MAX_BOUNDARY_WORK).contains(&options.boundary_work_budget) {
        return Err(TransitionError::Boundary(BoundaryError::InvalidBudget));
    }
    Ok(())
}

/// Compile and then certify the selected partition. No alternative tree or
/// strategy backtracking is implied by a failed cross-region certificate.
pub fn compile_transitioned(
    policy: &Policy<'_, '_>,
    request: Request<'_>,
    partition_options: PartitionOptions<'_>,
    options: TransitionOptions<'_>,
) -> Result<TransitionCompilation, TransitionError> {
    validate_transition_options(request.goals.len(), options)?;
    let mut partition = compile_partitioned(policy, request, partition_options)
        .map_err(TransitionError::Partition)?;
    let Some(plan) = partition.compiled.take() else {
        return Ok(TransitionCompilation {
            status: TransitionStatus::PartitionFailed,
            partition,
            boundary: None,
            compiled: None,
        });
    };
    let result = certify_transitions(plan, options)?;
    Ok(TransitionCompilation {
        status: result.status,
        partition,
        boundary: Some(result.analysis),
        compiled: result.compiled,
    })
}

/// Consume an already-certified partition and admit a transition executable
/// only after all requested adjacent-face obligations are proved.
pub fn certify_transitions(
    plan: CompiledPartition,
    options: TransitionOptions<'_>,
) -> Result<TransitionCertification, TransitionError> {
    validate_transition_options(plan.output_count(), options)?;
    let analysis = analyze_boundaries(&plan, options.boundary_limits, options.boundary_work_budget)
        .map_err(TransitionError::Boundary)?;
    let (status, compiled) = match analysis.status {
        BoundaryStatus::Proven => {
            let mut adjacency = vec![0u64; plan.regions().len()];
            for f in &analysis.faces {
                let (a, b) = (f.face.lower_region, f.face.upper_region);
                adjacency[a] |= 1u64 << b;
                adjacency[b] |= 1u64 << a;
            }
            (
                TransitionStatus::Compiled,
                Some(CompiledTransitions {
                    partition: plan,
                    boundary: analysis.clone(),
                    step_limits: options.step_limits.to_vec(),
                    adjacency,
                    adjacent_only: options.adjacent_only,
                    min_dwell: options.min_dwell,
                }),
            )
        }
        BoundaryStatus::Unproven => (TransitionStatus::BoundaryUnproven, None),
        BoundaryStatus::BudgetExceeded => (TransitionStatus::BoundaryBudgetExceeded, None),
    };
    Ok(TransitionCertification {
        status,
        analysis,
        compiled,
    })
}

#[derive(Debug)]
pub struct CompiledTransitions {
    partition: CompiledPartition,
    boundary: BoundaryAnalysis,
    step_limits: Vec<OutputLimit>,
    adjacency: Vec<u64>,
    adjacent_only: bool,
    min_dwell: u32,
}
impl CompiledTransitions {
    /// Original certified strategies for inspection; use this wrapper to
    /// enforce the sequence contract rather than a bare partition runner.
    pub fn partition(&self) -> &CompiledPartition {
        &self.partition
    }
    pub fn boundary(&self) -> &BoundaryAnalysis {
        &self.boundary
    }
    pub fn step_limits(&self) -> &[OutputLimit] {
        &self.step_limits
    }
    pub fn min_dwell(&self) -> u32 {
        self.min_dwell
    }
    pub fn adjacent_only(&self) -> bool {
        self.adjacent_only
    }
    pub fn adjacent(&self, a: usize, b: usize) -> bool {
        self.adjacency
            .get(a)
            .is_some_and(|mask| b < self.adjacency.len() && mask & (1u64 << b) != 0)
    }
    pub fn incremental_runner(&self) -> IncrementalTransitionRunner<'_> {
        IncrementalTransitionRunner {
            compiled: self,
            runner: self.partition.incremental_runner(),
            state: None,
            last: vec![0.0; self.partition.output_count()],
        }
    }
    pub fn runner(&self) -> TransitionRunner<'_> {
        TransitionRunner {
            compiled: self,
            runner: self.partition.runner(),
            state: None,
            last: vec![0.0; self.partition.output_count()],
        }
    }
    /// One generated object per accepted-call sequence. The partition and
    /// staged outputs remain private; rejected calls publish neither output
    /// nor changes to the previously accepted state.
    pub fn emit_csharp(&self) -> String {
        use std::fmt::Write as _;
        let mut code = String::from(
            "// Nitride certified region transitions.\nusing System;\npublic sealed class NitrideTransitionPlan {\n    private int previous = -1;\n    private uint dwell = 0;\n",
        );
        let count = self.partition.output_count();
        writeln!(
            code,
            "    private readonly double[] last = new double[{count}];"
        )
        .unwrap();
        code.push_str("    public int PreviousRegion => previous;\n    public uint AcceptedDwell => dwell;\n    public void Reset() { previous = -1; dwell = 0; }\n    public (int Region, int Variant) Evaluate(ReadOnlySpan<double> input, Span<double> output) {\n");
        writeln!(code,"        if (output.Length != {count}) throw new ArgumentException(\"span length mismatch\");\n        Span<double> staged = stackalloc double[{count}];").unwrap();
        code.push_str("        var selected = Partition.Evaluate(input, staged);\n        if (previous >= 0) {\n            if (previous != selected.Region) {\n");
        if self.adjacent_only {
            code.push_str("                ulong allowed = previous switch {\n");
            for (region, mask) in self.adjacency.iter().enumerate() {
                writeln!(code, "                    {region} => 0x{mask:016X}UL,").unwrap();
            }
            code.push_str("                    _ => 0UL\n                };\n                if ((allowed & (1UL << selected.Region)) == 0) throw new InvalidOperationException(\"nonadjacent region transition\");\n");
        }
        if self.min_dwell > 0 {
            writeln!(code,"                if (dwell < {}U) throw new InvalidOperationException(\"minimum region dwell\");",self.min_dwell).unwrap();
        }
        code.push_str("            }\n");
        for limit in &self.step_limits {
            writeln!(code,"            if (!(Math.Abs(staged[{}] - last[{}]) <= BitConverter.Int64BitsToDouble(unchecked((long)0x{:016X}UL)))) throw new ArithmeticException(\"transition output delta {}\");",limit.output,limit.output,limit.max_delta.to_bits(),limit.output).unwrap();
        }
        code.push_str("        }\n        staged.CopyTo(last);\n        if (previous == selected.Region) { if (dwell < uint.MaxValue) ++dwell; } else { previous = selected.Region; dwell = 1; }\n        staged.CopyTo(output);\n        return selected;\n    }\n");
        code.push_str(
            &self
                .partition
                .emit_partition_class("private static class Partition"),
        );
        code.push_str("}\n");
        code
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransitionState {
    pub region: usize,
    pub accepted_dwell: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionRunError {
    Partition(PartitionRunError),
    NonAdjacent {
        from: usize,
        to: usize,
    },
    Dwell {
        from: usize,
        to: usize,
        accepted: u32,
        required: u32,
    },
    StepDelta {
        output: usize,
    },
}
pub struct TransitionRunner<'a> {
    compiled: &'a CompiledTransitions,
    runner: PartitionRunner<'a>,
    state: Option<TransitionState>,
    last: Vec<f64>,
}
impl TransitionRunner<'_> {
    pub fn state(&self) -> Option<TransitionState> {
        self.state
    }
    pub fn last_output(&self) -> Option<&[f64]> {
        self.state.map(|_| self.last.as_slice())
    }
    pub fn reset(&mut self) {
        self.state = None;
    }
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<(RegionSelection, &[f64]), TransitionRunError> {
        let (selected, output) = self
            .runner
            .evaluate(input)
            .map_err(TransitionRunError::Partition)?;
        let next = next_state(self.compiled, self.state, &self.last, selected, output)?;
        self.last.copy_from_slice(output);
        self.state = Some(next);
        Ok((selected, self.last.as_slice()))
    }
}

pub(super) fn next_state(
    compiled: &CompiledTransitions,
    previous: Option<TransitionState>,
    last: &[f64],
    selected: RegionSelection,
    output: &[f64],
) -> Result<TransitionState, TransitionRunError> {
    if let Some(state) = previous {
        if state.region != selected.region {
            if compiled.adjacent_only && !compiled.adjacent(state.region, selected.region) {
                return Err(TransitionRunError::NonAdjacent {
                    from: state.region,
                    to: selected.region,
                });
            }
            if state.accepted_dwell < compiled.min_dwell {
                return Err(TransitionRunError::Dwell {
                    from: state.region,
                    to: selected.region,
                    accepted: state.accepted_dwell,
                    required: compiled.min_dwell,
                });
            }
        }
        for limit in &compiled.step_limits {
            let difference = (output[limit.output] - last[limit.output]).abs();
            if !difference.is_finite() || difference > limit.max_delta {
                return Err(TransitionRunError::StepDelta {
                    output: limit.output,
                });
            }
        }
    }
    let accepted_dwell = previous
        .filter(|s| s.region == selected.region)
        .map_or(1, |s| s.accepted_dwell.saturating_add(1));
    Ok(TransitionState {
        region: selected.region,
        accepted_dwell,
    })
}

pub struct IncrementalTransitionRunner<'a> {
    compiled: &'a CompiledTransitions,
    runner: IncrementalPartitionRunner<'a>,
    state: Option<TransitionState>,
    last: Vec<f64>,
}
impl IncrementalTransitionRunner<'_> {
    pub fn state(&self) -> Option<TransitionState> {
        self.state
    }
    pub fn last_output(&self) -> Option<&[f64]> {
        self.state.map(|_| self.last.as_slice())
    }
    pub fn reset(&mut self) {
        self.state = None;
        self.runner.reset();
    }
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<(RegionSelection, RecomputeStats, &[f64]), TransitionRunError> {
        let (selected, output) = self
            .runner
            .prepare(input)
            .map_err(TransitionRunError::Partition)?;
        let next = next_state(self.compiled, self.state, &self.last, selected, output)?;
        // Commit the regional cache only after the sequence contract accepts.
        let (stats, output) = self.runner.commit(selected, input);
        self.last.copy_from_slice(output);
        self.state = Some(next);
        Ok((selected, stats, &self.last))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        relations::Algebra,
        semantic_optimizer::Weights,
        semantic_pipeline::{CoreLimits, PartitionOptions, compile_partitioned},
        semantic_profile::SemanticProfile,
        synthesis::{
            Request, Synthesis,
            constrained::Policy,
            tests::{CATALOG, PROFILE, RELATIONS, SLOTS},
        },
    };
    fn interval(a: f64, b: f64) -> Interval {
        Interval::new(a, b).unwrap()
    }
    #[test]
    fn faces_require_one_adjacent_axis_and_share_overlap() {
        let a = [interval(-1.0, 0.0), interval(-2.0, 1.0)];
        let b = [interval(0.0f64.next_up(), 1.0), interval(0.0, 2.0)];
        let f = face(3, 2, &b, &a).unwrap();
        assert_eq!((f.lower_region, f.upper_region, f.axis), (2, 3, 0));
        assert_eq!(f.lower_domain, [interval(0.0, 0.0), interval(0.0, 1.0)]);
        assert_eq!(
            f.upper_domain,
            [
                interval(f64::from_bits(1), f64::from_bits(1)),
                interval(0.0, 1.0)
            ]
        );
        assert!(face(0, 1, &a, &[b[0], interval(1.0f64.next_up(), 2.0)]).is_none());
        assert!(face(0, 1, &a, &[interval(0.5, 1.0), b[1]]).is_none());
    }
    pub(super) fn with_partition(test: impl FnOnce(CompiledPartition)) {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}slot extra Angle\nslot shared Angle\nrule forward Error target position -> difference cost 1\nrule reverse Error position target -> difference cost 2\nrule common Error extra position -> shared cost 1"),&algebra,&[&profile]).unwrap();
        let policy=Policy::parse("policy 1\nbudget work 2 scratch 16 steps 2\nresource forward work 1 scratch 8\nresource reverse work 1 scratch 8\nresource common work 1 scratch 8\nrange difference 0 1",&s).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let request = Request {
            available: &[id("target"), id("position"), id("extra")],
            goals: &[id("difference"), id("shared")],
            context: &[],
            budget: 10_000,
            max_states: 100,
        };
        let domain = [
            interval(-1.0, 1.0),
            interval(0.0, 0.0),
            interval(-100.0, 100.0),
        ];
        let plan = compile_partitioned(
            &policy,
            request,
            PartitionOptions {
                domain: &domain,
                axes: &[0],
                weights: Weights {
                    operations: 10,
                    checks: 1,
                    scratch_slots: 1,
                },
                limits: CoreLimits::default(),
                max_depth: 1,
                max_leaves: 2,
                work_budget: 30_000,
            },
        )
        .unwrap()
        .compiled
        .unwrap();
        test(plan);
    }
    #[test]
    fn identical_opaque_shared_expression_is_one_boundary_fact() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}slot extra Angle\nrule forward Error target position -> difference cost 1\nrule reverse Error position target -> difference cost 2\nrule common Spring gain extra -> spring cost 1"),&algebra,&[&profile]).unwrap();
        let policy=Policy::parse("policy 1\nbudget work 2 scratch 16 steps 2\nresource forward work 1 scratch 8\nresource reverse work 1 scratch 8\nresource common work 1 scratch 8\nrange difference 0 1",&s).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let request = Request {
            available: &[id("target"), id("position"), id("extra"), id("gain")],
            goals: &[id("difference"), id("spring")],
            context: &[algebra.id("Ready").unwrap()],
            budget: 10_000,
            max_states: 100,
        };
        let domain = [
            interval(-1.0, 1.0),
            interval(0.0, 0.0),
            interval(-100.0, 100.0),
            interval(-2.0, 2.0),
        ];
        let partition = PartitionOptions {
            domain: &domain,
            axes: &[0],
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
        let plan = compile_partitioned(&policy, request, partition)
            .unwrap()
            .compiled
            .unwrap();
        let report = analyze_boundaries(
            &plan,
            &[OutputLimit {
                output: 1,
                max_delta: 0.0,
            }],
            1000,
        )
        .unwrap();
        assert_eq!(report.status, BoundaryStatus::Proven);
        assert_eq!(
            report.faces[0].outputs[0].difference,
            Some(interval(0.0, 0.0))
        );
    }
    #[test]
    fn sequence_guards_are_atomic_and_reset_explicit() {
        with_partition(|plan| {
            let options = TransitionOptions {
                boundary_limits: &[
                    OutputLimit {
                        output: 0,
                        max_delta: f64::from_bits(1),
                    },
                    OutputLimit {
                        output: 1,
                        max_delta: 0.0,
                    },
                ],
                step_limits: &[
                    OutputLimit {
                        output: 0,
                        max_delta: 0.2,
                    },
                    OutputLimit {
                        output: 1,
                        max_delta: 0.1,
                    },
                ],
                adjacent_only: true,
                min_dwell: 2,
                boundary_work_budget: 1000,
            };
            let result = certify_transitions(plan, options).unwrap();
            assert_eq!(result.status, TransitionStatus::Compiled);
            let plan = result.compiled.unwrap();
            assert!(plan.adjacent(0, 1) && plan.adjacent(1, 0));
            assert!(!plan.adjacent(0, 0) && !plan.adjacent(0, usize::MAX));
            let mut run = plan.runner();
            assert!(run.last_output().is_none());
            assert_eq!(run.evaluate(&[-0.1, 0.0, 0.0]).unwrap().1, [0.1, 0.0]);
            assert_eq!(
                run.evaluate(&[0.1, 0.0, 0.0]).unwrap_err(),
                TransitionRunError::Dwell {
                    from: 0,
                    to: 1,
                    accepted: 1,
                    required: 2
                }
            );
            assert_eq!(
                run.state(),
                Some(TransitionState {
                    region: 0,
                    accepted_dwell: 1
                })
            );
            assert_eq!(run.last_output().unwrap(), [0.1, 0.0]);
            run.evaluate(&[-0.05, 0.0, 0.0]).unwrap();
            assert_eq!(run.evaluate(&[0.05, 0.0, 0.0]).unwrap().0.region, 1);
            let state = run.state();
            assert_eq!(
                run.evaluate(&[0.9, 0.0, 0.0]).unwrap_err(),
                TransitionRunError::StepDelta { output: 0 }
            );
            assert_eq!(
                run.evaluate(&[0.1, 0.0, 1.0]).unwrap_err(),
                TransitionRunError::StepDelta { output: 1 }
            );
            assert!(matches!(
                run.evaluate(&[2.0, 0.0, 0.0]),
                Err(TransitionRunError::Partition(_))
            ));
            assert_eq!(run.state(), state);
            assert_eq!(run.last_output().unwrap(), [0.05, 0.0]);
            run.evaluate(&[0.1, 0.0, 0.0]).unwrap();
            assert_eq!(run.evaluate(&[-0.1, 0.0, 0.0]).unwrap().0.region, 0);
            run.reset();
            assert!(run.state().is_none() && run.last_output().is_none());
            assert_eq!(run.evaluate(&[0.9, 0.0, 100.0]).unwrap().0.region, 1);
            let code = plan.emit_csharp();
            assert!(code.contains("private static class Partition"));
            assert!(code.contains("transition output delta 1"));
            assert!(code.contains("minimum region dwell"));
        });
        with_partition(|plan| {
            let result = certify_transitions(
                plan,
                TransitionOptions {
                    boundary_limits: &[OutputLimit {
                        output: 0,
                        max_delta: 0.0,
                    }],
                    step_limits: &[],
                    adjacent_only: false,
                    min_dwell: 0,
                    boundary_work_budget: 1000,
                },
            )
            .unwrap();
            assert_eq!(result.status, TransitionStatus::BoundaryUnproven);
            assert!(result.compiled.is_none());
        });
    }
    #[test]
    fn nonadjacent_switches_are_rejected_without_state_change() {
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}slot p1 Angle\nslot p2 Angle\nslot p3 Angle\nrule a Error target position -> difference cost 1\nrule b Error target p1 -> difference cost 1\nrule c Error target p2 -> difference cost 1\nrule d Error target p3 -> difference cost 1"),&algebra,&[&profile]).unwrap();
        let policy=Policy::parse("policy 1\nbudget work 1 scratch 8 steps 1\nresource a work 1 scratch 8\nresource b work 1 scratch 8\nresource c work 1 scratch 8\nresource d work 1 scratch 8\nrange difference 0 1",&s).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let request = Request {
            available: &[id("target"), id("position"), id("p1"), id("p2"), id("p3")],
            goals: &[id("difference")],
            context: &[],
            budget: 10_000,
            max_states: 100,
        };
        let domain = [
            interval(0.0, 4.0),
            interval(0.0, 0.0),
            interval(1.0, 1.0),
            interval(2.0, 2.0),
            interval(3.0, 3.0),
        ];
        let partition = PartitionOptions {
            domain: &domain,
            axes: &[0],
            weights: Weights {
                operations: 10,
                checks: 1,
                scratch_slots: 1,
            },
            limits: CoreLimits::default(),
            max_depth: 2,
            max_leaves: 4,
            work_budget: 30_000,
        };
        let options = TransitionOptions {
            boundary_limits: &[OutputLimit {
                output: 0,
                max_delta: 1.0,
            }],
            step_limits: &[],
            adjacent_only: true,
            min_dwell: 0,
            boundary_work_budget: 1000,
        };
        let result = compile_transitioned(&policy, request, partition, options).unwrap();
        assert_eq!(result.status, TransitionStatus::Compiled);
        assert!(result.partition.compiled.is_none());
        let plan = result.compiled.unwrap();
        assert_eq!(plan.boundary().faces.len(), 3);
        assert_eq!(plan.boundary().examined_pairs, 6);
        let mut run = plan.runner();
        let row = |x| [x, 0.0, 1.0, 2.0, 3.0];
        run.evaluate(&row(0.5)).unwrap();
        assert_eq!(
            run.evaluate(&row(3.5)).unwrap_err(),
            TransitionRunError::NonAdjacent { from: 0, to: 3 }
        );
        assert_eq!(run.state().unwrap().region, 0);
        for region in 1..4 {
            assert_eq!(
                run.evaluate(&row(region as f64 + 0.5)).unwrap().0.region,
                region
            );
        }
        let mut incremental = plan.incremental_runner();
        incremental.evaluate(&row(0.5)).unwrap();
        assert_eq!(
            incremental.evaluate(&row(3.5)).unwrap_err(),
            TransitionRunError::NonAdjacent { from: 0, to: 3 }
        );
        assert_eq!(incremental.state().unwrap().region, 0);
        for region in 1..4 {
            let (choice, stats, _) = incremental.evaluate(&row(region as f64 + 0.5)).unwrap();
            assert_eq!(choice.region, region);
            assert_eq!(stats.evaluated, 1); // rejected jump did not warm region 3
        }
        let failure = compile_transitioned(
            &policy,
            request,
            partition,
            TransitionOptions {
                boundary_work_budget: 1,
                ..options
            },
        )
        .unwrap();
        assert_eq!(failure.status, TransitionStatus::BoundaryBudgetExceeded);
        assert!(failure.compiled.is_none() && failure.partition.compiled.is_none());
    }
    #[test]
    fn boundary_proof_shares_computed_values_and_rejects_tighter_limit() {
        with_partition(|plan| {
            let limits = [
                OutputLimit {
                    output: 0,
                    max_delta: f64::from_bits(1),
                },
                OutputLimit {
                    output: 1,
                    max_delta: 0.0,
                },
            ];
            let report = analyze_boundaries(&plan, &limits, 1000).unwrap();
            assert_eq!(report.status, BoundaryStatus::Proven);
            assert_eq!(report.faces.len(), 1);
            let e = &report.faces[0].outputs;
            assert_eq!(
                e[0].difference,
                Some(interval(f64::from_bits(1), f64::from_bits(1)))
            );
            assert_eq!(e[1].difference, Some(interval(0.0, 0.0)));
            assert_eq!(
                analyze_boundaries(
                    &plan,
                    &[OutputLimit {
                        output: 0,
                        max_delta: 0.0
                    }],
                    1000
                )
                .unwrap()
                .status,
                BoundaryStatus::Unproven
            );
            assert_eq!(
                analyze_boundaries(&plan, &limits, report.work - 1)
                    .unwrap()
                    .status,
                BoundaryStatus::BudgetExceeded
            );
            assert_eq!(
                analyze_boundaries(&plan, &[limits[0], limits[0]], 1000).unwrap_err(),
                BoundaryError::DuplicateOutput(0)
            );
            assert_eq!(
                analyze_boundaries(
                    &plan,
                    &[OutputLimit {
                        output: 0,
                        max_delta: f64::NAN
                    }],
                    1000
                )
                .unwrap_err(),
                BoundaryError::InvalidDelta(0)
            );
        });
    }
}
