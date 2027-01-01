//! Guarded unified execution. Staged roots are private and are published only
//! after all original numeric and policy checks succeed.
use super::*;
use crate::{
    numeric::RunError as NumericError,
    semantic_optimizer::{
        Calibration, CalibrationError, Dispatcher, ExecuteError, ExecutionPlanInfo,
        IncrementalDispatcher, ParallelDispatcher, RecomputeStats, validate_calibration_shape,
    },
    synthesis::{RunError, constrained::PolicyRunError},
};
use std::fmt::Write as _;

pub struct PipelineRunner<'a> {
    compiled: &'a CompiledPolicy,
    dispatcher: Dispatcher<'a>,
}
pub(super) fn map_error(
    compiled: &CompiledPolicy,
    actual: usize,
    error: ExecuteError,
) -> PolicyRunError {
    let plan = compiled.policy.plan();
    let error = match error {
        ExecuteError::Numeric(NumericError::InputCount) => RunError::InputCount {
            expected: plan.inputs().len(),
            actual,
        },
        ExecuteError::Numeric(NumericError::NonfiniteInput(index)) => RunError::NonfiniteInput {
            slot: plan.inputs()[index],
        },
        ExecuteError::Numeric(NumericError::NonfiniteNode(term)) => match compiled.origins[term] {
            TermOrigin::Rule { rule, span, .. } => RunError::NonfiniteRule { rule, span },
            TermOrigin::Input { slot, .. } => RunError::NonfiniteInput { slot },
        },
        ExecuteError::OutsideDomain(_) => {
            unreachable!("dispatcher checks immutable inputs before domain execution")
        }
    };
    PolicyRunError::Numeric(error)
}
impl PipelineRunner<'_> {
    /// Output order and failures match the original PolicyPlan, even if a
    /// specialized variant applies. Hidden constraint roots are not exposed.
    pub fn evaluate(&mut self, input: &[f64]) -> Result<(Variant, &[f64]), PolicyRunError> {
        let compiled = self.compiled;
        let (variant, staged) = self
            .dispatcher
            .evaluate(input)
            .map_err(|error| map_error(compiled, input.len(), error))?;
        validate_policy(compiled, staged)?;
        Ok((variant, &staged[..compiled.policy.plan().outputs().len()]))
    }
}
pub(super) fn validate_policy(
    compiled: &CompiledPolicy,
    staged: &[f64],
) -> Result<(), PolicyRunError> {
    for (index, c) in compiled.policy.constraints().iter().enumerate() {
        if !c
            .predicate
            .holds_with(|slot| staged[compiled.stage_index[slot.0].expect("constraint root")])
        {
            return Err(PolicyRunError::Constraint {
                index,
                span: c.span,
            });
        }
    }
    Ok(())
}

