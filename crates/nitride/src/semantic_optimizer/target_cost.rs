//! Caller-calibrated abstract target costs for the admitted scalar core.
//! No target-specific instruction rewriting or machine-code timings.
use super::{Candidate, Value, Weights};
use crate::numeric::Intrinsic;

/// Cost of one evaluation of each admitted finite-f64 intrinsic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntrinsicCosts {
    pub identity: u32,
    pub neg: u32,
    pub add: u32,
    pub sub: u32,
    pub mul: u32,
    pub div: u32,
    pub min: u32,
    pub max: u32,
}
impl IntrinsicCosts {
    pub const fn uniform(cost: u32) -> Self {
        Self {
            identity: cost,
            neg: cost,
            add: cost,
            sub: cost,
            mul: cost,
            div: cost,
            min: cost,
            max: cost,
        }
    }
    pub const fn cost(self, intrinsic: Intrinsic) -> u32 {
        match intrinsic {
            Intrinsic::Identity => self.identity,
            Intrinsic::Neg => self.neg,
            Intrinsic::Add => self.add,
            Intrinsic::Sub => self.sub,
            Intrinsic::Mul => self.mul,
            Intrinsic::Div => self.div,
            Intrinsic::Min => self.min,
            Intrinsic::Max => self.max,
        }
    }
}

/// Nonnegative integer model units, supplied by the caller for a particular
/// execution target. Logical reads/writes are not hardware memory accesses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TargetCosts {
    pub intrinsics: IntrinsicCosts,
    pub input_read: u32,
    pub constant_read: u32,
    pub scratch_read: u32,
    pub scratch_write: u32,
    pub output_write: u32,
    pub check: u32,
    pub scratch_slot: u32,
}
impl TargetCosts {
    /// A target profile that reproduces the generic structural score.
    pub const fn from_weights(weights: Weights) -> Self {
        Self {
            intrinsics: IntrinsicCosts::uniform(weights.operations),
            input_read: 0,
            constant_read: 0,
            scratch_read: 0,
            scratch_write: 0,
            output_write: 0,
            check: weights.checks,
            scratch_slot: weights.scratch_slots,
        }
    }
    fn read(self, value: Value) -> u64 {
        u64::from(match value {
            Value::Input(_) => self.input_read,
            Value::Constant(_) => self.constant_read,
            Value::Register(_) => self.scratch_read,
        })
    }
}

/// Weighted costs of the direct candidate, including its staged outputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TargetCost {
    pub instructions: u64,
    pub reads: u64,
    pub writes: u64,
    pub checks: u64,
    pub scratch: u64,
}
impl TargetCost {
    pub fn total(self) -> u64 {
        self.instructions + self.reads + self.writes + self.checks + self.scratch
    }
}
impl Candidate {
    /// Uses the lowered operation stream and actual logical operand arity.
    /// A reused register is read before its destination is overwritten.
    /// With the bounded numeric plan, u32 costs accumulate safely in u64.
    pub fn target_cost(&self, target: TargetCosts) -> TargetCost {
        let metrics = self.metrics();
        let mut result = TargetCost {
            checks: metrics.checks as u64 * u64::from(target.check),
            scratch: metrics.scratch_slots as u64 * u64::from(target.scratch_slot),
            ..TargetCost::default()
        };
        for op in self.operations() {
            result.instructions += u64::from(target.intrinsics.cost(op.intrinsic));
            for &operand in &op.operands[..op.intrinsic.arity()] {
                result.reads += target.read(operand);
            }
            result.writes += u64::from(target.scratch_write);
        }
        for &output in self.outputs() {
            result.reads += target.read(output);
            result.writes += u64::from(target.output_write);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        numeric::{Instruction, Node},
        semantic_optimizer::{Interval, Optimizer, Variant},
    };

    #[test]
    fn costs_follow_lowered_operands_and_reproduce_uniform_weights() {
        let node = |instruction| Node {
            instruction,
            dependencies: 0,
            ty: "T".into(),
            span: [0, 0],
            origins: vec![],
        };
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Constant(2.0)),
            node(Instruction::Compute(Intrinsic::Neg, 0, 0)),
            node(Instruction::Compute(Intrinsic::Mul, 2, 1)),
            node(Instruction::Compute(Intrinsic::Div, 3, 1)),
        ];
        let o = Optimizer::derive_numeric(&nodes, &[4], 1, &[Interval::new(1.0, 2.0).unwrap()])
            .unwrap();
        let c = o.candidate(Variant::General).unwrap();
        let target = TargetCosts {
            intrinsics: IntrinsicCosts {
                neg: 2,
                mul: 3,
                div: 11,
                ..IntrinsicCosts::default()
            },
            input_read: 5,
            constant_read: 7,
            scratch_read: 13,
            scratch_write: 17,
            output_write: 19,
            check: 23,
            scratch_slot: 29,
        };
        assert_eq!(c.metrics().scratch_slots, 1);
        assert_eq!(
            c.target_cost(target),
            TargetCost {
                instructions: 16,
                // One unary operand, two constants, two register operands,
                // and one register read for the output.
                reads: 5 + 2 * 7 + 3 * 13,
                writes: 3 * 17 + 19,
                checks: 4 * 23,
                scratch: 29,
            }
        );
        let weights = Weights {
            operations: 7,
            checks: 11,
            scratch_slots: 13,
        };
        for c in o.candidates() {
            assert_eq!(
                c.target_cost(TargetCosts::from_weights(weights)).total(),
                weights.score(c.metrics())
            );
            assert!(
                c.target_cost(TargetCosts {
                    intrinsics: IntrinsicCosts::uniform(u32::MAX),
                    input_read: u32::MAX,
                    constant_read: u32::MAX,
                    scratch_read: u32::MAX,
                    scratch_write: u32::MAX,
                    output_write: u32::MAX,
                    check: u32::MAX,
                    scratch_slot: u32::MAX,
                })
                .total()
                    > u64::from(u32::MAX)
            );
        }
    }
}
