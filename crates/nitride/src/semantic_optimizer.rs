//! Domain-certified optimization of the checked finite-f64 numeric plan.
//! Numeric intervals enclose values, not signed-zero bit patterns. Only
//! bit-preserving transformations use them as guards, never reassociation.
use crate::{
    numeric::{Instruction, Intrinsic, Node as NumericNode},
    semantic_graph::{Graph, TermId},
};

pub(crate) mod correlation;
use correlation::Fact;

const MAX_TERMS: usize = 4096;

/// Closed interval of finite IEEE binary64 values, including either signed
/// zero whenever zero is contained.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    min: f64,
    max: f64,
}
impl Interval {
    pub fn new(min: f64, max: f64) -> Option<Self> {
        (min.is_finite() && max.is_finite() && min <= max).then_some(Self { min, max })
    }
    pub fn min(self) -> f64 {
        self.min
    }
    pub fn max(self) -> f64 {
        self.max
    }
    pub fn contains(self, value: f64) -> bool {
        value.is_finite() && value >= self.min && value <= self.max
    }
    pub fn encloses(self, other: Self) -> bool {
        self.min <= other.min && self.max >= other.max
    }

    fn singleton(value: f64) -> Option<Self> {
        Self::new(value, value)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofError {
    InputCount { expected: usize, actual: usize },
    TermLimit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownReason {
    NonfiniteConstant,
    UnknownOperand,
    PossibleZeroDivisor,
    PossibleNonfiniteResult,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unknown {
    pub term: TermId,
    pub span: [u32; 2],
    pub reason: UnknownReason,
}
#[derive(Clone, Debug)]
pub struct RangeProof {
    domain: Vec<Interval>,
    bounds: Vec<Option<Interval>>,
    facts: Vec<Option<Fact>>,
    outputs: Vec<TermId>,
    unknown: Vec<Unknown>,
}
impl RangeProof {
    pub fn domain(&self) -> &[Interval] {
        &self.domain
    }
    pub fn bounds(&self) -> &[Option<Interval>] {
        &self.bounds
    }
    pub fn unknown(&self) -> &[Unknown] {
        &self.unknown
    }
    pub fn all_finite(&self) -> bool {
        self.unknown.is_empty()
    }
    pub fn output_bound(&self, output: usize) -> Option<Interval> {
        self.outputs.get(output).and_then(|&id| self.bounds[id])
    }
    /// Enclosure of the rounded difference of two finite terms, retaining
    /// shared dependencies. None means proof unavailable, not inequality.
    pub fn difference_bound(&self, left: TermId, right: TermId) -> Option<Interval> {
        self.facts
            .get(left)
            .copied()
            .flatten()?
            .difference(self.facts.get(right).copied().flatten()?)
    }
    pub fn output_difference_bound(&self, left: usize, right: usize) -> Option<Interval> {
        self.difference_bound(*self.outputs.get(left)?, *self.outputs.get(right)?)
    }
    /// Certifies successful finite execution AND enclosure of one output over
    /// the entire domain, not merely a bound on successful executions.
    pub fn proves_output(&self, output: usize, required: Interval) -> bool {
        self.all_finite()
            && self
                .output_bound(output)
                .is_some_and(|b| required.encloses(b))
    }
}

/// Transfer for correctly rounded IEEE f64 operations. Each operation is
/// monotone in each operand on the relevant sign region; finite extrema of
/// add/sub/mul/div arise at corners (divisor must exclude zero). Evaluating
/// corners in the *same* rounding mode encloses every rounded binary64 result.
/// No real-number/fast-math assumptions, no correlation inference.
pub(crate) fn transfer(op: Intrinsic, a: Interval, b: Interval) -> Result<Interval, UnknownReason> {
    if op == Intrinsic::Div && b.min <= 0.0 && b.max >= 0.0 {
        return Err(UnknownReason::PossibleZeroDivisor);
    }
    let corners = [
        op.apply(a.min, b.min),
        op.apply(a.min, b.max),
        op.apply(a.max, b.min),
        op.apply(a.max, b.max),
    ];
    if corners.iter().any(|v| !v.is_finite()) {
        return Err(UnknownReason::PossibleNonfiniteResult);
    }
    let min = corners.iter().copied().fold(f64::INFINITY, f64::min);
    let max = corners.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Ok(Interval { min, max })
}

/// Analyze every checked instruction, even unused computations. A missing
/// interval is unknown, never evidence that a computation is safe to remove.
/// Existing certified folds/aliases retain checked numeric behavior.
pub fn prove_ranges(graph: &Graph, domain: &[Interval]) -> Result<RangeProof, ProofError> {
    prove_numeric_ranges(
        graph.plan().nodes(),
        graph.outputs(),
        graph.inputs().len(),
        domain,
    )
}

/// Internal trusted adapter: nodes are validated, topologically ordered
/// numeric instructions with valid operand/slot IDs.
pub(crate) fn prove_numeric_ranges(
    nodes: &[NumericNode],
    outputs: &[TermId],
    input_count: usize,
    domain: &[Interval],
) -> Result<RangeProof, ProofError> {
    if input_count != domain.len() {
        return Err(ProofError::InputCount {
            expected: input_count,
            actual: domain.len(),
        });
    }
    if nodes.len() > MAX_TERMS || outputs.len() > MAX_TERMS {
        return Err(ProofError::TermLimit);
    }
    let mut facts: Vec<Option<Fact>> = Vec::with_capacity(nodes.len());
    let mut unknown = Vec::new();
    for (term, node) in nodes.iter().enumerate() {
        let fact = match node.instruction {
            Instruction::Constant(v) => Interval::singleton(v)
                .map(|bound| Fact::atom(term, bound))
                .ok_or(UnknownReason::NonfiniteConstant),
            Instruction::Input(slot) => Ok(Fact::atom(MAX_TERMS + slot, domain[slot])),
            Instruction::Alias(source) => facts[source].ok_or(UnknownReason::UnknownOperand),
            Instruction::Compute(op, a, b) => match (facts[a], facts[b]) {
                (Some(a), Some(b)) => Fact::compute(term, op, a, b),
                _ => Err(UnknownReason::UnknownOperand),
            },
        };
        match fact {
            Ok(f) => facts.push(Some(f)),
            Err(reason) => {
                unknown.push(Unknown {
                    term,
                    span: node.span,
                    reason,
                });
                facts.push(None);
            }
        }
    }
    let bounds = facts.iter().map(|f| f.map(|f| f.bound)).collect();
    Ok(RangeProof {
        domain: domain.to_vec(),
        bounds,
        facts,
        outputs: outputs.to_vec(),
        unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn interval(min: f64, max: f64) -> Interval {
        Interval::new(min, max).unwrap()
    }

    #[test]
    fn interval_transfer_corners_and_fail_closed() {
        let a = interval(-2.0, 3.0);
        let b = interval(4.0, 5.0);
        assert_eq!(transfer(Intrinsic::Add, a, b), Ok(interval(2.0, 8.0)));
        assert_eq!(transfer(Intrinsic::Sub, a, b), Ok(interval(-7.0, -1.0)));
        assert_eq!(transfer(Intrinsic::Mul, a, b), Ok(interval(-10.0, 15.0)));
        assert_eq!(transfer(Intrinsic::Div, a, b), Ok(interval(-0.5, 0.75)));
        assert_eq!(
            transfer(Intrinsic::Div, a, interval(-5.0, -4.0)),
            Ok(interval(-0.75, 0.5))
        );
        assert_eq!(transfer(Intrinsic::Neg, a, b), Ok(interval(-3.0, 2.0)));
        assert_eq!(transfer(Intrinsic::Min, a, b), Ok(a));
        assert_eq!(transfer(Intrinsic::Max, a, b), Ok(b));
        assert_eq!(
            transfer(Intrinsic::Div, b, interval(-0.0, 0.0)),
            Err(UnknownReason::PossibleZeroDivisor)
        );
        assert_eq!(
            transfer(Intrinsic::Div, b, interval(-1.0, 1.0)),
            Err(UnknownReason::PossibleZeroDivisor)
        );
        assert_eq!(
            transfer(Intrinsic::Mul, interval(1.0, f64::MAX), b),
            Err(UnknownReason::PossibleNonfiniteResult)
        );
        assert_eq!(
            transfer(Intrinsic::Div, b, interval(f64::from_bits(1), 1.0)),
            Err(UnknownReason::PossibleNonfiniteResult)
        );
        assert_eq!(
            transfer(
                Intrinsic::Mul,
                interval(-0.0, 0.0),
                interval(-f64::MAX, f64::MAX)
            ),
            Ok(interval(0.0, 0.0))
        );
        assert!(interval(0.0, 0.0).contains(-0.0));
        assert!(!interval(-1.0, 1.0).contains(f64::NAN));
        assert!(Interval::new(f64::NEG_INFINITY, 1.0).is_none());
        assert!(Interval::new(1.0, 0.0).is_none());
    }

    #[test]
    fn rounded_corner_enclosures_hold_on_many_finite_samples() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            loop {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let x = f64::from_bits(seed);
                if x.is_finite() {
                    return x;
                }
            }
        };
        for _ in 0..4096 {
            let (x, y, z, w) = (next(), next(), next(), next());
            let a = interval(x.min(y), x.max(y));
            let b = interval(z.min(w), z.max(w));
            // Half-scaled sum avoids overflow computing an interior point.
            let p = x * 0.5 + y * 0.5;
            let q = z * 0.5 + w * 0.5;
            if !a.contains(p) || !b.contains(q) {
                continue;
            }
            for op in [
                Intrinsic::Identity,
                Intrinsic::Neg,
                Intrinsic::Add,
                Intrinsic::Sub,
                Intrinsic::Mul,
                Intrinsic::Div,
                Intrinsic::Min,
                Intrinsic::Max,
            ] {
                if let Ok(bound) = transfer(op, a, b) {
                    assert!(
                        bound.contains(op.apply(p, q)),
                        "{op:?} {a:?} {b:?} {bound:?}"
                    );
                }
            }
        }
    }
}

mod batch;
pub use batch::*;
mod fusion;
pub use fusion::*;

mod parallel;
pub use parallel::*;

mod execution_plan;
pub use execution_plan::*;

mod target_cost;
pub use target_cost::*;

mod lowering;
pub use lowering::*;
mod execution;
pub use execution::*;