pub struct IncrementalPipelineRunner<'a> {
    compiled: &'a CompiledPolicy,
    dispatcher: IncrementalDispatcher,
}
impl IncrementalPipelineRunner<'_> {
    pub(super) fn prepare(&mut self, input: &[f64]) -> Result<(Variant, &[f64]), PolicyRunError> {
        let (variant, staged) = self
            .dispatcher
            .prepare(input)
            .map_err(|error| map_error(self.compiled, input.len(), error))?;
        validate_policy(self.compiled, staged)?;
        Ok((
            variant,
            &staged[..self.compiled.policy.plan().outputs().len()],
        ))
    }
    pub(super) fn commit(&mut self, variant: Variant, input: &[f64]) -> (RecomputeStats, &[f64]) {
        let (stats, out) = self.dispatcher.commit(variant, input);
        (stats, &out[..self.compiled.policy.plan().outputs().len()])
    }
    pub fn evaluate(
        &mut self,
        input: &[f64],
    ) -> Result<(Variant, RecomputeStats, &[f64]), PolicyRunError> {
        let (variant, _) = self.prepare(input)?;
        let (stats, out) = self.commit(variant, input);
        Ok((variant, stats, out))
    }
    pub fn reset(&mut self) {
        self.dispatcher.reset();
    }
}
/// Native bounded parallel execution with the same policy guard wrapper.
pub struct ParallelPipelineRunner<'a> {
    compiled: &'a CompiledPolicy,
    dispatcher: ParallelDispatcher,
}
impl ParallelPipelineRunner<'_> {
    pub fn evaluate(&mut self, input: &[f64]) -> Result<(Variant, &[f64]), PolicyRunError> {
        let (variant, staged) = self
            .dispatcher
            .evaluate(input)
            .map_err(|error| map_error(self.compiled, input.len(), error))?;
        validate_policy(self.compiled, staged)?;
        Ok((
            variant,
            &staged[..self.compiled.policy.plan().outputs().len()],
        ))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineCalibrationError {
    Core(CalibrationError),
    Policy {
        sample: usize,
        error: PolicyRunError,
    },
}
impl CompiledPolicy {
    pub fn parallel_runner(&self, workers: usize) -> Option<ParallelPipelineRunner<'_>> {
        Some(ParallelPipelineRunner {
            compiled: self,
            dispatcher: self
                .optimizer
                .parallel_dispatcher(self.preferred, workers)?,
        })
    }
    /// Inspect the direct core, including private staged constraint roots.
    pub fn execution_plan(&self, variant: Variant) -> Option<ExecutionPlanInfo> {
        self.optimizer
            .candidate(variant)
            .map(|c| c.execution_plan().describe())
    }
    pub fn incremental_runner(&self) -> IncrementalPipelineRunner<'_> {
        IncrementalPipelineRunner {
            compiled: self,
            dispatcher: self
                .optimizer
                .incremental_dispatcher(self.preferred)
                .expect("selected variant"),
        }
    }
    pub fn runner(&self) -> PipelineRunner<'_> {
        self.runner_with_variant(self.preferred)
            .expect("selected variant")
    }
    pub fn runner_with_variant(&self, preferred: Variant) -> Option<PipelineRunner<'_>> {
        if !self.preference_allowed(preferred) {
            return None;
        }
        Some(PipelineRunner {
            compiled: self,
            dispatcher: self.optimizer.dispatcher(preferred)?,
        })
    }
    /// Check every proposed calibration row against the original guarded
    /// policy first. Timing remains a direct core measurement (staged roots
    /// included), not a measurement of dispatch or policy guard overhead.
    pub fn calibrate(
        &self,
        samples: &[&[f64]],
        rounds: usize,
    ) -> Result<Calibration, PipelineCalibrationError> {
        validate_calibration_shape(samples.len(), rounds)
            .map_err(PipelineCalibrationError::Core)?;
        // The global reference is allowed internally even when not an eligible
        // in-domain preference. Return timing preferences only for eligible variants.
        let mut runner = PipelineRunner {
            compiled: self,
            dispatcher: self
                .optimizer
                .dispatcher(Variant::General)
                .expect("general"),
        };
        for (sample, row) in samples.iter().enumerate() {
            runner
                .evaluate(row)
                .map_err(|error| PipelineCalibrationError::Policy { sample, error })?;
        }
        self.optimizer
            .calibrate(samples, rounds)
            .map(|report| report.retain_variants(|v| self.preference_allowed(v)))
            .map_err(PipelineCalibrationError::Core)
    }
    /// The public wrapper always checks policy, including general fallback.
    /// The nested core is private. Stack staging (at most 64 slots) keeps
    /// hidden constraint operands out of the public output ABI.
    pub fn emit_csharp(&self) -> String {
        self.emit_csharp_with_variant(self.preferred)
            .expect("selected variant")
    }

    pub fn emit_csharp_with_variant(&self, preferred: Variant) -> Option<String> {
        let mut code =
            String::from("// Generated by Nitride unified policy pipeline.\nusing System;\n");
        code.push_str(
            &self.emit_policy_class(preferred, "public static class NitrideUnifiedPlan")?,
        );
        Some(code)
    }
    pub(super) fn emit_policy_class(
        &self,
        preferred: Variant,
        declaration: &str,
    ) -> Option<String> {
        if !self.preference_allowed(preferred) {
            return None;
        }
        let plan = self.policy.plan();
        let inputs: Vec<_> = plan.inputs().iter().map(|s| s.0).collect();
        let rules: Vec<_> = self
            .origins
            .iter()
            .map(|origin| match *origin {
                TermOrigin::Input { .. } => None,
                TermOrigin::Rule { rule, .. } => Some(rule.0),
            })
            .collect();
        let core = self
            .optimizer
            .emit_nested_csharp(preferred, &inputs, &rules)?;
        let mut code = format!(
            "{declaration} {{\n    public static int Evaluate(ReadOnlySpan<double> input, Span<double> output) {{\n"
        );
        writeln!(code, "        if (input.Length != {} || output.Length != {}) throw new ArgumentException(\"span length mismatch\");", inputs.len(), plan.outputs().len()).unwrap();
        writeln!(
            code,
            "        Span<double> staged = stackalloc double[{}];",
            self.staged_roles.len()
        )
        .unwrap();
        code.push_str("        int variant = Core.Evaluate(input, staged);\n");
        for (index, c) in self.policy.constraints().iter().enumerate() {
            let expression = c.predicate.emit_expression(|slot| {
                format!(
                    "staged[{}]",
                    self.stage_index[slot.0].expect("constraint root")
                )
            });
            writeln!(code, "        if (!({expression})) throw new ArithmeticException(\"policy constraint {index} at {}..{}\");", c.span[0], c.span[1]).unwrap();
        }
        writeln!(
            code,
            "        staged[..{}].CopyTo(output);\n        return variant;\n    }}",
            plan.outputs().len()
        )
        .unwrap();
        code.push_str(&core);
        code.push_str("}\n");
        Some(code)
    }
}
