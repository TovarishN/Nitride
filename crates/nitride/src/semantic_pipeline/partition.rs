//! Deterministic disjoint binary64 domain partitioning. Bounds are finite;
//! numerical zero (either sign) belongs to one region, not two.
use super::Interval;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DomainSplit {
    /// Index in the request's available input ABI.
    pub axis: usize,
    /// Left child owns all values <= threshold. Right starts at next_up.
    pub threshold: f64,
}

fn bisect(interval: Interval) -> Option<(Interval, Interval)> {
    let (lo, hi) = (interval.min(), interval.max());
    if lo == hi {
        return None;
    }
    let width = hi - lo;
    let midpoint = if width.is_finite() {
        lo + width * 0.5
    } else {
        lo * 0.5 + hi * 0.5
    };
    // Midpoint can round to the upper endpoint (adjacent floats), or to
    // either endpoint at subnormal precision. Always make strict progress.
    let cut = if midpoint >= hi { lo } else { midpoint.max(lo) };
    Some((
        Interval::new(lo, cut).expect("finite lower child"),
        Interval::new(cut.next_up(), hi).expect("next representable upper child"),
    ))
}

/// Explicit split-axis order, cycled by tree depth; singleton axes skipped.
/// No comparison of magnitudes across unlike nominal units.
fn split_domain(
    domain: &[Interval],
    axes: &[usize],
    depth: usize,
) -> Option<(DomainSplit, Vec<Interval>, Vec<Interval>)> {
    for offset in 0..axes.len() {
        let axis = axes[(depth + offset) % axes.len()];
        if let Some(split) = split_axis(domain, axis) {
            return Some(split);
        }
    }
    None
}

pub(super) fn split_axis(
    domain: &[Interval],
    axis: usize,
) -> Option<(DomainSplit, Vec<Interval>, Vec<Interval>)> {
    let (lower, upper) = bisect(domain[axis])?;
    let mut left = domain.to_vec();
    let mut right = domain.to_vec();
    left[axis] = lower;
    right[axis] = upper;
    Some((
        DomainSplit {
            axis,
            threshold: lower.max(),
        },
        left,
        right,
    ))
}

const MAX_LEAVES: usize = 64;
const MAX_DEPTH: usize = 32;
const MAX_WORK: usize = 10_000_000;

use super::{
    CompileError, CompileStatus, CompiledPolicy, CoreLimits, IncrementalPipelineRunner,
    JointOptions, PipelineRunner, compile_joint,
};
use crate::{
    semantic_optimizer::{RecomputeStats, Variant, Weights},
    synthesis::{
        Request, SearchLimit, SlotId,
        constrained::{Policy, PolicyRequest, PolicyRunError, ProofRejections, RankingStats},
    },
};

