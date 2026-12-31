//! Bounded native scoped-worker execution of the versioned scalar DAG.
use super::{
    ExecuteError, ExecutionPlan, IntrinsicCosts, Optimizer, PlanValue, PlannedOperation, Variant,
};
use crate::numeric::RunError;

pub const MAX_PARALLEL_WORKERS: usize = 8;
pub fn parallel_workers_supported(workers: usize) -> bool {
    !cfg!(target_family = "wasm") && (2..=MAX_PARALLEL_WORKERS).contains(&workers)
}

/// Static model of the actual contiguous layer chunks. Span is the sum
/// of the maximum lane cost per layer, not a measured execution time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParallelCost {
    pub intrinsic_work: u128,
    pub span: u128,
    pub worker_launches: usize,
    pub barriers: usize,
    pub value_buffer_bytes: usize,
}
impl ExecutionPlan {
    pub fn parallel_cost(&self, workers: usize, prices: IntrinsicCosts) -> Option<ParallelCost> {
        if !parallel_workers_supported(workers) {
            return None;
        }
        let mut cost = ParallelCost::default();
        for level in self.levels() {
            let width = level.len();
            let chunk = width.div_ceil(workers);
            let mut max = 0;
            let mut lanes = 0;
            for ids in level.chunks(chunk) {
                let lane: u128 = ids
                    .iter()
                    .map(|&i| u128::from(prices.cost(self.operations()[i].intrinsic)))
                    .sum();
                cost.intrinsic_work += lane;
                max = max.max(lane);
                lanes += 1;
            }
            cost.span += max;
            if lanes > 1 {
                cost.worker_launches += lanes - 1;
                cost.barriers += 1;
            }
        }
        cost.value_buffer_bytes = 8
            * (self.operations().len()
                + self.levels().iter().map(Vec::len).max().unwrap_or(0)
                + self.outputs().len());
        Some(cost)
    }
    pub fn parallel_runner(self, workers: usize) -> Option<ParallelRunner> {
        if !parallel_workers_supported(workers) {
            return None;
        }
        let values = vec![0.0; self.operations().len()];
        let wave = vec![0.0; self.levels().iter().map(Vec::len).max().unwrap_or(0)];
        let output = vec![0.0; self.outputs().len()];
        Some(ParallelRunner {
            plan: self,
            workers,
            values,
            wave,
            output,
            stats: ParallelRunStats::default(),
        })
    }
}
/// Actual successful launches and serial fallback layers in the last
/// accepted direct-core evaluation (not modeled prices).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParallelRunStats {
    pub worker_launches: usize,
    pub parallel_layers: usize,
    pub fallback_layers: usize,
}
pub struct ParallelRunner {
    plan: ExecutionPlan,
    workers: usize,
    values: Vec<f64>,
    wave: Vec<f64>,
    output: Vec<f64>,
    stats: ParallelRunStats,
}
fn read(v: PlanValue, input: &[f64], values: &[f64]) -> f64 {
    match v {
        PlanValue::Input(i) => input[i],
        PlanValue::Constant(x) => x,
        PlanValue::Result(i) => values[i],
    }
}
fn calculate(
    ids: &[usize],
    out: &mut [f64],
    operations: &[PlannedOperation],
    input: &[f64],
    values: &[f64],
) {
    for (&id, result) in ids.iter().zip(out) {
        let op = operations[id];
        let a = read(op.operands[0], input, values);
        // The unused operand of a unary op may not belong to an earlier layer.
        let b = if op.intrinsic.arity() == 2 {
            read(op.operands[1], input, values)
        } else {
            a
        };
        *result = op.intrinsic.apply(a, b);
    }
}
fn execute_layer(
    ids: &[usize],
    out: &mut [f64],
    operations: &[PlannedOperation],
    input: &[f64],
    values: &[f64],
    workers: usize,
) -> ParallelRunStats {
    if ids.len() <= 1 {
        calculate(ids, out, operations, input, values);
        return ParallelRunStats::default();
    }
    let chunk = ids.len().div_ceil(workers);
    // Each worker reads immutable earlier layers and writes a disjoint
    // slice of the wave buffer. The caller runs one lane. If an OS thread
    // cannot be launched, join successful workers and recompute the layer
    // synchronously; do not make platform scheduling a numeric error.
    let (completed, launches) = std::thread::scope(|scope| {
        let mut launches = 0;
        let mut lanes = ids.chunks(chunk).zip(out.chunks_mut(chunk));
        let (first, first_out) = lanes.next().expect("nonempty layer");
        for (ids, out) in lanes {
            if std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    calculate(ids, out, operations, input, values)
                })
                .is_err()
            {
                return (false, launches);
            }
            launches += 1;
        }
        calculate(first, first_out, operations, input, values);
        (true, launches)
    });
    if !completed {
        calculate(ids, out, operations, input, values);
    }
    ParallelRunStats {
        worker_launches: launches,
        parallel_layers: usize::from(completed),
        fallback_layers: usize::from(!completed),
    }
}
impl ParallelRunner {
    pub fn plan(&self) -> &ExecutionPlan {
        &self.plan
    }
    pub fn last_stats(&self) -> ParallelRunStats {
        self.stats
    }
    pub fn evaluate(&mut self, input: &[f64]) -> Result<&[f64], ExecuteError> {
        if input.len() != self.plan.input_count() {
            return Err(ExecuteError::Numeric(RunError::InputCount));
        }
        for (i, &x) in input.iter().enumerate() {
            if !x.is_finite() {
                return Err(ExecuteError::Numeric(RunError::NonfiniteInput(i)));
            }
        }
        if let Some(domain) = self.plan.domain() {
            for (i, (&x, b)) in input.iter().zip(domain).enumerate() {
                if !b.contains(x) {
                    return Err(ExecuteError::OutsideDomain(i));
                }
            }
        }
        let mut first_failure = None;
        let mut stats = ParallelRunStats::default();
        for layer in self.plan.levels() {
            let wave = &mut self.wave[..layer.len()];
            let executed = execute_layer(
                layer,
                wave,
                self.plan.operations(),
                input,
                &self.values,
                self.workers,
            );
            stats.worker_launches += executed.worker_launches;
            stats.parallel_layers += executed.parallel_layers;
            stats.fallback_layers += executed.fallback_layers;
            for (&id, &x) in layer.iter().zip(wave.iter()) {
                self.values[id] = x;
                if !x.is_finite() {
                    first_failure = Some(first_failure.map_or(id, |old: usize| old.min(id)));
                }
            }
        }
        // The layer schedule can encounter a later original-order error
        // earlier. Report the lowest original operation index, even when
        // independent shallow layers fail before a deeper earlier node.
        if let Some(id) = first_failure {
            return Err(ExecuteError::Numeric(RunError::NonfiniteNode(
                self.plan.operations()[id].term,
            )));
        }
        for (output, &v) in self.output.iter_mut().zip(self.plan.outputs()) {
            *output = read(v, input, &self.values);
        }
        self.stats = stats;
        Ok(&self.output)
    }
}
pub(crate) struct ParallelDispatcher {
    general: ParallelRunner,
    preferred: Option<ParallelRunner>,
}
impl Optimizer {
    pub(crate) fn parallel_dispatcher(
        &self,
        preferred: Variant,
        workers: usize,
    ) -> Option<ParallelDispatcher> {
        let chosen = self.candidate(preferred)?;
        Some(ParallelDispatcher {
            general: self
                .candidate(Variant::General)?
                .execution_plan()
                .parallel_runner(workers)?,
            preferred: if preferred == Variant::General {
                None
            } else {
                Some(chosen.execution_plan().parallel_runner(workers)?)
            },
        })
    }
}
impl ParallelDispatcher {
    pub(crate) fn evaluate(&mut self, input: &[f64]) -> Result<(Variant, &[f64]), ExecuteError> {
        if let Some(p) = &mut self.preferred
            && input.len() == p.plan.input_count()
            && input
                .iter()
                .zip(p.plan.domain().expect("domain variant"))
                .all(|(&x, b)| b.contains(x))
        {
            return Ok((p.plan.variant(), p.evaluate(input)?));
        }
        Ok((Variant::General, self.general.evaluate(input)?))
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::{
        numeric::{Instruction, Intrinsic, Node},
        semantic_optimizer::Interval,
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
    fn parallel_layers_preserve_original_error_order_and_bitwise_outputs() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Add, 0, 0)),
            node(Instruction::Compute(Intrinsic::Div, 2, 1)), // earlier, deeper failure
            node(Instruction::Compute(Intrinsic::Div, 0, 1)), // later, shallower failure
        ];
        let o = Optimizer::derive_numeric(
            &nodes,
            &[3, 4],
            2,
            &[
                Interval::new(-2., 2.).unwrap(),
                Interval::new(-1., 1.).unwrap(),
            ],
        )
        .unwrap();
        let c = o.candidate(Variant::General).unwrap();
        let plan = c.execution_plan();
        assert_eq!(plan.levels(), &[vec![0, 2], vec![1]]);
        let prices = IntrinsicCosts {
            add: 3,
            div: 10,
            ..IntrinsicCosts::uniform(1)
        };
        assert_eq!(
            plan.parallel_cost(2, prices),
            Some(ParallelCost {
                intrinsic_work: 23,
                span: 20,
                worker_launches: 1,
                barriers: 1,
                value_buffer_bytes: 56,
            })
        );
        assert!(plan.parallel_cost(1, prices).is_none());
        assert!(plan.clone().parallel_runner(9).is_none());
        let mut r = plan.parallel_runner(2).unwrap();
        let mut serial = c.runner();
        assert_eq!(
            r.evaluate(&[1., 0.]).unwrap_err(),
            ExecuteError::Numeric(RunError::NonfiniteNode(3))
        );
        assert_eq!(
            r.evaluate(&[1., 0.]).unwrap_err(),
            serial.evaluate(&[1., 0.]).unwrap_err()
        );
        assert_eq!(
            r.evaluate(&[f64::NAN, 0.]).unwrap_err(),
            serial.evaluate(&[f64::NAN, 0.]).unwrap_err()
        );
        let mut launched = 0;
        let mut fallback = 0;
        for i in 0..128 {
            let a = if i % 3 == 0 {
                -0.0
            } else {
                f64::from(i % 17) / 8.
            };
            let b = if i % 2 == 0 { -1.0 } else { 1.0 };
            let row = [a, b];
            assert!(
                r.evaluate(&row)
                    .unwrap()
                    .iter()
                    .zip(serial.evaluate(&row).unwrap())
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
            launched += r.last_stats().worker_launches;
            fallback += r.last_stats().fallback_layers;
        }
        assert_eq!(launched + fallback, 128);
        println!("native parallel launches: {launched}; serial fallback layers: {fallback}");
    }

    #[test]
    fn all_variants_and_worker_counts_preserve_aliases() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Min, 0, 1)),
            node(Instruction::Compute(Intrinsic::Max, 0, 1)),
            node(Instruction::Compute(Intrinsic::Neg, 0, 0)),
            node(Instruction::Compute(Intrinsic::Mul, 0, 1)),
            node(Instruction::Compute(Intrinsic::Add, 2, 3)),
            node(Instruction::Alias(5)),
        ];
        let o = Optimizer::derive_numeric(
            &nodes,
            &[6, 7, 4, 0],
            2,
            &[
                Interval::new(-1., 0.).unwrap(),
                Interval::new(0., 1.).unwrap(),
            ],
        )
        .unwrap();
        for c in o.candidates() {
            for workers in [2, 3, 8] {
                let mut parallel = c.execution_plan().parallel_runner(workers).unwrap();
                let mut sequential = c.runner();
                for i in 0..64 {
                    let row = [-f64::from(i % 17) / 16., f64::from(i % 13) / 16.];
                    assert!(
                        parallel
                            .evaluate(&row)
                            .unwrap()
                            .iter()
                            .zip(sequential.evaluate(&row).unwrap())
                            .all(|(a, b)| a.to_bits() == b.to_bits())
                    );
                }
            }
        }
    }
}
