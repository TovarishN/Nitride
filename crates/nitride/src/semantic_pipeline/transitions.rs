//! Boundary contracts for disjoint certified numerical regions. This proves
//! adjacent representable row pairs, not real-number continuity or arbitrary
//! stateful controller stability.
use super::{CompiledPartition, Interval, Lowered};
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
fn face(a_id: usize, b_id: usize, a: &[Interval], b: &[Interval]) -> Option<BoundaryFace> {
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
            let mut evidence = BoundaryEvidence {
                face,
                outputs: vec![],
                unknown: None,
            };
            if !limits.is_empty() {
                let work = 1 + lower.nodes.len() + upper.nodes.len() + limits.len();
                if result.work + work > budget {
                    result.status = BoundaryStatus::BudgetExceeded;
                    return Ok(result);
                }
                result.work += work;
                let facts = prove_face(&evidence.face, lower, upper);
                if let Err(unknown) = &facts {
                    evidence.unknown = Some(*unknown);
                }
                for limit in limits {
                    let difference = facts.as_ref().ok().and_then(|(left, right)| {
                        right[limit.output].difference(left[limit.output])
                    });
                    let required = Interval::new(-limit.max_delta, limit.max_delta).unwrap();
                    let proven = difference.is_some_and(|d| required.encloses(d));
                    if !proven {
                        result.status = BoundaryStatus::Unproven;
                    }
                    evidence.outputs.push(BoundaryOutputEvidence {
                        output: limit.output,
                        role: plan.regions()[a].selected_policy().plan().outputs()[limit.output],
                        difference,
                        max_delta: limit.max_delta,
                        proven,
                    });
                }
            }
            result.faces.push(evidence);
        }
    }
    Ok(result)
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
