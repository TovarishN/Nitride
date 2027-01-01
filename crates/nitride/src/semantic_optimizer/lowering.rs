//! Output-only lowering; checked graph/trace API remains unchanged.
use super::*;
use std::{cmp::Reverse, collections::BinaryHeap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Variant {
    General = 0,
    DomainPruned = 1,
    DomainSpecialized = 2,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    /// Actual emitted intrinsic evaluations.
    pub operations: usize,
    /// Input finite checks, operation finite checks, and domain comparisons.
    pub checks: usize,
    /// Peak allocated scratch registers (excludes input/output buffers).
    pub scratch_slots: usize,
}
impl Metrics {
    fn dominates(self, other: Self) -> bool {
        self.operations <= other.operations
            && self.checks <= other.checks
            && self.scratch_slots <= other.scratch_slots
            && self != other
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Input(usize),
    Constant(f64),
    Register(usize),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operation {
    pub term: TermId,
    pub span: [u32; 2],
    pub intrinsic: Intrinsic,
    pub operands: [Value; 2],
    pub destination: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Elimination {
    /// Original checked instruction is finite throughout the domain and
    /// contributes to no output of this variant.
    DeadFinite { term: TermId, span: [u32; 2] },
    /// Selected exact operand; strict comparison for first operand, ties
    /// select the second, just as the admitted min/max intrinsic does.
    RangeBranch {
        term: TermId,
        span: [u32; 2],
        replacement: TermId,
        left: Interval,
        right: Interval,
    },
    /// Selected exact operand using the correlated rounded left-right bound.
    CorrelatedBranch {
        term: TermId,
        span: [u32; 2],
        replacement: TermId,
        difference: Interval,
    },
}
#[derive(Clone, Debug)]
pub struct Candidate {
    pub(super) variant: Variant,
    pub(super) domain: Option<Vec<Interval>>,
    pub(super) input_count: usize,
    pub(super) operations: Vec<Operation>,
    pub(super) outputs: Vec<Value>,
    pub(super) metrics: Metrics,
    evidence: Vec<Elimination>,
}
impl Candidate {
    pub fn variant(&self) -> Variant {
        self.variant
    }
    pub fn domain(&self) -> Option<&[Interval]> {
        self.domain.as_deref()
    }
    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }
    pub fn outputs(&self) -> &[Value] {
        &self.outputs
    }
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }
    pub fn evidence(&self) -> &[Elimination] {
        &self.evidence
    }
}
#[derive(Debug)]
pub struct Optimizer {
    pub(super) proof: RangeProof,
    pub(super) candidates: Vec<Candidate>,
}
impl Optimizer {
    /// All alternatives use the existing checked plan as the common base.
    /// Without a whole-plan finite proof only the global General variant is
    /// admitted. No trace/derivative API is implied by output-only lowering.
    pub fn derive(graph: &Graph, domain: &[Interval]) -> Result<Self, ProofError> {
        Self::derive_numeric(
            graph.plan().nodes(),
            graph.outputs(),
            graph.inputs().len(),
            domain,
        )
    }

    /// Internal trusted lowering for already validated numeric instructions.
    pub(crate) fn derive_numeric(
        nodes: &[NumericNode],
        outputs: &[TermId],
        input_count: usize,
        domain: &[Interval],
    ) -> Result<Self, ProofError> {
        let proof = prove_numeric_ranges(nodes, outputs, input_count, domain)?;
        let kinds = if proof.all_finite() {
            &[
                Variant::General,
                Variant::DomainPruned,
                Variant::DomainSpecialized,
            ][..]
        } else {
            &[Variant::General][..]
        };
        let candidates = kinds
            .iter()
            .map(|&kind| lower(nodes, outputs, &proof, kind))
            .collect();
        Ok(Self { proof, candidates })
    }
    pub fn proof(&self) -> &RangeProof {
        &self.proof
    }
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }
    pub fn candidate(&self, variant: Variant) -> Option<&Candidate> {
        self.candidates.iter().find(|c| c.variant == variant)
    }
    /// Non-dominated alternatives; equal metric vectors keep the earlier
    /// variant (General before domain-dependent alternatives).
    pub fn pareto(&self) -> Vec<Variant> {
        self.candidates
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                !self.candidates.iter().enumerate().any(|(j, other)| {
                    other.metrics.dominates(c.metrics) || (j < *i && other.metrics == c.metrics)
                })
            })
            .map(|(_, c)| c.variant)
            .collect()
    }
}

