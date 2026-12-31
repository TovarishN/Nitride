//! Experimental, finite-f64 backend for explicitly admitted pure operations.
//! The caller owns the semantic contract between an intrinsic and the catalog.
//! This is an in-memory execution plan, not a serialized IR or host ABI.
use crate::{
    Diagnostic, HirKind, HostBinding, HostValue, Program, Signature, preflight_with_values,
};
use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Intrinsic {
    Identity,
    Neg,
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
}
impl Intrinsic {
    pub(crate) fn handler(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Neg => "neg",
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
            Self::Min => "min",
            Self::Max => "max",
        }
    }

    pub(crate) fn arity(self) -> usize {
        match self {
            Self::Identity | Self::Neg => 1,
            _ => 2,
        }
    }

    pub fn apply(self, a: f64, b: f64) -> f64 {
        match self {
            Self::Identity => a,
            Self::Neg => -a,
            Self::Add => a + b,
            Self::Sub => a - b,
            Self::Mul => a * b,
            Self::Div => a / b,
            // Explicit tie behavior, including signed zero, across backends.
            Self::Min => {
                if a < b {
                    a
                } else {
                    b
                }
            }
            Self::Max => {
                if a > b {
                    a
                } else {
                    b
                }
            }
        }
    }

    pub(crate) fn emit(self, a: &str, b: &str) -> String {
        match self {
            Self::Identity => a.to_owned(),
            Self::Neg => format!("-{a}"),
            Self::Add => format!("{a} + {b}"),
            Self::Sub => format!("{a} - {b}"),
            Self::Mul => format!("{a} * {b}"),
            Self::Div => format!("{a} / {b}"),
            Self::Min | Self::Max if a == b => a.to_owned(),
            Self::Min => format!("{a} < {b} ? {a} : {b}"),
            Self::Max => format!("{a} > {b} ? {a} : {b}"),
        }
    }
}

/// Exact catalog operation and host handler that the embedding application
/// explicitly certifies as this pure, finite-number intrinsic.
#[derive(Clone, Copy, Debug)]
pub struct OperationSpec<'a> {
    pub signature: Signature<'a>,
    pub handler: &'a str,
    pub intrinsic: Intrinsic,
}

#[derive(Clone, Copy, Debug)]
pub struct InputSpec<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub ty: &'a str,
    pub handler: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Instruction {
    Constant(f64),
    Input(usize),
    Alias(usize),
    Compute(Intrinsic, usize, usize),
}

#[derive(Debug)]
pub struct Node {
    pub(crate) instruction: Instruction,
    /// Bit i denotes a dependency on input i. Aliases retain their original
    /// HIR identity and origins.
    pub dependencies: u64,
    pub ty: String,
    pub span: [u32; 2],
    pub origins: Vec<([u32; 2], bool)>,
}

impl Node {
    pub fn is_computation(&self) -> bool {
        matches!(self.instruction, Instruction::Compute(..))
    }
    pub fn is_constant(&self) -> bool {
        matches!(self.instruction, Instruction::Constant(..))
    }
}

#[derive(Debug)]
pub struct Plan {
    nodes: Vec<Node>,
    outputs: Vec<usize>,
    input_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    InputCount,
    NonfiniteInput(usize),
    /// HIR node index, usable with Plan::nodes() for source provenance.
    NonfiniteNode(usize),
}

fn error(span: [u32; 2], message: &str) -> Vec<Diagnostic> {
    vec![Diagnostic::new("numeric-plan", span, message)]
}

