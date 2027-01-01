//! Exact common-subexpression fusion of trusted pure numeric plans.
use super::{ExecuteError, ExecutionPlan, Interval, PlanValue, Variant};
use crate::numeric::{Intrinsic, RunError};
use std::collections::HashMap;

pub const MAX_FUSION_MEMBERS: usize = 64;
pub const MAX_FUSION_OPERATIONS: usize = 65_536;
pub const MAX_FUSION_VALUES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FusionError {
    Limit,
    InputMapping { member: usize },
    InputCount { expected: usize, actual: usize },
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FusionStats {
    pub original_operations: usize,
    pub fused_operations: usize,
    /// Actual evaluations in the union DAG (excludes policy fallback).
    pub evaluated: usize,
    /// Members evaluated by an independent general-policy fallback.
    pub fallback_members: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Value {
    Input(usize),
    Constant(u64),
    Result(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Operation(Intrinsic, [Value; 2]);

struct Member {
    inputs: Vec<usize>,
    domain: Option<Vec<Interval>>,
    variant: Variant,
    operations: Vec<(usize, usize)>,
    outputs: Vec<Value>,
}
/// The mapping explicitly identifies the same input value across plans.
/// No semantic equality is inferred from names, types or intervals.
pub struct FusionMember<'a> {
    pub plan: &'a ExecutionPlan,
    pub inputs: &'a [usize],
}
pub struct FusedRunner {
    input_count: usize,
    operations: Vec<Operation>,
    members: Vec<Member>,
    values: Vec<f64>,
    needed: Vec<bool>,
    statuses: Vec<Result<Variant, ExecuteError>>,
    output: Vec<Vec<f64>>,
    stats: FusionStats,
}
/// Only successful members expose their outputs. One failed member does not
/// invalidate another; all output slices refer to the current evaluation.
pub struct FusionOutput<'a, E> {
    pub(crate) statuses: &'a [Result<Variant, E>],
    pub(crate) output: &'a [Vec<f64>],
    pub stats: FusionStats,
}
impl<E: Copy> FusionOutput<'_, E> {
    pub fn len(&self) -> usize {
        self.statuses.len()
    }
    pub fn is_empty(&self) -> bool {
        self.statuses.is_empty()
    }
    pub fn member(&self, index: usize) -> Option<Result<(Variant, &[f64]), E>> {
        Some(
            self.statuses
                .get(index)?
                .map(|v| (v, self.output[index].as_slice())),
        )
    }
}
impl FusedRunner {
    pub fn new(input_count: usize, members: &[FusionMember<'_>]) -> Result<Self, FusionError> {
        if members.is_empty()
            || members.len() > MAX_FUSION_MEMBERS
            || input_count > MAX_FUSION_VALUES
            || members
                .iter()
                .map(|m| m.plan.operations().len())
                .sum::<usize>()
                > MAX_FUSION_OPERATIONS
            || members
                .iter()
                .map(|m| m.plan.outputs().len())
                .sum::<usize>()
                > MAX_FUSION_VALUES
            || members.iter().map(|m| m.inputs.len()).sum::<usize>() > MAX_FUSION_VALUES
        {
            return Err(FusionError::Limit);
        }
        let mut operations = Vec::new();
        let mut keys = HashMap::new();
        let mut compiled = Vec::new();
        let mut original_operations = 0;
        for (index, member) in members.iter().enumerate() {
            if member.inputs.len() != member.plan.input_count()
                || member.inputs.iter().any(|&i| i >= input_count)
            {
                return Err(FusionError::InputMapping { member: index });
            }
            let mut ids = Vec::new();
            let resolve = |v, ids: &[(usize, usize)]| match v {
                PlanValue::Input(i) => Value::Input(member.inputs[i]),
                PlanValue::Constant(x) => Value::Constant(x.to_bits()),
                PlanValue::Result(i) => Value::Result(ids[i].0),
            };
            for op in member.plan.operations() {
                let a = resolve(op.operands[0], &ids);
                let b = if op.intrinsic.arity() == 1 {
                    a
                } else {
                    resolve(op.operands[1], &ids)
                };
                let key = Operation(op.intrinsic, [a, b]);
                let id = *keys.entry(key).or_insert_with(|| {
                    let id = operations.len();
                    operations.push(key);
                    id
                });
                ids.push((id, op.term));
            }
            original_operations += ids.len();
            compiled.push(Member {
                inputs: member.inputs.to_vec(),
                domain: member.plan.domain().map(<[_]>::to_vec),
                variant: member.plan.variant(),
                outputs: member
                    .plan
                    .outputs()
                    .iter()
                    .map(|&v| resolve(v, &ids))
                    .collect(),
                operations: ids,
            });
        }
        let fused_operations = operations.len();
        Ok(Self {
            input_count,
            values: vec![0.; fused_operations],
            needed: vec![false; fused_operations],
            statuses: vec![Ok(Variant::General); members.len()],
            output: compiled.iter().map(|m| vec![0.; m.outputs.len()]).collect(),
            operations,
            members: compiled,
            stats: FusionStats {
                original_operations,
                fused_operations,
                evaluated: 0,
                fallback_members: 0,
            },
        })
    }
    pub fn stats(&self) -> FusionStats {
        self.stats
    }
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<FusionOutput<'_, ExecuteError>, FusionError> {
        if input.len() != self.input_count {
            return Err(FusionError::InputCount {
                expected: self.input_count,
                actual: input.len(),
            });
        }
        self.stats.evaluated = 0;
        self.needed.fill(false);
        for (m, status) in self.members.iter().zip(&mut self.statuses) {
            *status = Ok(m.variant);
            if let Some(i) = m.inputs.iter().position(|&i| !input[i].is_finite()) {
                *status = Err(ExecuteError::Numeric(RunError::NonfiniteInput(i)));
            } else if let Some(domain) = &m.domain
                && let Some(i) = m
                    .inputs
                    .iter()
                    .zip(domain)
                    .position(|(&i, b)| !b.contains(input[i]))
            {
                *status = Err(ExecuteError::OutsideDomain(i));
            }
            if status.is_ok() {
                for &(id, _) in &m.operations {
                    self.needed[id] = true;
                }
            }
        }
        let read = |v, values: &[f64]| match v {
            Value::Input(i) => input[i],
            Value::Constant(x) => f64::from_bits(x),
            Value::Result(i) => values[i],
        };
        // Pure evaluation can be speculative. Check original order below,
        // even if a later operation masks a nonfinite intermediate.
        for (i, &Operation(op, [a, b])) in self.operations.iter().enumerate() {
            if self.needed[i] {
                self.values[i] = op.apply(read(a, &self.values), read(b, &self.values));
                self.stats.evaluated += 1;
            }
        }
        for ((m, status), out) in self
            .members
            .iter()
            .zip(&mut self.statuses)
            .zip(&mut self.output)
        {
            if status.is_err() {
                continue;
            }
            if let Some(&(_, term)) = m
                .operations
                .iter()
                .find(|&&(id, _)| !self.values[id].is_finite())
            {
                *status = Err(ExecuteError::Numeric(RunError::NonfiniteNode(term)));
                continue;
            }
            for (dst, &v) in out.iter_mut().zip(&m.outputs) {
                *dst = read(v, &self.values);
            }
        }
        Ok(FusionOutput {
            statuses: &self.statuses,
            output: &self.output,
            stats: self.stats,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        numeric::{Instruction, Node},
        semantic_optimizer::Optimizer,
    };

    fn node(instruction: Instruction) -> Node {
        Node {
            instruction,
            dependencies: 0,
            ty: "Number".into(),
            span: [0, 0],
            origins: vec![],
        }
    }
    #[test]
    fn exact_keys_distinguish_signed_zero_and_operand_order() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Constant(0.)),
            node(Instruction::Constant(-0.)),
            node(Instruction::Compute(Intrinsic::Min, 0, 1)),
            node(Instruction::Compute(Intrinsic::Min, 0, 2)),
            node(Instruction::Compute(Intrinsic::Min, 2, 0)),
        ];
        let o =
            Optimizer::derive_numeric(&nodes, &[3, 4, 5], 1, &[Interval::new(-1., 1.).unwrap()])
                .unwrap();
        let c = o.candidate(Variant::General).unwrap();
        let p = c.execution_plan();
        let mut runner = FusedRunner::new(
            1,
            &[
                FusionMember {
                    plan: &p,
                    inputs: &[0],
                },
                FusionMember {
                    plan: &p,
                    inputs: &[0],
                },
            ],
        )
        .unwrap();
        assert_eq!(runner.stats().original_operations, 6);
        assert_eq!(runner.stats().fused_operations, 3);
        let result = runner.evaluate(&[0.]).unwrap();
        let (_, output) = result.member(0).unwrap().unwrap();
        assert_eq!(
            output.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            [0., -0., 0.].map(f64::to_bits)
        );
    }

    #[test]
    fn original_failure_identity_survives_different_member_order() {
        let nodes_a = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Div, 0, 1)),
            node(Instruction::Compute(Intrinsic::Div, 1, 0)),
            node(Instruction::Compute(Intrinsic::Min, 2, 3)),
        ];
        let nodes_b = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Div, 1, 0)),
            node(Instruction::Compute(Intrinsic::Div, 0, 1)),
            node(Instruction::Compute(Intrinsic::Min, 3, 2)),
        ];
        let domain = [Interval::new(1., 2.).unwrap(); 2];
        let a = Optimizer::derive_numeric(&nodes_a, &[4], 2, &domain).unwrap();
        let b = Optimizer::derive_numeric(&nodes_b, &[4], 2, &domain).unwrap();
        let ca = a.candidate(Variant::General).unwrap();
        let cb = b.candidate(Variant::General).unwrap();
        let pa = ca.execution_plan();
        let pb = cb.execution_plan();
        let mut fused = FusedRunner::new(
            2,
            &[
                FusionMember {
                    plan: &pa,
                    inputs: &[0, 1],
                },
                FusionMember {
                    plan: &pb,
                    inputs: &[0, 1],
                },
            ],
        )
        .unwrap();
        assert_eq!(fused.stats().fused_operations, 3);
        for row in [[0., 0.], [1., 0.], [0., 1.]] {
            let out = fused.evaluate(&row).unwrap();
            for (i, candidate) in [ca, cb].into_iter().enumerate() {
                assert_eq!(
                    out.member(i).unwrap().err(),
                    candidate.runner().evaluate(&row).err()
                );
            }
        }
    }

    #[test]
    fn exact_fusion_respects_mapping_bits_and_original_failure_order() {
        let a = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Div, 0, 1)),
            node(Instruction::Compute(Intrinsic::Neg, 2, 2)),
        ];
        let b = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Div, 0, 1)),
            node(Instruction::Compute(Intrinsic::Add, 2, 0)),
        ];
        let domain = [
            Interval::new(-2., 2.).unwrap(),
            Interval::new(1., 2.).unwrap(),
        ];
        let oa = Optimizer::derive_numeric(&a, &[3], 2, &domain).unwrap();
        let ob = Optimizer::derive_numeric(&b, &[3], 2, &domain).unwrap();
        let ca = oa.candidate(Variant::General).unwrap();
        let cb = ob.candidate(Variant::General).unwrap();
        let pa = ca.execution_plan();
        let pb = cb.execution_plan();
        let members = [
            FusionMember {
                plan: &pa,
                inputs: &[0, 1],
            },
            FusionMember {
                plan: &pb,
                inputs: &[0, 1],
            },
            FusionMember {
                plan: &pa,
                inputs: &[0, 2],
            },
        ];
        let mut runner = FusedRunner::new(3, &members).unwrap();
        assert_eq!(runner.stats().original_operations, 6);
        assert_eq!(runner.stats().fused_operations, 5);
        for input in [
            [-0., 1., 2.],
            [1., 0., 2.],
            [1., 1., f64::NAN],
            [1., 2., 1.],
        ] {
            let out = runner.evaluate(&input).unwrap();
            for (i, c) in [ca, cb, ca].into_iter().enumerate() {
                let local = [input[0], input[if i == 2 { 2 } else { 1 }]];
                let mut reference = c.runner();
                let actual = out
                    .member(i)
                    .unwrap()
                    .map(|(_, v)| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
                let expected = reference
                    .evaluate(&local)
                    .map(|v| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
                assert_eq!(actual, expected);
            }
            assert!(out.member(3).is_none());
        }
        assert_eq!(
            runner.evaluate(&[0.]).err(),
            Some(FusionError::InputCount {
                expected: 3,
                actual: 1
            })
        );
        assert_eq!(
            FusedRunner::new(1, &members).err(),
            Some(FusionError::InputMapping { member: 0 })
        );
        assert_eq!(FusedRunner::new(0, &[]).err(), Some(FusionError::Limit));
        let p = oa
            .candidate(Variant::DomainSpecialized)
            .unwrap()
            .execution_plan();
        let mut specialized = FusedRunner::new(
            2,
            &[FusionMember {
                plan: &p,
                inputs: &[0, 1],
            }],
        )
        .unwrap();
        assert_eq!(
            specialized
                .evaluate(&[1., 0.])
                .unwrap()
                .member(0)
                .unwrap()
                .err(),
            Some(ExecuteError::OutsideDomain(1))
        );
    }
}
