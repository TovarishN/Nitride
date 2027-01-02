//! Reusable output-only execution, guarded dispatch and C# emission.
use super::*;
use crate::numeric::RunError;
use std::{fmt::Write as _, hint::black_box, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecuteError {
    Numeric(RunError),
    OutsideDomain(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Weights {
    pub operations: u32,
    pub checks: u32,
    pub scratch_slots: u32,
}
impl Weights {
    pub(crate) fn score(self, metrics: Metrics) -> u64 {
        u64::from(self.operations) * metrics.operations as u64
            + u64::from(self.checks) * metrics.checks as u64
            + u64::from(self.scratch_slots) * metrics.scratch_slots as u64
    }
}
pub struct CandidateRunner<'a> {
    candidate: &'a Candidate,
    scratch: Vec<f64>,
    output: Vec<f64>,
}
fn read(value: Value, input: &[f64], scratch: &[f64]) -> f64 {
    match value {
        Value::Input(i) => input[i],
        Value::Constant(x) => x,
        Value::Register(r) => scratch[r],
    }
}
fn in_domain(input: &[f64], domain: &[Interval]) -> bool {
    input.len() == domain.len() && input.iter().zip(domain).all(|(&x, &b)| b.contains(x))
}
#[derive(Default)]
struct EmissionLabels<'a> {
    input_slots: Option<&'a [usize]>,
    rule_ids: Option<&'a [Option<usize>]>,
}
impl EmissionLabels<'_> {
    fn input(&self, index: usize) -> String {
        match self.input_slots {
            Some(slots) => format!("nonfinite input slot {}", slots[index]),
            None => format!("nonfinite input {index}"),
        }
    }
    fn node(&self, op: &Operation) -> (String, String) {
        if let Some(ids) = self.rule_ids {
            let rule = ids[op.term].expect("synthesis computation has rule provenance");
            (
                format!(
                    "synthesis rule {rule}, .nsynth bytes {}..{}",
                    op.span[0], op.span[1]
                ),
                format!("nonfinite rule {rule} at {}..{}", op.span[0], op.span[1]),
            )
        } else {
            (
                format!(
                    "HIR {}, joined bytes {}..{}",
                    op.term, op.span[0], op.span[1]
                ),
                format!("nonfinite node {}", op.term),
            )
        }
    }
}
impl Candidate {
    pub fn runner(&self) -> CandidateRunner<'_> {
        CandidateRunner {
            candidate: self,
            scratch: vec![0.0; self.metrics.scratch_slots],
            output: vec![0.0; self.outputs.len()],
        }
    }
    /// Standalone checked candidate. Direct domain variants reject inputs
    /// outside their certificate; use the optimizer dispatcher for fallback.
    pub fn emit_csharp(&self) -> String {
        let mut code = String::from(
            "// Nitride output-only optimized plan.\nusing System;\npublic static class NitrideOptimizedCandidate {\n",
        );
        self.emit_method(&mut code, "public", "Evaluate", &EmissionLabels::default());
        code.push_str("}\n");
        code
    }
    fn emit_method(
        &self,
        code: &mut String,
        visibility: &str,
        name: &str,
        labels: &EmissionLabels<'_>,
    ) {
        writeln!(code, "    {visibility} static void {name}(ReadOnlySpan<double> input, Span<double> output) {{").unwrap();
        writeln!(code, "        if (input.Length != {} || output.Length != {}) throw new ArgumentException(\"slot count\");", self.input_count, self.outputs.len()).unwrap();
        for i in 0..self.input_count {
            writeln!(code, "        double i{i} = input[{i}];\n        if (!double.IsFinite(i{i})) throw new ArithmeticException(\"{}\");", labels.input(i)).unwrap();
        }
        if let Some(domain) = &self.domain {
            for (i, &bound) in domain.iter().enumerate() {
                writeln!(
                    code,
                    "        if (!({})) throw new ArgumentException(\"outside domain {i}\");",
                    bound_expression(&format!("i{i}"), bound)
                )
                .unwrap();
            }
        }
        for r in 0..self.metrics.scratch_slots {
            writeln!(code, "        double r{r};").unwrap();
        }
        for op in &self.operations {
            let a = value_expression(op.operands[0]);
            let b = value_expression(op.operands[1]);
            let dest = op.destination;
            let (origin, failure) = labels.node(op);
            writeln!(code, "        // {origin}\n        r{dest} = {};\n        if (!double.IsFinite(r{dest})) throw new ArithmeticException(\"{failure}\");", op.intrinsic.emit(&a, &b)).unwrap();
        }
        // All input values were snapshotted. Outputs cannot change reads,
        // even when caller input/output spans overlap.
        for (i, &value) in self.outputs.iter().enumerate() {
            writeln!(code, "        output[{i}] = {};", value_expression(value)).unwrap();
        }
        code.push_str("    }\n");
    }
}
fn literal(x: f64) -> String {
    format!(
        "BitConverter.Int64BitsToDouble(unchecked((long)0x{:016X}UL))",
        x.to_bits()
    )
}
fn value_expression(value: Value) -> String {
    match value {
        Value::Input(i) => format!("i{i}"),
        Value::Constant(x) => literal(x),
        Value::Register(r) => format!("r{r}"),
    }
}
fn bound_expression(name: &str, bound: Interval) -> String {
    format!(
        "{name} >= {} && {name} <= {}",
        literal(bound.min),
        literal(bound.max)
    )
}
impl CandidateRunner<'_> {
    pub fn evaluate(&mut self, input: &[f64]) -> Result<&[f64], ExecuteError> {
        if input.len() != self.candidate.input_count {
            return Err(ExecuteError::Numeric(RunError::InputCount));
        }
        for (i, &x) in input.iter().enumerate() {
            if !x.is_finite() {
                return Err(ExecuteError::Numeric(RunError::NonfiniteInput(i)));
            }
        }
        if let Some(domain) = &self.candidate.domain {
            for (i, (&x, &b)) in input.iter().zip(domain).enumerate() {
                if !b.contains(x) {
                    return Err(ExecuteError::OutsideDomain(i));
                }
            }
        }
        for op in &self.candidate.operations {
            let a = read(op.operands[0], input, &self.scratch);
            let b = read(op.operands[1], input, &self.scratch);
            let x = op.intrinsic.apply(a, b);
            if !x.is_finite() {
                return Err(ExecuteError::Numeric(RunError::NonfiniteNode(op.term)));
            }
            self.scratch[op.destination] = x;
        }
        for (output, &value) in self.output.iter_mut().zip(&self.candidate.outputs) {
            *output = read(value, input, &self.scratch);
        }
        Ok(&self.output)
    }
}