/// Regional compilation is proof-only. The ordinary request budget/state
/// limit apply per cell; the aggregate work budget is shared by the tree.
#[derive(Clone, Copy, Debug)]
pub struct PartitionOptions<'a> {
    pub domain: &'a [Interval],
    pub axes: &'a [usize],
    pub weights: Weights,
    pub limits: CoreLimits,
    pub max_depth: usize,
    pub max_leaves: usize,
    pub work_budget: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionError {
    Compile(CompileError),
    InvalidLimits,
    InvalidAxis(usize),
    DuplicateAxis(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionStatus {
    Complete,
    Uncovered,
    PartitionLimitExceeded,
    BudgetExceeded,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionFailureReason {
    NoFurtherSplit,
    UnconfirmedCertificate,
    DepthLimit,
    LeafLimit,
    GlobalWork,
    CellWork,
    CellStates,
}
#[derive(Clone, Debug)]
pub struct PartitionFailure {
    pub reason: PartitionFailureReason,
    pub domain: Vec<Interval>,
    pub depth: usize,
    /// None means exhausted before calling the regional compiler.
    pub cell_status: Option<CompileStatus>,
}
#[derive(Clone, Debug)]
pub struct CellAttempt {
    pub domain: Vec<Interval>,
    pub depth: usize,
    pub status: CompileStatus,
    pub examined: usize,
    pub states: usize,
    pub proof_rejections: Option<ProofRejections>,
    pub ranking: Option<RankingStats>,
    pub selected_cost: Option<u64>,
    pub split: Option<DomainSplit>,
}
#[derive(Debug)]
pub struct PartitionResult {
    pub status: PartitionStatus,
    /// One unit per entered cell plus all charged regional search work.
    pub work: usize,
    pub attempts: Vec<CellAttempt>,
    pub failure: Option<PartitionFailure>,
    /// Only published when every root input is covered by certified leaves.
    pub compiled: Option<CompiledPartition>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PartitionNode {
    Split {
        split: DomainSplit,
        left: Box<PartitionNode>,
        right: Box<PartitionNode>,
    },
    Leaf {
        region: usize,
    },
}
impl PartitionNode {
    fn emit_dispatch(&self, code: &mut String, depth: usize) {
        use std::fmt::Write as _;
        let pad = "    ".repeat(depth);
        match self {
            Self::Leaf { region } => writeln!(
                code,
                "{pad}return ({region}, Region{region}.Evaluate(input, output));"
            )
            .unwrap(),
            Self::Split { split, left, right } => {
                writeln!(
                    code,
                    "{pad}if (input[{}] <= {}) {{",
                    split.axis,
                    literal(split.threshold)
                )
                .unwrap();
                left.emit_dispatch(code, depth + 1);
                writeln!(code, "{pad}}} else {{").unwrap();
                right.emit_dispatch(code, depth + 1);
                writeln!(code, "{pad}}}").unwrap();
            }
        }
    }
    fn select(&self, input: &[f64]) -> usize {
        let mut node = self;
        loop {
            match node {
                Self::Leaf { region } => return *region,
                Self::Split { split, left, right } => {
                    node = if input[split.axis] <= split.threshold {
                        left
                    } else {
                        right
                    };
                }
            }
        }
    }
}

fn literal(value: f64) -> String {
    format!(
        "BitConverter.Int64BitsToDouble(unchecked((long)0x{:016X}UL))",
        value.to_bits()
    )
}

#[derive(Debug)]
pub struct CompiledPartition {
    domain: Vec<Interval>,
    inputs: Vec<SlotId>,
    output_count: usize,
    tree: PartitionNode,
    regions: Vec<CompiledPolicy>,
}
impl CompiledPartition {
    pub(super) fn from_regions(
        domain: Vec<Interval>,
        inputs: Vec<SlotId>,
        output_count: usize,
        tree: PartitionNode,
        regions: Vec<CompiledPolicy>,
    ) -> Self {
        Self {
            domain,
            inputs,
            output_count,
            tree,
            regions,
        }
    }
    pub fn domain(&self) -> &[Interval] {
        &self.domain
    }
    pub fn inputs(&self) -> &[SlotId] {
        &self.inputs
    }
    pub fn output_count(&self) -> usize {
        self.output_count
    }
    pub fn tree(&self) -> &PartitionNode {
        &self.tree
    }
    /// Region ID is the stable index in this slice (left-first DFS order).
    /// Each leaf retains the complete independently checked certificate.
    pub fn regions(&self) -> &[CompiledPolicy] {
        &self.regions
    }
    /// Standalone C# entry point returns (region, variant). Every region is
    /// private and uses its checked unified wrapper. Outside-domain inputs
    /// are rejected rather than sent to an arbitrary leaf.
    pub fn emit_csharp(&self) -> String {
        let mut code =
            String::from("// Nitride adaptive certified domain partition.\nusing System;\n");
        code.push_str(&self.emit_partition_class("public static class NitridePartitionedPlan"));
        code
    }
    pub(super) fn emit_partition_class(&self, declaration: &str) -> String {
        use std::fmt::Write as _;
        let mut code = format!(
            "{declaration} {{\n    public static (int Region, int Variant) Evaluate(ReadOnlySpan<double> input, Span<double> output) {{\n"
        );
        writeln!(code,"        if (input.Length != {} || output.Length != {}) throw new ArgumentException(\"span length mismatch\");",self.inputs.len(),self.output_count).unwrap();
        for (index, slot) in self.inputs.iter().enumerate() {
            writeln!(code,"        if (!double.IsFinite(input[{index}])) throw new ArithmeticException(\"nonfinite input slot {}\");",slot.0).unwrap();
        }
        for (index, (slot, bound)) in self.inputs.iter().zip(&self.domain).enumerate() {
            writeln!(code,"        if (input[{index}] < {} || input[{index}] > {}) throw new ArgumentOutOfRangeException(\"input\", \"outside certified domain slot {}\");",literal(bound.min()),literal(bound.max()),slot.0).unwrap();
        }
        self.tree.emit_dispatch(&mut code, 2);
        code.push_str("    }\n");
        for (region, compiled) in self.regions.iter().enumerate() {
            code.push_str(
                &compiled
                    .emit_policy_class(
                        compiled.preferred(),
                        &format!("private static class Region{region}"),
                    )
                    .expect("certified region"),
            );
        }
        code.push_str("}\n");
        code
    }
    pub fn incremental_runner(&self) -> IncrementalPartitionRunner<'_> {
        IncrementalPartitionRunner {
            compiled: self,
            runners: self
                .regions
                .iter()
                .map(CompiledPolicy::incremental_runner)
                .collect(),
        }
    }
    pub fn runner(&self) -> PartitionRunner<'_> {
        PartitionRunner {
            compiled: self,
            runners: self.regions.iter().map(CompiledPolicy::runner).collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionSelection {
    pub region: usize,
    pub variant: Variant,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionRunError {
    InputCount {
        expected: usize,
        actual: usize,
    },
    NonfiniteInput {
        slot: SlotId,
    },
    OutsideDomain {
        slot: SlotId,
    },
    Region {
        region: usize,
        error: PolicyRunError,
    },
}
pub struct PartitionRunner<'a> {
    compiled: &'a CompiledPartition,
    runners: Vec<PipelineRunner<'a>>,
}
impl PartitionRunner<'_> {
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<(RegionSelection, &[f64]), PartitionRunError> {
        let region = self.compiled.select_region(input)?;
        let (variant, out) = self.runners[region]
            .evaluate(input)
            .map_err(|error| PartitionRunError::Region { region, error })?;
        Ok((RegionSelection { region, variant }, out))
    }
}

impl CompiledPartition {
    pub(super) fn select_region(&self, input: &[f64]) -> Result<usize, PartitionRunError> {
        let plan = self;
        if input.len() != plan.inputs.len() {
            return Err(PartitionRunError::InputCount {
                expected: plan.inputs.len(),
                actual: input.len(),
            });
        }
        for (&slot, &value) in plan.inputs.iter().zip(input) {
            if !value.is_finite() {
                return Err(PartitionRunError::NonfiniteInput { slot });
            }
        }
        for ((&slot, &value), &bound) in plan.inputs.iter().zip(input).zip(&plan.domain) {
            if !bound.contains(value) {
                return Err(PartitionRunError::OutsideDomain { slot });
            }
        }
        Ok(plan.tree.select(input))
    }
}

pub struct IncrementalPartitionRunner<'a> {
    compiled: &'a CompiledPartition,
    runners: Vec<IncrementalPipelineRunner<'a>>,
}
impl IncrementalPartitionRunner<'_> {
    pub(super) fn prepare(
        &mut self,
        input: &[f64],
    ) -> Result<(RegionSelection, &[f64]), PartitionRunError> {
        let region = self.compiled.select_region(input)?;
        let (variant, out) = self.runners[region]
            .prepare(input)
            .map_err(|error| PartitionRunError::Region { region, error })?;
        Ok((RegionSelection { region, variant }, out))
    }
    pub(super) fn commit(
        &mut self,
        selected: RegionSelection,
        input: &[f64],
    ) -> (RecomputeStats, &[f64]) {
        self.runners[selected.region].commit(selected.variant, input)
    }
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<(RegionSelection, RecomputeStats, &[f64]), PartitionRunError> {
        let (selected, _) = self.prepare(input)?;
        let (stats, out) = self.commit(selected, input);
        Ok((selected, stats, out))
    }
    pub fn reset(&mut self) {
        for runner in &mut self.runners {
            runner.reset();
        }
    }
}

/// Greedy bounded refinement: stop at a cell as soon as its joint search
/// produces a certified preferred core. Split only an exhaustively failed
/// cell, never an interrupted search. No optimization over partition trees.
pub fn compile_partitioned(
    policy: &Policy<'_, '_>,
    request: Request<'_>,
    options: PartitionOptions<'_>,
) -> Result<PartitionResult, PartitionError> {
    validate_partition_request(policy, request, options)?;
    let mut build = Builder {
        request,
        options,
        work: 0,
        leaf_slots: 1,
        attempts: vec![],
        regions: vec![],
    };
    let (status, failure, compiled) = match build.cell(policy, options.domain.to_vec(), 0) {
        Ok(tree) => (
            PartitionStatus::Complete,
            None,
            Some(CompiledPartition {
                domain: options.domain.to_vec(),
                inputs: request.available.to_vec(),
                output_count: request.goals.len(),
                tree,
                regions: build.regions,
            }),
        ),
        Err(BuildError::Compile(error)) => return Err(PartitionError::Compile(error)),
        Err(BuildError::Failure(failure)) => {
            let status = match failure.reason {
                PartitionFailureReason::NoFurtherSplit
                | PartitionFailureReason::UnconfirmedCertificate => PartitionStatus::Uncovered,
                PartitionFailureReason::DepthLimit | PartitionFailureReason::LeafLimit => {
                    PartitionStatus::PartitionLimitExceeded
                }
                _ => PartitionStatus::BudgetExceeded,
            };
            (status, Some(failure), None)
        }
    };
    Ok(PartitionResult {
        status,
        work: build.work,
        attempts: build.attempts,
        failure,
        compiled,
    })
}

pub(super) fn validate_partition_request(
    policy: &Policy<'_, '_>,
    request: Request<'_>,
    options: PartitionOptions<'_>,
) -> Result<(), PartitionError> {
    if options.max_depth > MAX_DEPTH
        || !(1..=MAX_LEAVES).contains(&options.max_leaves)
        || !(1..=MAX_WORK).contains(&options.work_budget)
    {
        return Err(PartitionError::InvalidLimits);
    }
    super::validate_domain(
        PolicyRequest {
            search: request,
            samples: &[],
        },
        options.domain,
    )
    .map_err(PartitionError::Compile)?;
    // Validate the original request before reducing a cell's budget.
    policy
        .validate_search_request(request)
        .map_err(|e| PartitionError::Compile(CompileError::Search(e)))?;
    let mut seen = vec![false; options.domain.len()];
    for &axis in options.axes {
        let Some(seen) = seen.get_mut(axis) else {
            return Err(PartitionError::InvalidAxis(axis));
        };
        if *seen {
            return Err(PartitionError::DuplicateAxis(axis));
        }
        *seen = true;
    }
    Ok(())
}

struct Builder<'a, 'b> {
    request: Request<'a>,
    options: PartitionOptions<'b>,
    work: usize,
    leaf_slots: usize,
    attempts: Vec<CellAttempt>,
    regions: Vec<CompiledPolicy>,
}
enum BuildError {
    Compile(CompileError),
    Failure(PartitionFailure),
}
impl Builder<'_, '_> {
    fn cell(
        &mut self,
        policy: &Policy<'_, '_>,
        domain: Vec<Interval>,
        depth: usize,
    ) -> Result<PartitionNode, BuildError> {
        let failure = |reason, cell_status| {
            BuildError::Failure(PartitionFailure {
                reason,
                domain: domain.clone(),
                depth,
                cell_status,
            })
        };
        if self.work == self.options.work_budget {
            return Err(failure(PartitionFailureReason::GlobalWork, None));
        }
        self.work += 1;
        let remaining = self.options.work_budget - self.work;
        if remaining == 0 {
            return Err(failure(PartitionFailureReason::GlobalWork, None));
        }
        let budget = remaining.min(self.request.budget);
        let result = compile_joint(
            policy,
            PolicyRequest {
                search: Request {
                    budget,
                    ..self.request
                },
                samples: &[],
            },
            JointOptions {
                domain: &domain,
                weights: self.options.weights,
                limits: self.options.limits,
            },
        )
        .map_err(BuildError::Compile)?;
        self.work += result.search.examined;
        let status = result.status;
        let attempt = self.attempts.len();
        self.attempts.push(CellAttempt {
            domain: domain.clone(),
            depth,
            status,
            examined: result.search.examined,
            states: result.search.states,
            proof_rejections: result.proof_rejections,
            ranking: result.ranking,
            selected_cost: result
                .compiled
                .as_ref()
                .map(|p| p.selected_policy().plan().cost()),
            split: None,
        });
        if let Some(compiled) = result.compiled {
            if !compiled.certificate().all_proven() {
                return Err(failure(
                    PartitionFailureReason::UnconfirmedCertificate,
                    Some(status),
                ));
            }
            let region = self.regions.len();
            self.regions.push(compiled);
            return Ok(PartitionNode::Leaf { region });
        }
        if status == CompileStatus::BudgetExceeded {
            let reason = match result.search.exhaustion {
                Some(SearchLimit::States) => PartitionFailureReason::CellStates,
                _ if self.work == self.options.work_budget => PartitionFailureReason::GlobalWork,
                _ => PartitionFailureReason::CellWork,
            };
            return Err(failure(reason, Some(status)));
        }
        if !matches!(
            status,
            CompileStatus::NoCertifiedPlan | CompileStatus::NoOptimizedPlan
        ) {
            return Err(failure(
                PartitionFailureReason::UnconfirmedCertificate,
                Some(status),
            ));
        }
        let Some((split, left, right)) = split_domain(&domain, self.options.axes, depth) else {
            return Err(failure(
                PartitionFailureReason::NoFurtherSplit,
                Some(status),
            ));
        };
        if depth == self.options.max_depth {
            return Err(failure(PartitionFailureReason::DepthLimit, Some(status)));
        }
        if self.leaf_slots == self.options.max_leaves {
            return Err(failure(PartitionFailureReason::LeafLimit, Some(status)));
        }
        self.leaf_slots += 1;
        self.attempts[attempt].split = Some(split);
        let left = Box::new(self.cell(policy, left, depth + 1)?);
        let right = Box::new(self.cell(policy, right, depth + 1)?);
        Ok(PartitionNode::Split { split, left, right })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn interval(lo: f64, hi: f64) -> Interval {
        Interval::new(lo, hi).unwrap()
    }
    #[test]
    fn multi_level_refinement_and_root_success() {
        use crate::{
            relations::Algebra,
            semantic_profile::SemanticProfile,
            synthesis::{
                Synthesis,
                tests::{CATALOG, PROFILE, RELATIONS, SLOTS},
            },
        };
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}slot p1 Angle\nslot p2 Angle\nslot p3 Angle\nrule a Error target position -> difference cost 1\nrule b Error target p1 -> difference cost 1\nrule c Error target p2 -> difference cost 1\nrule d Error target p3 -> difference cost 1"),&algebra,&[&profile]).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let policy=Policy::parse("policy 1\nbudget work 1 scratch 8 steps 1\nresource a work 1 scratch 8\nresource b work 1 scratch 8\nresource c work 1 scratch 8\nresource d work 1 scratch 8\nrange difference 0 1",&s).unwrap();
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
        let options = PartitionOptions {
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
        let result = compile_partitioned(&policy, request, options).unwrap();
        assert_eq!(result.status, PartitionStatus::Complete);
        assert_eq!(result.attempts.len(), 7);
        let plan = result.compiled.unwrap();
        assert_eq!(plan.regions().len(), 4);
        let mut runner = plan.runner();
        for (region, lo) in [0.0f64, 1.0, 2.0, 3.0].into_iter().enumerate() {
            for x in [lo.next_up(), lo + 0.5, lo + 1.0] {
                let (selected, out) = runner.evaluate(&[x, 0.0, 1.0, 2.0, 3.0]).unwrap();
                assert_eq!(selected.region, region);
                assert_eq!(out[0].to_bits(), (x - lo).to_bits());
            }
        }
        let mut narrow = domain;
        narrow[0] = interval(0.0, 1.0);
        let single = compile_partitioned(
            &policy,
            request,
            PartitionOptions {
                domain: &narrow,
                axes: &[],
                max_depth: 0,
                max_leaves: 1,
                ..options
            },
        )
        .unwrap();
        assert_eq!(single.attempts.len(), 1);
        assert_eq!(
            single.compiled.unwrap().tree(),
            &PartitionNode::Leaf { region: 0 }
        );
        for (axes, error) in [
            (&[5][..], PartitionError::InvalidAxis(5)),
            (&[0, 0][..], PartitionError::DuplicateAxis(0)),
        ] {
            assert_eq!(
                compile_partitioned(&policy, request, PartitionOptions { axes, ..options })
                    .unwrap_err(),
                error
            );
        }
    }

    #[test]
    fn regional_strategies_cover_exact_boundary_and_withhold_partial_results() {
        use crate::{
            relations::Algebra,
            semantic_profile::SemanticProfile,
            synthesis::{
                Synthesis,
                tests::{CATALOG, PROFILE, RELATIONS, SLOTS},
            },
        };
        let algebra = Algebra::parse(RELATIONS, &[&CATALOG]).unwrap();
        let profile = SemanticProfile::parse(PROFILE, &CATALOG).unwrap();
        let s=Synthesis::parse(&format!("{SLOTS}rule forward Error target position -> difference cost 1\nrule reverse Error position target -> difference cost 2"),&algebra,&[&profile]).unwrap();
        let id = |name| s.slot_id(name).unwrap();
        let policy_source = "policy 1\nbudget work 1 scratch 8 steps 1\nresource forward work 1 scratch 8\nresource reverse work 1 scratch 8\n";
        let policy = Policy::parse(&format!("{policy_source}range difference 0 1"), &s).unwrap();
        let request = Request {
            available: &[id("target"), id("position")],
            goals: &[id("difference")],
            context: &[],
            budget: 10_000,
            max_states: 100,
        };
        let domain = [interval(-1.0, 1.0), interval(0.0, 0.0)];
        let options = PartitionOptions {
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
        let result = compile_partitioned(&policy, request, options).unwrap();
        assert_eq!(result.status, PartitionStatus::Complete);
        assert_eq!(result.attempts.len(), 3);
        assert_eq!(result.attempts[0].status, CompileStatus::NoCertifiedPlan);
        assert_eq!(
            result.work,
            result
                .attempts
                .iter()
                .map(|a| 1 + a.examined)
                .sum::<usize>()
        );
        let plan = result.compiled.unwrap();
        assert_eq!(plan.regions().len(), 2);
        assert_eq!(plan.regions()[0].selected_policy().plan().cost(), 2);
        assert_eq!(plan.regions()[1].selected_policy().plan().cost(), 1);
        assert_eq!(
            plan.regions()[1].certificate().domain()[0].min(),
            0.0f64.next_up()
        );
        let mut runner = plan.runner();
        for target in [-1.0, -0.5, -0.0, 0.0, 0.0f64.next_up(), 0.5, 1.0] {
            for position in [-0.0, 0.0] {
                let (selected, out) = runner.evaluate(&[target, position]).unwrap();
                let (region, expected) = if target <= 0.0 {
                    (0, position - target)
                } else {
                    (1, target - position)
                };
                assert_eq!(selected.region, region);
                assert_eq!(out[0].to_bits(), expected.to_bits());
            }
        }
        assert_eq!(
            runner.evaluate(&[2.0, 0.0]).unwrap_err(),
            PartitionRunError::OutsideDomain { slot: id("target") }
        );
        assert_eq!(
            runner.evaluate(&[2.0, f64::NAN]).unwrap_err(),
            PartitionRunError::NonfiniteInput {
                slot: id("position")
            }
        );
        assert_eq!(
            runner.evaluate(&[0.0]).unwrap_err(),
            PartitionRunError::InputCount {
                expected: 2,
                actual: 1
            }
        );
        let code = plan.emit_csharp();
        assert!(code.contains("private static class Region0"));
        assert!(code.contains("private static class Region1"));
        assert!(code.contains("return (0, Region0.Evaluate"));
        assert!(code.contains("return (1, Region1.Evaluate"));
        let again = compile_partitioned(&policy, request, options).unwrap();
        assert_eq!(again.work, result.work);
        assert_eq!(again.compiled.unwrap().emit_csharp(), code);
        for (options, reason) in [
            (
                PartitionOptions {
                    axes: &[],
                    ..options
                },
                PartitionFailureReason::NoFurtherSplit,
            ),
            (
                PartitionOptions {
                    max_depth: 0,
                    ..options
                },
                PartitionFailureReason::DepthLimit,
            ),
            (
                PartitionOptions {
                    max_leaves: 1,
                    ..options
                },
                PartitionFailureReason::LeafLimit,
            ),
            (
                PartitionOptions {
                    work_budget: result.work - 1,
                    ..options
                },
                PartitionFailureReason::GlobalWork,
            ),
        ] {
            let result = compile_partitioned(&policy, request, options).unwrap();
            assert!(result.compiled.is_none());
            assert_eq!(result.failure.unwrap().reason, reason);
            if reason == PartitionFailureReason::GlobalWork {
                assert!(
                    result
                        .attempts
                        .iter()
                        .any(|a| a.status == CompileStatus::Compiled)
                );
            }
        }
        for (request, reason) in [
            (
                Request {
                    budget: 1,
                    ..request
                },
                PartitionFailureReason::CellWork,
            ),
            (
                Request {
                    max_states: 1,
                    ..request
                },
                PartitionFailureReason::CellStates,
            ),
        ] {
            let result = compile_partitioned(&policy, request, options).unwrap();
            assert!(result.compiled.is_none());
            assert_eq!(result.failure.unwrap().reason, reason);
        }
        let no_core = compile_partitioned(
            &policy,
            request,
            PartitionOptions {
                limits: CoreLimits {
                    operations: Some(0),
                    ..CoreLimits::default()
                },
                ..options
            },
        )
        .unwrap();
        assert!(no_core.compiled.is_none());
        assert_eq!(no_core.attempts[1].status, CompileStatus::NoOptimizedPlan);
        let one = Policy::parse(&format!("{policy_source}range difference 0 0"), &s).unwrap();
        assert_eq!(
            compile_partitioned(&one, request, options).unwrap().status,
            PartitionStatus::PartitionLimitExceeded
        );
        // An impossible right cell cannot cause a previously certified left
        // cell to be published as a partial executable.
        let s = Synthesis::parse(
            &format!("{SLOTS}rule reverse Error position target -> difference cost 2"),
            &algebra,
            &[&profile],
        )
        .unwrap();
        let policy=Policy::parse("policy 1\nbudget work 1 scratch 8 steps 1\nresource reverse work 1 scratch 8\nrange difference 0 1",&s).unwrap();
        let partial = compile_partitioned(&policy, request, options).unwrap();
        assert!(partial.compiled.is_none());
        assert_eq!(partial.attempts[1].status, CompileStatus::Compiled);
        assert_eq!(partial.attempts[2].status, CompileStatus::NoCertifiedPlan);
    }
    #[test]
    fn exact_cover_at_extremes_adjacent_and_signed_zero() {
        let tiny = f64::from_bits(1);
        for (lo, hi) in [
            (-f64::MAX, f64::MAX),
            (-f64::MAX, -f64::MAX.next_down()),
            (-tiny, tiny),
            (-tiny, 0.0),
            (-0.0, tiny),
            (0.0, tiny),
            (1.0, 1.0f64.next_up()),
            (-1.0, -1.0f64.next_up()),
            (f64::MAX.next_down(), f64::MAX),
        ] {
            let (lo, hi) = (lo.min(hi), lo.max(hi));
            if lo == hi {
                continue;
            }
            let (left, right) = bisect(interval(lo, hi)).unwrap();
            assert_eq!(left.min(), lo);
            assert_eq!(right.max(), hi);
            assert_eq!(left.max().next_up(), right.min());
            assert!(left.max() < right.min());
            for value in [lo, hi, left.max(), right.min(), -0.0, 0.0] {
                assert_eq!(
                    usize::from(left.contains(value)) + usize::from(right.contains(value)),
                    usize::from(interval(lo, hi).contains(value))
                );
            }
        }
        assert!(bisect(interval(-0.0, 0.0)).is_none());
    }
    #[test]
    fn sampled_bit_patterns_always_split_without_gap() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            f64::from_bits(seed)
        };
        for _ in 0..8192 {
            let (a, b) = (next(), next());
            if !a.is_finite() || !b.is_finite() || a == b {
                continue;
            }
            let root = interval(a.min(b), a.max(b));
            let (left, right) = bisect(root).unwrap();
            for x in [a, b, next(), left.max(), right.min()] {
                assert_eq!(
                    usize::from(left.contains(x)) + usize::from(right.contains(x)),
                    usize::from(root.contains(x))
                );
            }
            assert_eq!(left.max().next_up(), right.min());
        }
    }
    #[test]
    fn axes_cycle_without_splitting_singletons() {
        let root = [
            interval(0.0, 0.0),
            interval(-1.0, 1.0),
            interval(10.0, 20.0),
        ];
        let (split, left, right) = split_domain(&root, &[0, 2, 1], 0).unwrap();
        assert_eq!(
            split,
            DomainSplit {
                axis: 2,
                threshold: 15.0
            }
        );
        assert_eq!(left[1], root[1]);
        assert_eq!(right[0], root[0]);
        assert_eq!(split_domain(&root, &[0, 2, 1], 2).unwrap().0.axis, 1);
        assert!(split_domain(&root, &[], 0).is_none());
        assert!(split_domain(&root, &[0], 0).is_none());
    }
}