impl Plan {
    /// Lower checked HIR. All admitted types must have numeric representation;
    /// the allowlist is the embedding's explicit assertion of that fact.
    /// No arbitrary operation handler is ever executed by the optimizer.
    pub fn compile(
        program: &Program<'_>,
        inputs: &[InputSpec<'_>],
        operations: &[OperationSpec<'_>],
        numeric_types: &[&str],
    ) -> Result<Self, Vec<Diagnostic>> {
        if inputs.len() > 64 {
            return Err(error([0, 0], "numeric plan supports at most 64 inputs"));
        }
        for (i, input) in inputs.iter().enumerate() {
            if !numeric_types.contains(&input.ty)
                || inputs[..i]
                    .iter()
                    .any(|other| other.kind == input.kind && other.name == input.name)
            {
                return Err(error([0, 0], "duplicate or nonnumeric input"));
            }
        }
        for (i, op) in operations.iter().enumerate() {
            if op.handler != op.intrinsic.handler()
                || op.signature.inputs.len() != op.intrinsic.arity()
                || operations[..i]
                    .iter()
                    .any(|other| other.signature.id == op.signature.id)
                || !numeric_types.contains(&op.signature.result)
                || op
                    .signature
                    .inputs
                    .iter()
                    .any(|ty| !numeric_types.contains(ty))
            {
                return Err(error([0, 0], "invalid numeric intrinsic registration"));
            }
        }
        let bindings: Vec<_> = program
            .language
            .operations
            .iter()
            .filter_map(|sig| {
                operations
                    .iter()
                    .find(|op| op.signature == *sig)
                    .map(|_| HostBinding::new(*sig, |_| Ok(0.0)))
            })
            .collect();
        let host_values: Vec<_> = inputs
            .iter()
            .map(|input| {
                HostValue::new(
                    input.kind.to_owned(),
                    input.name.to_owned(),
                    input.ty.to_owned(),
                    || Ok(0.0),
                )
            })
            .collect();
        // Validate HIR order, references, argument types and binding completeness
        // before any indexing or folding.
        preflight_with_values(program, &bindings, &host_values)?;
        let mut nodes: Vec<Node> = Vec::with_capacity(program.nodes.len());
        let mut symbols = HashMap::new();
        let mut expressions = HashMap::new();
        let mut literal_slots = HashMap::new();
        let mut input_slots = HashMap::new();
        let mut outputs = Vec::new();
        // Canonical values for aliases and CSE, while retaining every HIR node.
        let mut canonical: Vec<usize> = Vec::with_capacity(program.nodes.len());
        for statement in &program.statements {
            while nodes.len() <= statement.value as usize {
                let index = nodes.len();
                let node = &program.nodes[index];
                let fail = |message| error(node.span, message);
                if !numeric_types.contains(&node.ty) {
                    return Err(fail("unsupported numeric type"));
                }
                let (instruction, dependencies) = match &node.kind {
                    HirKind::Constant(value) => {
                        let key = (node.ty, value.to_bits());
                        let source = *literal_slots.entry(key).or_insert(index);
                        (
                            if source == index {
                                Instruction::Constant(*value)
                            } else {
                                Instruction::Alias(source)
                            },
                            0,
                        )
                    }
                    HirKind::Reference(symbol) => {
                        let source = *symbols
                            .get(symbol)
                            .ok_or_else(|| fail("unknown reference"))?;
                        let source: usize = canonical[source];
                        (Instruction::Alias(source), nodes[source].dependencies)
                    }
                    HirKind::Builtin(builtin) => {
                        let slot = inputs
                            .iter()
                            .position(|i| {
                                i.kind == builtin.kind
                                    && i.name == builtin.name
                                    && i.ty == builtin.ty
                                    && i.handler == builtin.handler
                            })
                            .ok_or_else(|| fail("unknown or mismatched runtime input"))?;
                        let source = *input_slots.entry(slot).or_insert(index);
                        (
                            if source == index {
                                Instruction::Input(slot)
                            } else {
                                Instruction::Alias(source)
                            },
                            1u64 << slot,
                        )
                    }
                    HirKind::Operation { operation, args } => {
                        let sig = program.language.operations[*operation as usize];
                        let spec = operations
                            .iter()
                            .find(|op| {
                                op.signature == sig
                                    && program.language.handlers.get(*operation as usize)
                                        == Some(&op.handler)
                            })
                            .ok_or_else(|| fail("operation is not an admitted intrinsic"))?;
                        let operands = &program.args[args.start as usize..args.end as usize];
                        let a = canonical[operands[0] as usize];
                        let b = operands.get(1).map_or(a, |id| canonical[*id as usize]);
                        let deps = nodes[a].dependencies | nodes[b].dependencies;
                        let key = (spec.signature.id, spec.intrinsic, a, b);
                        if let Some(&prior) = expressions.get(&key) {
                            (Instruction::Alias(prior), deps)
                        } else {
                            let folded = match (nodes[a].instruction, nodes[b].instruction) {
                                (Instruction::Constant(x), Instruction::Constant(y)) => {
                                    let value = spec.intrinsic.apply(x, y);
                                    value.is_finite().then_some(value)
                                }
                                _ => None,
                            };
                            expressions.insert(key, index);
                            (
                                folded.map_or(
                                    Instruction::Compute(spec.intrinsic, a, b),
                                    Instruction::Constant,
                                ),
                                deps,
                            )
                        }
                    }
                    _ => return Err(fail("unsupported numeric HIR")),
                };
                canonical.push(match instruction {
                    Instruction::Alias(source) => source,
                    _ => index,
                });
                nodes.push(Node {
                    instruction,
                    dependencies,
                    ty: node.ty.to_owned(),
                    span: node.span,
                    origins: program
                        .origins(index as u32)
                        .iter()
                        .enumerate()
                        .map(|(i, span)| {
                            (
                                *span,
                                program
                                    .origin_in_rewrite(index as u32)
                                    .get(i)
                                    .copied()
                                    .unwrap_or(false),
                            )
                        })
                        .collect(),
                });
            }
            let root = statement.value as usize;
            if let Some(symbol) = statement.symbol {
                symbols.insert(symbol, root);
            } else {
                outputs.push(root);
            }
        }
        Ok(Self {
            nodes,
            outputs,
            input_count: inputs.len(),
        })
    }

    /// One postorder pass. Replaces only an actual computation with an alias
    /// to an earlier, type/mask-identical term. All original slots, including
    /// intermediate operations that might fail, remain in execution order.
    pub(crate) fn apply_profile_rewrites(
        &mut self,
        original: &[crate::semantic_graph::Node],
        rules: &[crate::semantic_profile::RewriteRule<'_>],
    ) -> Vec<crate::semantic_graph::RewriteEvidence> {
        use crate::semantic_graph::{RewriteEvidence, Term};
        use crate::semantic_profile::RewriteTemplate::*;
        let mut evidence = vec![];
        let mut canonical: Vec<usize> = Vec::with_capacity(self.nodes.len());
        for (i, node) in original.iter().enumerate() {
            if let Term::Operation { id, operands, .. } = &node.term {
                if self.nodes[i].is_computation() {
                    for rule in rules.iter().filter(|r| r.operation == id) {
                        let a = operands[0];
                        let b = operands.get(1).copied().unwrap_or(a);
                        let constant_bits =
                            |term: usize| match self.nodes[canonical[term]].instruction {
                                Instruction::Constant(v) => Some(v.to_bits()),
                                _ => None,
                            };
                        let replacement = match rule.template {
                            Identity => Some(a),
                            DoubleNegation => match &original[a].term {
                                Term::Operation {
                                    id: inner,
                                    operands,
                                    ..
                                } if inner == id => Some(operands[0]),
                                _ => None,
                            },
                            MinSelf | MaxSelf if canonical[a] == canonical[b] => Some(a),
                            DivideOne | MultiplyOne
                                if constant_bits(b) == Some(1.0f64.to_bits()) =>
                            {
                                Some(a)
                            }
                            SubtractPositiveZero if constant_bits(b) == Some(0.0f64.to_bits()) => {
                                Some(a)
                            }
                            _ => None,
                        };
                        if let Some(source) = replacement {
                            if source < i
                                && self.nodes[source].ty == self.nodes[i].ty
                                && self.nodes[source].dependencies == self.nodes[i].dependencies
                            {
                                self.nodes[i].instruction = Instruction::Alias(source);
                                evidence.push(RewriteEvidence {
                                    rule: rule.name.clone(),
                                    rule_span: rule.span,
                                    term: i,
                                    program_span: node.span,
                                    replacement: source,
                                });
                                break;
                            }
                        }
                    }
                }
            }
            canonical.push(match self.nodes[i].instruction {
                Instruction::Alias(source) => canonical[source],
                _ => i,
            });
        }
        evidence
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    pub fn outputs(&self) -> &[usize] {
        &self.outputs
    }
    pub fn runner(&self) -> Runner<'_> {
        self.runner_with_schedule(Schedule::Scan)
    }

    /// Estimate visited node count for a warm single-slot update. The
    /// conservative threshold accounts for trace reset and indirect reads;
    /// this is a work estimate, not a latency prediction.
    pub fn recommend_schedule(&self, workload: Workload) -> ScheduleChoice {
        let n = self.nodes.len();
        let affected = match workload {
            Workload::SingleInput(slot) if slot < self.input_count => self
                .nodes
                .iter()
                .filter(|node| node.dependencies & (1u64 << slot) != 0)
                .count(),
            _ => n,
        };
        let schedule = if n >= 64 && affected <= n / 8 {
            Schedule::Sparse
        } else {
            Schedule::Scan
        };
        ScheduleChoice {
            schedule,
            scan_nodes: n,
            affected_nodes: affected,
        }
    }

    pub fn runner_with_schedule(&self, schedule: Schedule) -> Runner<'_> {
        // Only sparse slots receive index lists. Across at most 64 inputs,
        // this bounds schedule storage to eight indices per plan node.
        let sparse = if schedule == Schedule::Sparse {
            (0..self.input_count)
                .map(|slot| {
                    let choice = self.recommend_schedule(Workload::SingleInput(slot));
                    (choice.schedule == Schedule::Sparse).then(|| {
                        self.nodes
                            .iter()
                            .enumerate()
                            .filter_map(|(i, node)| {
                                (node.dependencies & (1u64 << slot) != 0).then_some(i)
                            })
                            .collect()
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        Runner {
            plan: self,
            previous: vec![0; self.input_count],
            values: vec![0.0; self.nodes.len()],
            computed: vec![false; self.nodes.len()],
            outputs: vec![0.0; self.outputs.len()],
            valid: false,
            sparse,
        }
    }

    /// Standalone C# for the same finite-f64 plan. No source-controlled text
    /// is interpolated as code, only numeric constants and slot indices.
    pub fn emit_csharp(&self) -> String {
        let n = self.nodes.len();
        let i = self.input_count;
        let o = self.outputs.len();
        let mut s = format!(
            "// Generated by Nitride numeric plan. Slot indices are HIR node identities.\nusing System;\npublic sealed class NitrideNumericPlan {{\n  readonly double[] v = new double[{n}];\n  readonly long[] prior = new long[{i}];\n  readonly bool[] computed = new bool[{n}];\n  readonly double[] output = new double[{o}];\n  bool valid;\n  public ReadOnlySpan<double> Values => v;\n  public ReadOnlySpan<bool> Computed => computed;\n  public bool Valid => valid;\n  public ReadOnlySpan<double> Evaluate(ReadOnlySpan<double> input) {{\n    bool reuse = valid;\n    valid = false;\n    if (input.Length != {i}) throw new ArgumentException(\"input count\");\n    ulong changed = 0;\n    for (int i = 0; i < input.Length; i++) {{\n      if (!double.IsFinite(input[i])) throw new ArgumentException($\"nonfinite input {{i}}\");\n      long bits = BitConverter.DoubleToInt64Bits(input[i]);\n      if (bits != prior[i]) changed |= 1UL << i;\n      prior[i] = bits;\n    }}\n"
        );
        for (id, node) in self.nodes.iter().enumerate() {
            let expr = match node.instruction {
                Instruction::Constant(x) => format!(
                    "BitConverter.Int64BitsToDouble(unchecked((long)0x{:016X}UL))",
                    x.to_bits()
                ),
                Instruction::Input(slot) => format!("input[{slot}]"),
                Instruction::Alias(source) => format!("v[{source}]"),
                Instruction::Compute(op, a, b) => op.emit(&format!("v[{a}]"), &format!("v[{b}]")),
            };
            writeln!(s, "    // HIR {id}, joined bytes {}..{}\n    computed[{id}] = !reuse || (changed & 0x{:016X}UL) != 0;\n    if (computed[{id}]) {{\n      v[{id}] = {expr};\n      if (!double.IsFinite(v[{id}])) throw new ArithmeticException(\"nonfinite node {id}\");\n    }}", node.span[0], node.span[1], node.dependencies).unwrap();
        }
        for (i, id) in self.outputs.iter().enumerate() {
            writeln!(s, "    output[{i}] = v[{id}];").unwrap();
        }
        s.push_str("    valid = true;\n    return output;\n  }\n");
        // Stateless direct emission avoids cache/trace work for tiny kernels
        // whose inputs usually all change. Validate every actual computation
        // before publishing outputs, including otherwise unused declarations.
        writeln!(s, "  public static void EvaluateDirect(ReadOnlySpan<double> input, Span<double> output) {{\n    if (input.Length != {i} || output.Length != {o}) throw new ArgumentException(\"slot count\");\n    for (int i = 0; i < input.Length; i++) if (!double.IsFinite(input[i])) throw new ArgumentException($\"nonfinite input {{i}}\");").unwrap();
        let mut names: Vec<String> = Vec::with_capacity(n);
        for (id, node) in self.nodes.iter().enumerate() {
            let name = match node.instruction {
                Instruction::Alias(source) => names[source].clone(),
                Instruction::Input(slot) => format!("input[{slot}]"),
                Instruction::Constant(value) => format!(
                    "BitConverter.Int64BitsToDouble(unchecked((long)0x{:016X}UL))",
                    value.to_bits()
                ),
                Instruction::Compute(op, a, b) => {
                    let expression = op.emit(&names[a], &names[b]);
                    let name = format!("n{id}");
                    writeln!(s, "    // HIR {id}, joined bytes {}..{}\n    double {name} = {expression};\n    if (!double.IsFinite({name})) throw new ArithmeticException(\"nonfinite node {id}\");", node.span[0], node.span[1]).unwrap();
                    name
                }
            };
            // Snapshot input slots before writing any output, allowing an
            // overlapping input/output span without changing later results.
            if matches!(node.instruction, Instruction::Input(_)) {
                let local = format!("n{id}");
                writeln!(s, "    double {local} = {name};").unwrap();
                names.push(local);
            } else {
                names.push(name);
            }
        }
        for (slot, &id) in self.outputs.iter().enumerate() {
            writeln!(s, "    output[{slot}] = {};", names[id]).unwrap();
        }
        s.push_str("  }\n}\n");
        s
    }
}

/// Execution schedule for the same checked, folded numeric plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Schedule {
    Scan,
    Sparse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workload {
    SingleInput(usize),
    MixedOrDense,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleChoice {
    pub schedule: Schedule,
    pub scan_nodes: usize,
    pub affected_nodes: usize,
}

fn execute_node(node: &Node, i: usize, input: &[f64], values: &mut [f64]) -> Result<(), RunError> {
    let value = match node.instruction {
        Instruction::Constant(value) => value,
        Instruction::Input(slot) => input[slot],
        Instruction::Alias(source) => values[source],
        Instruction::Compute(op, a, b) => op.apply(values[a], values[b]),
    };
    if !value.is_finite() {
        return Err(RunError::NonfiniteNode(i));
    }
    values[i] = value;
    Ok(())
}

pub struct Runner<'p> {
    plan: &'p Plan,
    previous: Vec<u64>,
    values: Vec<f64>,
    computed: Vec<bool>,
    outputs: Vec<f64>,
    valid: bool,
    sparse: Vec<Option<Vec<usize>>>,
}
impl Runner<'_> {
    /// No heap allocations after runner creation. Any failure invalidates
    /// cached results, so a later valid call recomputes every slot.
    pub fn evaluate(&mut self, input: &[f64]) -> Result<&[f64], RunError> {
        let reuse = self.valid;
        self.valid = false;
        if input.len() != self.previous.len() {
            return Err(RunError::InputCount);
        }
        let mut changed = 0;
        for (i, (&value, previous)) in input.iter().zip(&mut self.previous).enumerate() {
            if !value.is_finite() {
                return Err(RunError::NonfiniteInput(i));
            }
            let bits = value.to_bits();
            if bits != *previous {
                changed |= 1u64 << i;
            }
            *previous = bits;
        }
        let sparse = if reuse && changed.count_ones() == 1 {
            self.sparse
                .get(changed.trailing_zeros() as usize)
                .and_then(Option::as_ref)
        } else {
            None
        };
        if let Some(indices) = sparse {
            self.computed.fill(false);
            // Postorder preserves both dependency evaluation and first
            // finite-domain failure, including otherwise unused terms.
            for &i in indices {
                self.computed[i] = true;
                execute_node(&self.plan.nodes[i], i, input, &mut self.values)?;
            }
        } else {
            for (i, node) in self.plan.nodes.iter().enumerate() {
                let compute = !reuse || changed & node.dependencies != 0;
                self.computed[i] = compute;
                if compute {
                    execute_node(node, i, input, &mut self.values)?;
                }
            }
        }
        for (output, &id) in self.outputs.iter_mut().zip(&self.plan.outputs) {
            *output = self.values[id];
        }
        self.valid = true;
        Ok(&self.outputs)
    }
    /// Trace slots and recomputed flags are available only after a successful run.
    pub fn trace(&self) -> Option<(&[f64], &[bool])> {
        self.valid.then_some((&self.values, &self.computed))
    }
}
