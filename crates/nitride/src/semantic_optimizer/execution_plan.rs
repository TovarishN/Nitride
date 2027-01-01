//! Dependency-oriented execution IR for trusted lowered candidates.
//! Register allocation is decoded into immutable value versions. Layers
//! describe parallelizable work; separate sequential and parallel engines
//! preserve original failure ordering and bitwise behavior.
use super::{Candidate, ExecuteError, Interval, IntrinsicCosts, Optimizer, Value, Variant};
use crate::numeric::{Intrinsic, RunError};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlanValue {
    Input(usize),
    Constant(f64),
    Result(usize),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlannedOperation {
    pub term: usize,
    pub span: [u32; 2],
    pub intrinsic: Intrinsic,
    pub operands: [PlanValue; 2],
    /// Original register allocation, for comparison with the persistent cache.
    pub scratch_slot: usize,
    /// Zero-based dependency level. Only true data dependencies contribute.
    pub level: usize,
    /// Last original-order consumer, or operation count for an output.
    pub last_use: usize,
}
#[derive(Clone, Debug)]
pub struct ExecutionPlan {
    variant: Variant,
    domain: Option<Vec<Interval>>,
    input_count: usize,
    operations: Vec<PlannedOperation>,
    outputs: Vec<PlanValue>,
    levels: Vec<Vec<usize>>,
    scratch_slots: usize,
}
/// Non-executable graph description, including private staged value IDs
/// when obtained from a policy. It does not expose a bypass of policy guards.
#[derive(Clone, Debug)]
pub struct ExecutionPlanInfo {
    pub variant: Variant,
    pub input_count: usize,
    pub domain: Option<Vec<Interval>>,
    pub operations: Vec<PlannedOperation>,
    pub outputs: Vec<PlanValue>,
    pub levels: Vec<Vec<usize>>,
    pub scratch_slots: usize,
}
impl Candidate {
    pub fn execution_plan(&self) -> ExecutionPlan {
        let ops = self.operations();
        let mut registers = vec![None; self.metrics().scratch_slots];
        let mut operations: Vec<PlannedOperation> = Vec::with_capacity(ops.len());
        let mut levels: Vec<Vec<usize>> = Vec::new();
        let resolve = |value: Value, registers: &[Option<usize>]| match value {
            Value::Input(i) => PlanValue::Input(i),
            Value::Constant(x) => PlanValue::Constant(x),
            Value::Register(r) => PlanValue::Result(registers[r].expect("defined register")),
        };
        for (index, op) in ops.iter().enumerate() {
            let operands = op.operands.map(|v| resolve(v, &registers));
            let mut level = 0;
            for operand in &operands[..op.intrinsic.arity()] {
                if let PlanValue::Result(source) = *operand {
                    operations[source].last_use = index;
                    level = level.max(operations[source].level + 1);
                }
            }
            operations.push(PlannedOperation {
                term: op.term,
                span: op.span,
                intrinsic: op.intrinsic,
                operands,
                scratch_slot: op.destination,
                level,
                last_use: index,
            });
            // Resolve all reads before replacing the register version.
            registers[op.destination] = Some(index);
            if levels.len() <= level {
                levels.resize_with(level + 1, Vec::new);
            }
            levels[level].push(index);
        }
        let outputs: Vec<_> = self
            .outputs()
            .iter()
            .map(|&v| resolve(v, &registers))
            .collect();
        for output in &outputs {
            if let PlanValue::Result(source) = *output {
                operations[source].last_use = ops.len();
            }
        }
        ExecutionPlan {
            variant: self.variant(),
            domain: self.domain().map(<[_]>::to_vec),
            input_count: self.input_count,
            operations,
            outputs,
            levels,
            scratch_slots: self.metrics().scratch_slots,
        }
    }
}
impl ExecutionPlan {
    pub fn describe(self) -> ExecutionPlanInfo {
        ExecutionPlanInfo {
            variant: self.variant,
            input_count: self.input_count,
            domain: self.domain,
            operations: self.operations,
            outputs: self.outputs,
            levels: self.levels,
            scratch_slots: self.scratch_slots,
        }
    }

    pub fn variant(&self) -> Variant {
        self.variant
    }
    pub fn operations(&self) -> &[PlannedOperation] {
        &self.operations
    }
    pub fn outputs(&self) -> &[PlanValue] {
        &self.outputs
    }
    /// Independent operation IDs in each dependency layer. These are not a
    /// claim of parallel runtime speedup or a safe reordered error schedule.
    pub fn levels(&self) -> &[Vec<usize>] {
        &self.levels
    }
    pub fn scratch_slots(&self) -> usize {
        self.scratch_slots
    }
    pub fn input_count(&self) -> usize {
        self.input_count
    }
    pub fn domain(&self) -> Option<&[Interval]> {
        self.domain.as_deref()
    }
    pub fn runner(self) -> IncrementalRunner {
        let n = self.operations.len();
        let inputs = self.input_count;
        let outputs = self.outputs.len();
        IncrementalRunner {
            plan: self,
            cold: true,
            inputs: vec![0.0; inputs],
            values: vec![0.0; n],
            staged_values: vec![0.0; n],
            changed: vec![false; n],
            input_changed: vec![false; inputs],
            output: vec![0.0; outputs],
            staged_output: vec![0.0; outputs],
            stats: RecomputeStats::default(),
        }
    }
}
/// Counts of actual evaluated intrinsic operations (not cache lookups).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntrinsicCounts([usize; 8]);
impl IntrinsicCounts {
    const OPS: [Intrinsic; 8] = [
        Intrinsic::Identity,
        Intrinsic::Neg,
        Intrinsic::Add,
        Intrinsic::Sub,
        Intrinsic::Mul,
        Intrinsic::Div,
        Intrinsic::Min,
        Intrinsic::Max,
    ];
    fn index(op: Intrinsic) -> usize {
        match op {
            Intrinsic::Identity => 0,
            Intrinsic::Neg => 1,
            Intrinsic::Add => 2,
            Intrinsic::Sub => 3,
            Intrinsic::Mul => 4,
            Intrinsic::Div => 5,
            Intrinsic::Min => 6,
            Intrinsic::Max => 7,
        }
    }
    pub(crate) fn record(&mut self, op: Intrinsic) {
        self.0[Self::index(op)] += 1;
    }
    pub fn count(self, op: Intrinsic) -> usize {
        self.0[Self::index(op)]
    }
    pub fn total(self) -> usize {
        self.0.iter().sum()
    }
    pub fn cost(self, prices: IntrinsicCosts) -> u128 {
        Self::OPS
            .iter()
            .zip(self.0)
            .map(|(&op, n)| n as u128 * u128::from(prices.cost(op)))
            .sum()
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecomputeStats {
    pub evaluated: usize,
    pub reused: usize,
    pub changed_results: usize,
    pub intrinsics: IntrinsicCounts,
}
/// Persistent per-operation values, plus staging for atomic acceptance.
/// Cache cost is O(operations + inputs + outputs), not original scratch size.
pub struct IncrementalRunner {
    plan: ExecutionPlan,
    cold: bool,
    inputs: Vec<f64>,
    values: Vec<f64>,
    staged_values: Vec<f64>,
    changed: Vec<bool>,
    input_changed: Vec<bool>,
    output: Vec<f64>,
    staged_output: Vec<f64>,
    stats: RecomputeStats,
}
impl IncrementalRunner {
    pub fn plan(&self) -> &ExecutionPlan {
        &self.plan
    }
    pub fn reset(&mut self) {
        self.cold = true;
    }
    fn changed(&self, value: PlanValue) -> bool {
        match value {
            PlanValue::Input(i) => self.input_changed[i],
            PlanValue::Constant(_) => false,
            PlanValue::Result(i) => self.changed[i],
        }
    }
    fn read(&self, value: PlanValue, input: &[f64]) -> f64 {
        match value {
            PlanValue::Input(i) => input[i],
            PlanValue::Constant(x) => x,
            PlanValue::Result(i) if self.changed[i] => self.staged_values[i],
            PlanValue::Result(i) => self.values[i],
        }
    }
    /// Stage only; callers may reject policy or transition guards without
    /// changing the accepted dependency cache.
    pub(crate) fn prepare(&mut self, input: &[f64]) -> Result<&[f64], ExecuteError> {
        if input.len() != self.plan.input_count {
            return Err(ExecuteError::Numeric(RunError::InputCount));
        }
        for (i, &x) in input.iter().enumerate() {
            if !x.is_finite() {
                return Err(ExecuteError::Numeric(RunError::NonfiniteInput(i)));
            }
        }
        if let Some(domain) = &self.plan.domain {
            for (i, (&x, b)) in input.iter().zip(domain).enumerate() {
                if !b.contains(x) {
                    return Err(ExecuteError::OutsideDomain(i));
                }
            }
        }
        for (i, &x) in input.iter().enumerate() {
            self.input_changed[i] = self.cold || self.inputs[i].to_bits() != x.to_bits();
        }
        let mut stats = RecomputeStats::default();
        for i in 0..self.plan.operations.len() {
            let op = self.plan.operations[i];
            if self.cold
                || op.operands[..op.intrinsic.arity()]
                    .iter()
                    .any(|&v| self.changed(v))
            {
                let x = op.intrinsic.apply(
                    self.read(op.operands[0], input),
                    self.read(op.operands[1], input),
                );
                if !x.is_finite() {
                    return Err(ExecuteError::Numeric(RunError::NonfiniteNode(op.term)));
                }
                stats.evaluated += 1;
                stats.intrinsics.record(op.intrinsic);
                self.staged_values[i] = x;
                self.changed[i] = self.cold || x.to_bits() != self.values[i].to_bits();
                stats.changed_results += usize::from(self.changed[i]);
            } else {
                stats.reused += 1;
                self.changed[i] = false;
            }
        }
        for (i, &v) in self.plan.outputs.iter().enumerate() {
            self.staged_output[i] = self.read(v, input);
        }
        self.stats = stats;
        Ok(&self.staged_output)
    }
    pub(crate) fn commit(&mut self, input: &[f64]) -> (RecomputeStats, &[f64]) {
        for (i, &changed) in self.changed.iter().enumerate() {
            if changed {
                self.values[i] = self.staged_values[i];
            }
        }
        self.inputs.copy_from_slice(input);
        std::mem::swap(&mut self.output, &mut self.staged_output);
        self.cold = false;
        (self.stats, &self.output)
    }
    pub fn evaluate(&mut self, input: &[f64]) -> Result<(RecomputeStats, &[f64]), ExecuteError> {
        self.prepare(input)?;
        Ok(self.commit(input))
    }
}
pub(crate) struct IncrementalDispatcher {
    general: IncrementalRunner,
    preferred: Option<IncrementalRunner>,
}
impl Optimizer {
    pub(crate) fn incremental_dispatcher(
        &self,
        preferred: Variant,
    ) -> Option<IncrementalDispatcher> {
        let chosen = self.candidate(preferred)?;
        Some(IncrementalDispatcher {
            general: self.candidate(Variant::General)?.execution_plan().runner(),
            preferred: (preferred != Variant::General).then(|| chosen.execution_plan().runner()),
        })
    }
}
impl IncrementalDispatcher {
    pub(crate) fn prepare(&mut self, input: &[f64]) -> Result<(Variant, &[f64]), ExecuteError> {
        if let Some(p) = &mut self.preferred
            && input.len() == p.plan.input_count
            && input
                .iter()
                .zip(p.plan.domain.as_ref().expect("domain variant"))
                .all(|(&x, b)| b.contains(x))
        {
            return Ok((p.plan.variant, p.prepare(input)?));
        }
        Ok((Variant::General, self.general.prepare(input)?))
    }
    pub(crate) fn commit(&mut self, variant: Variant, input: &[f64]) -> (RecomputeStats, &[f64]) {
        if variant == Variant::General {
            self.general.commit(input)
        } else {
            self.preferred
                .as_mut()
                .expect("prepared variant")
                .commit(input)
        }
    }
    pub(crate) fn reset(&mut self) {
        self.general.reset();
        if let Some(p) = &mut self.preferred {
            p.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::{Instruction, Node};
    fn node(instruction: Instruction) -> Node {
        Node {
            instruction,
            dependencies: 0,
            ty: "T".into(),
            span: [0, 0],
            origins: vec![],
        }
    }
    fn interval(a: f64, b: f64) -> Interval {
        Interval::new(a, b).unwrap()
    }

    #[test]
    fn versioned_registers_layers_and_value_sensitive_recomputation() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Input(2)),
            node(Instruction::Compute(Intrinsic::Neg, 0, 0)),
            node(Instruction::Compute(Intrinsic::Mul, 1, 2)),
            node(Instruction::Compute(Intrinsic::Add, 3, 4)),
            node(Instruction::Compute(Intrinsic::Max, 5, 4)),
            node(Instruction::Compute(Intrinsic::Neg, 6, 6)),
        ];
        let o = Optimizer::derive_numeric(&nodes, &[7, 4], 3, &[interval(-4., 4.); 3]).unwrap();
        let c = o.candidate(Variant::General).unwrap();
        let plan = c.execution_plan();
        assert_eq!(plan.levels(), &[vec![0, 1], vec![2], vec![3], vec![4]]);
        assert_eq!(plan.scratch_slots(), 2);
        assert_eq!(
            plan.operations()[2].scratch_slot,
            plan.operations()[0].scratch_slot
        );
        assert_eq!(
            plan.operations()[2].operands,
            [PlanValue::Result(0), PlanValue::Result(1)]
        );
        assert_eq!(plan.operations()[0].last_use, 2);
        assert_eq!(plan.operations()[1].last_use, 5);
        assert_eq!(
            plan.outputs(),
            &[PlanValue::Result(4), PlanValue::Result(1)]
        );
        let mut r = plan.runner();
        let mut ordinary = c.runner();
        for (row, expected) in [
            ([1., 2., 3.], 5),
            ([2., 2., 3.], 3),
            ([2., 2., 3.], 0),
            ([2., 3., 3.], 4),
            ([0., 3., 3.], 3),
            ([-0., 3., 3.], 2),
        ] {
            let (stats, out) = r.evaluate(&row).unwrap();
            assert_eq!(stats.evaluated, expected);
            assert_eq!(stats.evaluated + stats.reused, 5);
            assert_eq!(
                out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                ordinary
                    .evaluate(&row)
                    .unwrap()
                    .iter()
                    .map(|x| x.to_bits())
                    .collect::<Vec<_>>()
            );
        }
        r.reset();
        assert_eq!(r.evaluate(&[-0., 3., 3.]).unwrap().0.evaluated, 5);
    }

    #[test]
    fn all_variants_match_bitwise_with_input_and_output_aliases() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Min, 0, 1)),
            node(Instruction::Compute(Intrinsic::Max, 0, 1)),
            node(Instruction::Compute(Intrinsic::Neg, 2, 2)),
            node(Instruction::Compute(Intrinsic::Add, 4, 3)),
            node(Instruction::Alias(2)),
        ];
        let o = Optimizer::derive_numeric(
            &nodes,
            &[6, 5, 0],
            2,
            &[interval(-1., 0.), interval(0., 1.)],
        )
        .unwrap();
        assert_eq!(o.candidates().len(), 3);
        for c in o.candidates() {
            let mut r = c.execution_plan().runner();
            let mut forward = c.runner();
            let mut row = [-0.0, 0.0];
            for i in 0..1024 {
                match i % 4 {
                    0 => row[0] = -f64::from(i % 17) / 16.0,
                    1 => row[1] = f64::from(i % 17) / 16.0,
                    2 => row = [0.0, -0.0],
                    _ => {}
                }
                let (stats, out) = r.evaluate(&row).unwrap();
                assert_eq!(stats.evaluated + stats.reused, c.metrics().operations);
                if i % 4 == 3 {
                    assert_eq!(stats.evaluated, 0);
                }
                assert!(
                    out.iter()
                        .zip(forward.evaluate(&row).unwrap())
                        .all(|(a, b)| a.to_bits() == b.to_bits())
                );
            }
        }
    }

    #[test]
    fn numeric_rejection_keeps_cache_and_signed_zero_is_not_equal() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Neg, 0, 0)),
            node(Instruction::Compute(Intrinsic::Div, 2, 1)),
        ];
        let o = Optimizer::derive_numeric(&nodes, &[3], 2, &[interval(-1., 1.), interval(1., 2.)])
            .unwrap();
        for c in o.candidates() {
            let mut r = c.execution_plan().runner();
            let (stats, out) = r.evaluate(&[0., 1.]).unwrap();
            assert_eq!(stats.evaluated, 2);
            assert_eq!(out[0].to_bits(), (-0.0f64).to_bits());
            let (stats, out) = r.evaluate(&[-0., 1.]).unwrap();
            assert_eq!(stats.evaluated, 2);
            assert_eq!(out[0].to_bits(), 0.0f64.to_bits());
            let invalid = [1., 0.];
            assert_eq!(
                r.evaluate(&invalid).unwrap_err(),
                c.runner().evaluate(&invalid).unwrap_err()
            );
            assert_eq!(
                r.evaluate(&[f64::NAN, 1.]).unwrap_err(),
                ExecuteError::Numeric(RunError::NonfiniteInput(0))
            );
            assert_eq!(r.evaluate(&[-0., 1.]).unwrap().0.evaluated, 0);
        }
    }
}