pub(super) fn selected_operand(op: Intrinsic, a: Interval, b: Interval) -> Option<usize> {
    match op {
        Intrinsic::Min if a.max < b.min => Some(0),
        Intrinsic::Min if a.min >= b.max => Some(1),
        Intrinsic::Max if a.min > b.max => Some(0),
        Intrinsic::Max if a.max <= b.min => Some(1),
        _ => None,
    }
}

/// Internal immutable graph of the checked instructions. All input and literal
/// aliases are folded into references; only computations need registers.
fn lower(
    nodes: &[NumericNode],
    outputs: &[TermId],
    proof: &RangeProof,
    variant: Variant,
) -> Candidate {
    let n = nodes.len();
    let mut instructions: Vec<_> = nodes.iter().map(|node| node.instruction).collect();
    let mut evidence = Vec::new();
    if variant == Variant::DomainSpecialized {
        for (i, instruction) in instructions.iter_mut().enumerate() {
            if let Instruction::Compute(op @ (Intrinsic::Min | Intrinsic::Max), a, b) = *instruction
            {
                let left = proof.bounds[a].expect("whole-plan proof");
                let right = proof.bounds[b].expect("whole-plan proof");
                let branch = selected_operand(op, left, right)
                    .map(|selected| (selected, None))
                    .or_else(|| {
                        let d = proof.difference_bound(a, b)?;
                        correlation::select_by_difference(op, d).map(|selected| (selected, Some(d)))
                    });
                if let Some((selected, difference)) = branch {
                    let replacement = [a, b][selected];
                    if nodes[replacement].ty == nodes[i].ty {
                        *instruction = Instruction::Alias(replacement);
                        evidence.push(match difference {
                            Some(difference) => Elimination::CorrelatedBranch {
                                term: i,
                                span: nodes[i].span,
                                replacement,
                                difference,
                            },
                            None => Elimination::RangeBranch {
                                term: i,
                                span: nodes[i].span,
                                replacement,
                                left,
                                right,
                            },
                        });
                    }
                }
            }
        }
    }

    let mut canonical = Vec::with_capacity(n);
    for (i, instruction) in instructions.iter().enumerate() {
        canonical.push(match *instruction {
            Instruction::Alias(source) => canonical[source],
            _ => i,
        });
    }
    let mut live = vec![variant == Variant::General; n];
    for &output in outputs {
        live[canonical[output]] = true;
    }
    for i in (0..n).rev() {
        if let Instruction::Compute(_, a, b) = instructions[i] {
            if live[i] {
                live[canonical[a]] = true;
                live[canonical[b]] = true;
            } else {
                evidence.push(Elimination::DeadFinite {
                    term: i,
                    span: nodes[i].span,
                });
            }
        }
    }
    let mut last_use: Vec<_> = (0..n).collect();
    for (i, instruction) in instructions.iter().enumerate() {
        if live[i]
            && let Instruction::Compute(_, a, b) = *instruction
        {
            last_use[canonical[a]] = i;
            last_use[canonical[b]] = i;
        }
    }
    for &output in outputs {
        last_use[canonical[output]] = n;
    }

    let mut registers = vec![None; n];
    let mut free = BinaryHeap::<Reverse<usize>>::new();
    let mut allocated = 0;
    let mut operations = Vec::new();
    let value = |id: usize, registers: &[Option<usize>]| match instructions[id] {
        Instruction::Input(i) => Value::Input(i),
        Instruction::Constant(v) => Value::Constant(v),
        Instruction::Compute(..) => Value::Register(registers[id].expect("live prior computation")),
        Instruction::Alias(_) => unreachable!("canonical ID"),
    };
    for (i, instruction) in instructions.iter().enumerate() {
        if !live[i] {
            continue;
        }
        let Instruction::Compute(intrinsic, raw_a, raw_b) = *instruction else {
            continue;
        };
        let a = canonical[raw_a];
        let b = canonical[raw_b];
        let operands = [value(a, &registers), value(b, &registers)];
        // Both operands are read before destination write, so registers
        // whose final use is this computation can be recycled immediately.
        for term in [Some(a), (a != b).then_some(b)].into_iter().flatten() {
            if last_use[term] == i
                && let Some(register) = registers[term]
            {
                free.push(Reverse(register));
            }
        }
        let destination = free.pop().map_or_else(
            || {
                let r = allocated;
                allocated += 1;
                r
            },
            |Reverse(r)| r,
        );
        registers[i] = Some(destination);
        operations.push(Operation {
            term: i,
            span: nodes[i].span,
            intrinsic,
            operands,
            destination,
        });
        if last_use[i] == i {
            free.push(Reverse(destination));
        }
    }
    let outputs = outputs
        .iter()
        .map(|&id| value(canonical[id], &registers))
        .collect();
    let domain = (variant != Variant::General).then(|| proof.domain.clone());
    let metrics = Metrics {
        operations: operations.len(),
        checks: proof.domain.len() + operations.len() + domain.as_ref().map_or(0, |d| d.len() * 2),
        scratch_slots: allocated,
    };
    Candidate {
        variant,
        domain,
        input_count: proof.domain.len(),
        operations,
        outputs,
        metrics,
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn interval(min: f64, max: f64) -> Interval {
        Interval::new(min, max).unwrap()
    }
    fn node(instruction: Instruction) -> NumericNode {
        NumericNode {
            instruction,
            dependencies: 0,
            ty: "T".into(),
            span: [0, 0],
            origins: vec![],
        }
    }
    #[test]
    fn branching_requires_strict_first_operand_and_safe_ties() {
        assert_eq!(
            selected_operand(Intrinsic::Min, interval(0.0, 1.0), interval(1.0, 2.0)),
            None
        );
        assert_eq!(
            selected_operand(Intrinsic::Min, interval(1.0, 2.0), interval(0.0, 1.0)),
            Some(1)
        );
        assert_eq!(
            selected_operand(Intrinsic::Max, interval(1.0, 2.0), interval(0.0, 1.0)),
            None
        );
        assert_eq!(
            selected_operand(Intrinsic::Max, interval(0.0, 1.0), interval(1.0, 2.0)),
            Some(1)
        );
        assert_eq!(
            selected_operand(Intrinsic::Min, interval(-0.0, 0.0), interval(0.0, 0.0)),
            Some(1)
        );
        assert_eq!(
            selected_operand(Intrinsic::Max, interval(-0.0, 0.0), interval(0.0, 0.0)),
            Some(1)
        );
    }
    #[test]
    fn derives_variants_and_reuses_registers_without_discarding_outputs() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Min, 0, 1)),
            node(Instruction::Compute(Intrinsic::Add, 0, 1)), // dead
            node(Instruction::Compute(Intrinsic::Sub, 2, 1)),
            node(Instruction::Alias(4)),
        ];
        let proof = prove_numeric_ranges(
            &nodes,
            &[2, 5],
            2,
            &[interval(0.0, 1.0), interval(2.0, 3.0)],
        )
        .unwrap();
        let candidates: Vec<_> = [
            Variant::General,
            Variant::DomainPruned,
            Variant::DomainSpecialized,
        ]
        .into_iter()
        .map(|k| lower(&nodes, &[2, 5], &proof, k))
        .collect();
        assert_eq!(candidates[0].operations.len(), 3);
        assert_eq!(candidates[0].metrics.scratch_slots, 2);
        assert_eq!(candidates[1].operations.len(), 2);
        assert_eq!(candidates[1].metrics.scratch_slots, 2);
        assert_eq!(candidates[2].operations.len(), 1);
        assert_eq!(candidates[2].metrics.scratch_slots, 1);
        assert_eq!(candidates[2].outputs[0], Value::Input(0));
        assert!(matches!(
            candidates[2].evidence[0],
            Elimination::RangeBranch {
                term: 2,
                replacement: 0,
                ..
            }
        ));
        assert!(
            candidates[2]
                .evidence
                .iter()
                .any(|e| matches!(e, Elimination::DeadFinite { term: 3, .. }))
        );
        let o = Optimizer { proof, candidates };
        assert_eq!(o.pareto(), [Variant::General, Variant::DomainSpecialized]);
    }
    #[test]
    fn correlated_branches_keep_signed_zero_ties_and_guard_fallback() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Add, 0, 1)),
            node(Instruction::Compute(Intrinsic::Min, 0, 2)),
            node(Instruction::Compute(Intrinsic::Max, 0, 2)),
        ];
        let domain = [interval(-100.0, 100.0), interval(0.0, 0.0)];
        let o = Optimizer::derive_numeric(&nodes, &[3, 4], 2, &domain).unwrap();
        let proof = o.proof();
        assert_eq!(proof.difference_bound(0, 2), Some(interval(0.0, 0.0)));
        assert_eq!(
            proof.output_difference_bound(0, 1),
            Some(interval(0.0, 0.0))
        );
        assert!(proof.difference_bound(0, 100).is_none());
        let optimized = o.candidate(Variant::DomainSpecialized).unwrap();
        assert_eq!(optimized.operations.len(), 1);
        assert!(
            optimized
                .evidence()
                .iter()
                .filter(|e| matches!(e, Elimination::CorrelatedBranch { replacement: 2, .. }))
                .count()
                == 2
        );
        let mut dispatch = o.dispatcher(Variant::DomainSpecialized).unwrap();
        for row in [[-0.0, 0.0], [0.0, -0.0], [50.0, 0.0], [-100.0, 0.0]] {
            let (variant, out) = dispatch.evaluate(&row).unwrap();
            assert_eq!(variant, Variant::DomainSpecialized);
            let add = row[0] + row[1];
            assert_eq!(out[0].to_bits(), add.to_bits());
            assert_eq!(out[1].to_bits(), add.to_bits());
        }
        let (variant, out) = dispatch.evaluate(&[2.0, -1.0]).unwrap();
        assert_eq!(variant, Variant::General);
        assert_eq!(out, &[1.0, 2.0]);
        // A nonzero real offset can round away; do not select the left
        // operand based on real algebra at the binary64 precision boundary.
        let o = Optimizer::derive_numeric(
            &nodes,
            &[3],
            2,
            &[interval(2f64.powi(53), 2f64.powi(54)), interval(1.0, 1.0)],
        )
        .unwrap();
        assert!(
            o.candidate(Variant::DomainSpecialized)
                .unwrap()
                .operations
                .iter()
                .any(|op| op.intrinsic == Intrinsic::Min)
        );
    }
    #[test]
    fn guarded_execution_preserves_zero_ties_and_fallback_errors() {
        let nodes = [
            node(Instruction::Input(0)),
            node(Instruction::Input(1)),
            node(Instruction::Compute(Intrinsic::Min, 0, 1)),
            node(Instruction::Compute(Intrinsic::Mul, 0, 1)),
        ];
        let proof =
            prove_numeric_ranges(&nodes, &[2], 2, &[interval(0.0, 0.0), interval(-0.0, 0.0)])
                .unwrap();
        let candidates = [
            Variant::General,
            Variant::DomainPruned,
            Variant::DomainSpecialized,
        ]
        .into_iter()
        .map(|k| lower(&nodes, &[2], &proof, k))
        .collect();
        let o = Optimizer { proof, candidates };
        let mut dispatch = o.dispatcher(Variant::DomainSpecialized).unwrap();
        let (kind, output) = dispatch.evaluate(&[0.0, -0.0]).unwrap();
        assert_eq!(kind, Variant::DomainSpecialized);
        assert_eq!(output[0].to_bits(), (-0.0f64).to_bits());
        let (kind, output) = dispatch.evaluate(&[-1.0, 2.0]).unwrap();
        assert_eq!(kind, Variant::General);
        assert_eq!(output, &[-1.0]);
        assert_eq!(
            dispatch.evaluate(&[f64::MAX, 2.0]).unwrap_err(),
            ExecuteError::Numeric(crate::numeric::RunError::NonfiniteNode(3))
        );
        assert_eq!(
            dispatch.evaluate(&[f64::NAN, 1.0]).unwrap_err(),
            ExecuteError::Numeric(crate::numeric::RunError::NonfiniteInput(0))
        );
        assert_eq!(
            o.candidate(Variant::DomainSpecialized)
                .unwrap()
                .runner()
                .evaluate(&[1.0, 0.0])
                .unwrap_err(),
            ExecuteError::OutsideDomain(0)
        );
        assert_eq!(
            o.choose(Weights {
                operations: 10,
                checks: 0,
                scratch_slots: 1
            }),
            Variant::DomainSpecialized
        );
        assert_eq!(
            o.choose(Weights {
                operations: 0,
                checks: 10,
                scratch_slots: 0
            }),
            Variant::General
        );
        let calibration = o.calibrate(&[&[0.0, -0.0], &[-0.0, 0.0]], 3).unwrap();
        assert_eq!(calibration.samples(), 2);
        assert_eq!(calibration.measurements().len(), 3);
        assert!(o.candidate(calibration.fastest()).is_some());
        assert_eq!(
            o.calibrate(&[&[1.0, 0.0]], 3).unwrap_err(),
            CalibrationError::OutsideDomain { sample: 0 }
        );
        let cs = o.emit_csharp(Variant::DomainSpecialized).unwrap();
        assert!(cs.contains("EvaluatePreferred"));
        assert!(cs.contains("nonfinite node 3"));
        assert!(cs.contains("0x8000000000000000UL"));
    }
    #[test]
    fn register_reuse_matches_original_dags_with_repeated_and_shared_operands() {
        let domain = vec![interval(-1.0, 1.0); 3];
        let mut state = 0x1234_5678u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize
        };
        for _ in 0..64 {
            let mut nodes: Vec<_> = (0..3).map(|i| node(Instruction::Input(i))).collect();
            let mut bounds: Vec<_> = domain.iter().copied().map(Some).collect();
            for id in 3..35 {
                let a = next() % id;
                let b = next() % id;
                let op = [
                    Intrinsic::Add,
                    Intrinsic::Sub,
                    Intrinsic::Min,
                    Intrinsic::Max,
                    Intrinsic::Neg,
                    Intrinsic::Identity,
                ][next() % 6];
                let b = if op.arity() == 1 { a } else { b };
                let (instruction, bound) = if next() % 4 == 0 {
                    (Instruction::Alias(a), bounds[a])
                } else {
                    (
                        Instruction::Compute(op, a, b),
                        Some(transfer(op, bounds[a].unwrap(), bounds[b].unwrap()).unwrap()),
                    )
                };
                nodes.push(node(instruction));
                bounds.push(bound);
            }
            let outputs = vec![
                next() % nodes.len(),
                next() % nodes.len(),
                next() % nodes.len(),
                34,
            ];
            let proof = prove_numeric_ranges(&nodes, &outputs, 3, &domain).unwrap();
            assert!(proof.all_finite());
            for (rect, correlated) in bounds.iter().zip(proof.bounds()) {
                assert!(rect.unwrap().encloses(correlated.unwrap()));
            }
            let candidates: Vec<_> = [
                Variant::General,
                Variant::DomainPruned,
                Variant::DomainSpecialized,
            ]
            .into_iter()
            .map(|k| lower(&nodes, &outputs, &proof, k))
            .collect();
            let mut runners: Vec<_> = candidates.iter().map(Candidate::runner).collect();
            for _ in 0..32 {
                let input = [0; 3].map(|_| [-1.0, -0.5, -0.0, 0.0, 0.5, 1.0][next() % 6]);
                let mut reference = Vec::new();
                for node in &nodes {
                    let x = match node.instruction {
                        Instruction::Input(i) => input[i],
                        Instruction::Alias(i) => reference[i],
                        Instruction::Compute(op, a, b) => op.apply(reference[a], reference[b]),
                        Instruction::Constant(x) => x,
                    };
                    assert!(proof.bounds()[reference.len()].unwrap().contains(x));
                    reference.push(x);
                }
                for runner in &mut runners {
                    let actual = runner.evaluate(&input).unwrap();
                    for (&x, &out) in actual.iter().zip(&outputs) {
                        assert_eq!(x.to_bits(), reference[out].to_bits());
                    }
                }
            }
        }
    }
}
