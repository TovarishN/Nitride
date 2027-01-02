//! Independent-row structure-of-arrays evaluation of trusted scalar plans.
//! No cross-row dependencies or stateful transition sequence are admitted.
use super::{ExecuteError, ExecutionPlan, ExecutionPlanInfo, IntrinsicCosts, PlanValue, Variant};
use crate::numeric::{Intrinsic, RunError};

pub const MAX_BATCH_ROWS: usize = 1024;
pub(crate) const MAX_BATCH_VALUES: usize = 4_194_304;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchCosts {
    pub scalar: IntrinsicCosts,
    pub simd_pair: IntrinsicCosts,
    pub simd_setup: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchMode {
    Scalar,
    Simd,
    /// Compare modeled scalar and vector instruction costs for each group.
    Auto(BatchCosts),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchError {
    InvalidCapacity,
    InvalidBatchSize,
    BufferLimit,
    SimdUnavailable,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatchStats {
    pub rows: usize,
    pub scalar_evaluations: usize,
    pub simd_pairs: usize,
}
impl BatchStats {
    pub(crate) fn add(&mut self, other: Self) {
        self.rows += other.rows;
        self.scalar_evaluations += other.scalar_evaluations;
        self.simd_pairs += other.simd_pairs;
    }
}
/// Per-row success or original checked error. Failed row storage is never
/// exposed, and the caller can retrieve accepted lanes independently.
pub struct BatchOutput<'a, S, E> {
    pub(crate) statuses: &'a [Option<Result<S, E>>],
    pub(crate) values: &'a [f64],
    pub(crate) width: usize,
    pub stats: BatchStats,
}
impl<S: Copy, E: Copy> BatchOutput<'_, S, E> {
    pub fn len(&self) -> usize {
        self.statuses.len()
    }
    pub fn is_empty(&self) -> bool {
        self.statuses.is_empty()
    }
    pub fn row(&self, i: usize) -> Option<Result<(S, &[f64]), E>> {
        self.statuses.get(i)?.map(|s| {
            s.map(|selection| {
                (
                    selection,
                    &self.values[i * self.width..(i + 1) * self.width],
                )
            })
        })
    }
}
pub fn simd_available() -> bool {
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("neon")
    }
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("sse2")
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        false
    }
}
fn same_value(a: PlanValue, b: PlanValue) -> bool {
    match (a, b) {
        (PlanValue::Input(a), PlanValue::Input(b))
        | (PlanValue::Result(a), PlanValue::Result(b)) => a == b,
        (PlanValue::Constant(a), PlanValue::Constant(b)) => a.to_bits() == b.to_bits(),
        _ => false,
    }
}
impl ExecutionPlanInfo {
    /// Compare ordered lowered computation structure, ignoring source IDs
    /// and domain. Equality is not permission to share certificates.
    pub fn same_structure(&self, other: &Self) -> bool {
        self.input_count == other.input_count
            && self.outputs.len() == other.outputs.len()
            && self.operations.len() == other.operations.len()
            && self.operations.iter().zip(&other.operations).all(|(a, b)| {
                a.intrinsic == b.intrinsic
                    && a.operands[..a.intrinsic.arity()]
                        .iter()
                        .zip(&b.operands)
                        .all(|(&x, &y)| same_value(x, y))
            })
            && self
                .outputs
                .iter()
                .zip(&other.outputs)
                .all(|(&a, &b)| same_value(a, b))
    }
}
impl ExecutionPlan {
    pub fn batch_runner(self, capacity: usize, mode: BatchMode) -> Result<BatchRunner, BatchError> {
        if !(1..=MAX_BATCH_ROWS).contains(&capacity) {
            return Err(BatchError::InvalidCapacity);
        }
        if mode == BatchMode::Simd && !simd_available() {
            return Err(BatchError::SimdUnavailable);
        }
        let inputs = self.input_count() * capacity;
        let values = self.operations().len() * capacity;
        let outputs = self.outputs().len() * capacity;
        if inputs + values + outputs > MAX_BATCH_VALUES {
            return Err(BatchError::BufferLimit);
        }
        Ok(BatchRunner {
            plan: self,
            capacity,
            mode,
            inputs: vec![0.; inputs],
            values: vec![0.; values],
            output: vec![0.; outputs],
            status: vec![None; capacity],
        })
    }
}
pub struct BatchRunner {
    plan: ExecutionPlan,
    capacity: usize,
    mode: BatchMode,
    inputs: Vec<f64>,
    values: Vec<f64>,
    output: Vec<f64>,
    status: Vec<Option<Result<Variant, ExecuteError>>>,
}
impl BatchRunner {
    pub fn capacity(&self) -> usize {
        self.capacity
    }
    fn read(&self, v: PlanValue, lane: usize) -> f64 {
        match v {
            PlanValue::Input(i) => self.inputs[i * self.capacity + lane],
            PlanValue::Result(i) => self.values[i * self.capacity + lane],
            PlanValue::Constant(x) => x,
        }
    }
    fn use_simd(&self, n: usize) -> bool {
        if n < 2 || !simd_available() {
            return false;
        }
        match self.mode {
            BatchMode::Scalar => false,
            BatchMode::Simd => true,
            BatchMode::Auto(costs) => {
                let scalar: u128 = self
                    .plan
                    .operations()
                    .iter()
                    .map(|o| u128::from(costs.scalar.cost(o.intrinsic)))
                    .sum();
                let pair: u128 = self
                    .plan
                    .operations()
                    .iter()
                    .map(|o| u128::from(costs.simd_pair.cost(o.intrinsic)))
                    .sum();
                n as u128 * scalar
                    > (n / 2) as u128 * pair
                        + (n % 2) as u128 * scalar
                        + u128::from(costs.simd_setup)
            }
        }
    }
    pub fn evaluate(
        &mut self,
        rows: &[&[f64]],
    ) -> Result<BatchOutput<'_, Variant, ExecuteError>, BatchError> {
        self.evaluate_rows(rows.len(), |i| rows[i])
    }
    pub(crate) fn evaluate_gathered(
        &mut self,
        rows: &[&[f64]],
        indices: &[usize],
    ) -> Result<BatchOutput<'_, Variant, ExecuteError>, BatchError> {
        self.evaluate_rows(indices.len(), |i| rows[indices[i]])
    }
    fn evaluate_rows<'a>(
        &mut self,
        n: usize,
        row: impl Fn(usize) -> &'a [f64],
    ) -> Result<BatchOutput<'_, Variant, ExecuteError>, BatchError> {
        if n == 0 || n > self.capacity {
            return Err(BatchError::InvalidBatchSize);
        }
        let width = self.plan.input_count();
        for lane in 0..n {
            let input = row(lane);
            let error = if input.len() != width {
                Some(ExecuteError::Numeric(RunError::InputCount))
            } else if let Some(i) = input.iter().position(|x| !x.is_finite()) {
                Some(ExecuteError::Numeric(RunError::NonfiniteInput(i)))
            } else {
                self.plan
                    .domain()
                    .and_then(|d| input.iter().zip(d).position(|(&x, b)| !b.contains(x)))
                    .map(ExecuteError::OutsideDomain)
            };
            self.status[lane] = Some(error.map_or(Ok(self.plan.variant()), Err));
            // Invalid lanes are isolated; initialize them rather than reading
            // malformed input or stale data.
            let lanes = self.inputs.iter_mut().skip(lane).step_by(self.capacity);
            if error.is_none() {
                for (slot, &value) in lanes.zip(input) {
                    *slot = value;
                }
            } else {
                for slot in lanes.take(width) {
                    *slot = 0.;
                }
            }
        }
        let simd = self.use_simd(n);
        let mut stats = BatchStats {
            rows: n,
            ..Default::default()
        };
        for i in 0..self.plan.operations().len() {
            let op = self.plan.operations()[i];
            let mut lane = 0;
            if simd {
                while lane + 1 < n {
                    let a = [
                        self.read(op.operands[0], lane),
                        self.read(op.operands[0], lane + 1),
                    ];
                    let b = if op.intrinsic.arity() == 2 {
                        [
                            self.read(op.operands[1], lane),
                            self.read(op.operands[1], lane + 1),
                        ]
                    } else {
                        a
                    };
                    // SAFETY: use_simd requires detected native SIMD support.
                    let pair = unsafe { simd_pair(op.intrinsic, a, b) };
                    self.values[i * self.capacity + lane..i * self.capacity + lane + 2]
                        .copy_from_slice(&pair);
                    stats.simd_pairs += 1;
                    lane += 2;
                }
            }
            while lane < n {
                let a = self.read(op.operands[0], lane);
                let b = if op.intrinsic.arity() == 2 {
                    self.read(op.operands[1], lane)
                } else {
                    a
                };
                self.values[i * self.capacity + lane] = op.intrinsic.apply(a, b);
                stats.scalar_evaluations += 1;
                lane += 1;
            }
            // In original operation order, latch each row's first numeric
            // failure. Other lanes continue, and failed values stay private.
            for lane in 0..n {
                if self.status[lane].is_some_and(|s| s.is_ok())
                    && !self.values[i * self.capacity + lane].is_finite()
                {
                    self.status[lane] =
                        Some(Err(ExecuteError::Numeric(RunError::NonfiniteNode(op.term))));
                }
            }
        }
        let outputs = self.plan.outputs().len();
        for lane in 0..n {
            if self.status[lane].is_some_and(|s| s.is_ok()) {
                for (i, &v) in self.plan.outputs().iter().enumerate() {
                    self.output[lane * outputs + i] = self.read(v, lane);
                }
            }
        }
        Ok(BatchOutput {
            statuses: &self.status[..n],
            values: &self.output[..n * outputs],
            width: outputs,
            stats,
        })
    }
}
/// Safety: native SIMD availability must have been checked.
unsafe fn simd_pair(op: Intrinsic, a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    // All callers detect support before entering the pair loop.
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    unsafe {
        native_pair(op, a, b)
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        [op.apply(a[0], b[0]), op.apply(a[1], b[1])]
    }
}
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn native_pair(op: Intrinsic, a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    use std::arch::aarch64::*;
    // SAFETY: NEON detected, each load/store accesses exactly two f64s.
    unsafe {
        let a = vld1q_f64(a.as_ptr());
        let b = vld1q_f64(b.as_ptr());
        let v = match op {
            Intrinsic::Identity => a,
            Intrinsic::Neg => vnegq_f64(a),
            Intrinsic::Add => vaddq_f64(a, b),
            Intrinsic::Sub => vsubq_f64(a, b),
            Intrinsic::Mul => vmulq_f64(a, b),
            Intrinsic::Div => vdivq_f64(a, b),
            // Compare/select, rather than hardware min/max: ties use the
            // second operand, including its sign of zero.
            Intrinsic::Min => vbslq_f64(vcltq_f64(a, b), a, b),
            Intrinsic::Max => vbslq_f64(vcgtq_f64(a, b), a, b),
        };
        let mut out = [0.; 2];
        vst1q_f64(out.as_mut_ptr(), v);
        out
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn native_pair(op: Intrinsic, a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 detected; unaligned loads/stores access two f64s.
    unsafe {
        let a = _mm_loadu_pd(a.as_ptr());
        let b = _mm_loadu_pd(b.as_ptr());
        let select = |mask| _mm_or_pd(_mm_and_pd(mask, a), _mm_andnot_pd(mask, b));
        let v = match op {
            Intrinsic::Identity => a,
            Intrinsic::Neg => _mm_xor_pd(a, _mm_set1_pd(-0.0)),
            Intrinsic::Add => _mm_add_pd(a, b),
            Intrinsic::Sub => _mm_sub_pd(a, b),
            Intrinsic::Mul => _mm_mul_pd(a, b),
            Intrinsic::Div => _mm_div_pd(a, b),
            Intrinsic::Min => select(_mm_cmplt_pd(a, b)),
            Intrinsic::Max => select(_mm_cmpgt_pd(a, b)),
        };
        let mut out = [0.; 2];
        _mm_storeu_pd(out.as_mut_ptr(), v);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        numeric::{Instruction, Node},
        semantic_optimizer::{Interval, Optimizer},
    };
    fn node(instruction: Instruction) -> Node {
        Node {
            instruction,
            dependencies: 0,
            ty: "T".into(),
            span: [0, 0],
            origins: vec![],
        }
    }
    #[test]
    fn native_pairs_preserve_intrinsic_bits_and_signed_zero_ties() {
        if !simd_available() {
            return;
        }
        let ops = [
            Intrinsic::Identity,
            Intrinsic::Neg,
            Intrinsic::Add,
            Intrinsic::Sub,
            Intrinsic::Mul,
            Intrinsic::Div,
            Intrinsic::Min,
            Intrinsic::Max,
        ];
        let values = [
            0.,
            -0.,
            1.,
            -1.,
            f64::from_bits(1),
            -f64::from_bits(1),
            f64::MIN_POSITIVE,
            f64::MAX,
        ];
        for op in ops {
            for &a in &values {
                for &b in &values {
                    // SAFETY: test checks simd_available before invoking.
                    let actual = unsafe { simd_pair(op, [a, b], [b, a]) };
                    for (result, expected) in
                        actual.into_iter().zip([op.apply(a, b), op.apply(b, a)])
                    {
                        if expected.is_nan() {
                            assert!(result.is_nan());
                        } else {
                            assert_eq!(result.to_bits(), expected.to_bits(), "{op:?} {a:?} {b:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn batch_matches_scalar_candidates_with_isolated_errors_and_odd_tail() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Div, 0, 1)),
            node(Instruction::Compute(Intrinsic::Neg, 2, 2)),
            node(Instruction::Compute(Intrinsic::Min, 2, 3)),
            node(Instruction::Alias(4)),
        ];
        let o = Optimizer::derive_numeric(
            &nodes,
            &[5, 0],
            2,
            &[
                Interval::new(-2., 2.).unwrap(),
                Interval::new(1., 2.).unwrap(),
            ],
        )
        .unwrap();
        let rows: &[&[f64]] = &[
            &[0., 1.],
            &[-0., 1.],
            &[1., 0.],
            &[f64::NAN, 1.],
            &[],
            &[2., 2.],
            &[1., 1.],
        ];
        for c in o.candidates() {
            let plan = c.execution_plan();
            let mut modes = vec![
                BatchMode::Scalar,
                BatchMode::Auto(BatchCosts {
                    scalar: IntrinsicCosts::uniform(10),
                    simd_pair: IntrinsicCosts::uniform(1),
                    simd_setup: 0,
                }),
                BatchMode::Auto(BatchCosts {
                    scalar: IntrinsicCosts::uniform(1),
                    simd_pair: IntrinsicCosts::uniform(100),
                    simd_setup: 100,
                }),
            ];
            if simd_available() {
                modes.push(BatchMode::Simd);
            }
            for mode in modes {
                let mut batched = plan.clone().batch_runner(7, mode).unwrap();
                let mut ordinary = c.runner();
                for slice in [rows, &rows[5..], rows] {
                    let result = batched.evaluate(slice).unwrap();
                    for (i, input) in slice.iter().enumerate() {
                        match ordinary.evaluate(input) {
                            Ok(expected) => {
                                let (v, actual) = result.row(i).unwrap().unwrap();
                                assert_eq!(v, c.variant());
                                assert!(
                                    expected
                                        .iter()
                                        .zip(actual)
                                        .all(|(a, b)| a.to_bits() == b.to_bits())
                                );
                            }
                            Err(error) => assert_eq!(result.row(i).unwrap().unwrap_err(), error),
                        }
                    }
                    assert_eq!(
                        result.stats.scalar_evaluations + 2 * result.stats.simd_pairs,
                        slice.len() * c.operations().len()
                    );
                    if mode == BatchMode::Simd && simd_available() {
                        assert!(result.stats.simd_pairs > 0);
                    }
                    if let BatchMode::Auto(costs) = mode {
                        if costs.simd_setup == 100 {
                            assert_eq!(result.stats.simd_pairs, 0);
                        } else if simd_available() {
                            assert!(result.stats.simd_pairs > 0);
                        }
                    }
                    assert!(result.row(slice.len()).is_none());
                }
                assert!(matches!(
                    batched.evaluate(&[]),
                    Err(BatchError::InvalidBatchSize)
                ));
            }
        }
    }

    #[test]
    fn structural_equivalence_ignores_domain_but_not_constant_bits() {
        let make = |constant, domain| {
            let nodes = [
                node(Instruction::Input(0)),
                node(Instruction::Constant(constant)),
                node(Instruction::Compute(Intrinsic::Add, 0, 1)),
            ];
            Optimizer::derive_numeric(&nodes, &[2], 1, &[domain])
                .unwrap()
                .candidate(Variant::General)
                .unwrap()
                .execution_plan()
                .describe()
        };
        let a = make(0., Interval::new(-1., 1.).unwrap());
        let b = make(0., Interval::new(-2., 2.).unwrap());
        let c = make(-0., Interval::new(-1., 1.).unwrap());
        assert!(a.same_structure(&b));
        assert!(!a.same_structure(&c));
    }
}