/// A chosen domain variant plus the global checked fallback. Invalid inputs
/// go through the global validator, preserving its error identity/order.
pub struct Dispatcher<'a> {
    general: CandidateRunner<'a>,
    preferred: Option<CandidateRunner<'a>>,
}
impl Dispatcher<'_> {
    pub fn evaluate(&mut self, input: &[f64]) -> Result<(Variant, &[f64]), ExecuteError> {
        if let Some(preferred) = &mut self.preferred
            && in_domain(
                input,
                preferred.candidate.domain.as_ref().expect("domain variant"),
            )
        {
            return Ok((preferred.candidate.variant, preferred.evaluate(input)?));
        }
        Ok((Variant::General, self.general.evaluate(input)?))
    }
}
impl Optimizer {
    /// Deterministic preference among non-dominated alternatives; metrics
    /// are static counts, not measured timings.
    pub fn choose(&self, weights: Weights) -> Variant {
        self.pareto()
            .into_iter()
            .min_by_key(|&variant| {
                (
                    weights.score(self.candidate(variant).unwrap().metrics),
                    variant,
                )
            })
            .expect("general candidate")
    }
    pub fn dispatcher(&self, preferred: Variant) -> Option<Dispatcher<'_>> {
        let chosen = self.candidate(preferred)?;
        Some(Dispatcher {
            general: self.candidate(Variant::General).unwrap().runner(),
            preferred: (preferred != Variant::General).then(|| chosen.runner()),
        })
    }
    /// Emit guarded dispatch with the same chosen variant and unrestricted
    /// checked fallback. Evaluate returns 0=general, 1=pruned, 2=specialized.
    pub fn emit_csharp(&self, preferred: Variant) -> Option<String> {
        let mut code = String::from("// Nitride guarded semantic optimization.\nusing System;\n");
        self.emit_class(
            &mut code,
            preferred,
            "public static class NitrideOptimizedPlan",
            &EmissionLabels::default(),
        )?;
        Some(code)
    }
    /// Private nested dispatcher for a trusted validated synthesis adapter.
    pub(crate) fn emit_nested_csharp(
        &self,
        preferred: Variant,
        input_slots: &[usize],
        rule_ids: &[Option<usize>],
    ) -> Option<String> {
        let mut code = String::new();
        let labels = EmissionLabels {
            input_slots: Some(input_slots),
            rule_ids: Some(rule_ids),
        };
        self.emit_class(&mut code, preferred, "private static class Core", &labels)?;
        Some(code)
    }
    fn emit_class(
        &self,
        code: &mut String,
        preferred: Variant,
        declaration: &str,
        labels: &EmissionLabels<'_>,
    ) -> Option<()> {
        let chosen = self.candidate(preferred)?;
        let general = self.candidate(Variant::General).unwrap();
        writeln!(code, "{declaration} {{").unwrap();
        code.push_str(
            "    public static int Evaluate(ReadOnlySpan<double> input, Span<double> output) {\n",
        );
        if let Some(domain) = &chosen.domain {
            write!(code, "        if (input.Length == {}", domain.len()).unwrap();
            for (i, &bound) in domain.iter().enumerate() {
                write!(
                    code,
                    " && {}",
                    bound_expression(&format!("input[{i}]"), bound)
                )
                .unwrap();
            }
            writeln!(
                code,
                ") {{ EvaluatePreferred(input, output); return {}; }}",
                preferred as usize
            )
            .unwrap();
        }
        code.push_str("        EvaluateGeneral(input, output); return 0;\n    }\n");
        general.emit_method(code, "private", "EvaluateGeneral", labels);
        if chosen.domain.is_some() {
            chosen.emit_method(code, "private", "EvaluatePreferred", labels);
        }
        code.push_str("}\n");
        Some(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalibrationError {
    SampleCount,
    RoundCount,
    OutsideDomain {
        sample: usize,
    },
    Evaluation {
        variant: Variant,
        sample: usize,
        error: ExecuteError,
    },
    OutputMismatch {
        variant: Variant,
        sample: usize,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measurement {
    pub variant: Variant,
    /// Median elapsed nanoseconds for one full batch.
    pub median_batch_ns: u128,
}
#[derive(Clone, Debug)]
pub struct Calibration {
    samples: usize,
    rounds: usize,
    measurements: Vec<Measurement>,
}
impl Calibration {
    pub fn samples(&self) -> usize {
        self.samples
    }
    pub fn rounds(&self) -> usize {
        self.rounds
    }
    pub fn measurements(&self) -> &[Measurement] {
        &self.measurements
    }
    pub(crate) fn retain_variants(mut self, eligible: impl Fn(Variant) -> bool) -> Self {
        self.measurements.retain(|m| eligible(m.variant));
        self
    }
    /// A workload-local empirical preference, not a correctness certificate
    /// or a prediction for another machine, backend or input distribution.
    pub fn fastest(&self) -> Variant {
        self.measurements
            .iter()
            .min_by_key(|m| (m.median_batch_ns, m.variant))
            .expect("general measurement")
            .variant
    }
}
pub(crate) fn validate_calibration_shape(
    samples: usize,
    rounds: usize,
) -> Result<(), CalibrationError> {
    if !(1..=256).contains(&samples) {
        return Err(CalibrationError::SampleCount);
    }
    if !(3..=9).contains(&rounds) || rounds.is_multiple_of(2) {
        return Err(CalibrationError::RoundCount);
    }
    Ok(())
}
impl Optimizer {
    /// Measure already derived and verified candidates using caller-supplied
    /// in-domain rows. Warm up and bit-compare before measuring; candidate
    /// order rotates each round to reduce systematic first/last bias.
    /// No timing threshold or measured preference affects correctness.
    pub fn calibrate(
        &self,
        samples: &[&[f64]],
        rounds: usize,
    ) -> Result<Calibration, CalibrationError> {
        validate_calibration_shape(samples.len(), rounds)?;
        let mut general = self.candidates[0].runner();
        let mut runners: Vec<_> = self.candidates.iter().map(Candidate::runner).collect();
        for (sample, row) in samples.iter().enumerate() {
            if !in_domain(row, self.proof.domain()) {
                return Err(CalibrationError::OutsideDomain { sample });
            }
            let expected = general
                .evaluate(row)
                .map_err(|error| CalibrationError::Evaluation {
                    variant: Variant::General,
                    sample,
                    error,
                })?;
            for runner in &mut runners {
                let variant = runner.candidate.variant;
                let actual =
                    runner
                        .evaluate(row)
                        .map_err(|error| CalibrationError::Evaluation {
                            variant,
                            sample,
                            error,
                        })?;
                if !actual
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
                {
                    return Err(CalibrationError::OutputMismatch { variant, sample });
                }
            }
        }
        let mut timings = vec![vec![]; runners.len()];
        for round in 0..rounds {
            for offset in 0..runners.len() {
                let i = (round + offset) % runners.len();
                let runner = &mut runners[i];
                let variant = runner.candidate.variant;
                let start = Instant::now();
                for (sample, row) in samples.iter().enumerate() {
                    let output = runner.evaluate(black_box(row)).map_err(|error| {
                        CalibrationError::Evaluation {
                            variant,
                            sample,
                            error,
                        }
                    })?;
                    black_box(output);
                }
                timings[i].push(start.elapsed().as_nanos());
            }
        }
        let measurements = timings
            .into_iter()
            .zip(&self.candidates)
            .map(|(mut times, candidate)| {
                times.sort_unstable();
                Measurement {
                    variant: candidate.variant,
                    median_batch_ns: times[rounds / 2],
                }
            })
            .collect();
        Ok(Calibration {
            samples: samples.len(),
            rounds,
            measurements,
        })
    }
}
