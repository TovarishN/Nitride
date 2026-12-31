//! Owned semantic graph for the admitted finite numeric subset of checked HIR.
//! All identifiers are local to the graph. The original, unoptimized operation
//! and source provenance remain visible even when the numeric plan folds it.
use crate::{
    Diagnostic, HirKind, Program,
    numeric::{InputSpec, Intrinsic, OperationSpec, Plan, RunError},
    semantic_profile::{Differentiation, SemanticProfile},
};
use std::collections::HashMap;
use std::fmt::Write as _;

pub type TermId = usize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub kind: String,
    pub name: String,
    pub ty: String,
    pub handler: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    /// Finite constant, runtime slot or reference.
    Value,
    /// Pure arithmetic, smooth within its finite domain.
    Smooth,
    /// Pure arithmetic with a potential kink at a branch boundary.
    Piecewise,
}

#[derive(Clone, Debug)]
pub enum Term {
    Constant(f64),
    Input(usize),
    Reference(TermId),
    Operation {
        id: String,
        intrinsic: Intrinsic,
        operands: Vec<TermId>,
    },
}

impl Term {
    pub fn operands(&self) -> &[TermId] {
        match self {
            Self::Reference(id) => std::slice::from_ref(id),
            Self::Operation { operands, .. } => operands,
            _ => &[],
        }
    }

    pub fn capability(&self) -> Capability {
        match self {
            Self::Operation {
                intrinsic: Intrinsic::Min | Intrinsic::Max,
                ..
            } => Capability::Piecewise,
            Self::Operation { .. } => Capability::Smooth,
            _ => Capability::Value,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    pub term: Term,
    pub ty: String,
    pub dependencies: u64,
    pub span: [u32; 2],
    /// Joined-source or rewrite-template byte spans. The bool marks rewrite
    /// template coordinates; the embedding maps joined spans to files.
    pub origins: Vec<([u32; 2], bool)>,
    /// Effective derivative contract; author profiles may disable it.
    pub differentiation: Differentiation,
    /// Author-asserted operation tags (not inferred through dependencies).
    pub tags: Vec<String>,
}

/// Applied optimization provenance. Profile spans and program spans occupy
/// separate source coordinate spaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewriteEvidence {
    pub rule: String,
    pub rule_span: [u32; 2],
    pub term: TermId,
    pub program_span: [u32; 2],
    pub replacement: TermId,
}

/// One checked graph and its corresponding optimized numeric plan.
#[derive(Debug)]
pub struct Graph {
    nodes: Vec<Node>,
    users: Vec<Vec<TermId>>,
    inputs: Vec<Input>,
    outputs: Vec<TermId>,
    plan: Plan,
    rewrites: Vec<RewriteEvidence>,
}

impl Graph {
    pub fn compile(
        program: &Program<'_>,
        inputs: &[InputSpec<'_>],
        operations: &[OperationSpec<'_>],
        numeric_types: &[&str],
    ) -> Result<Self, Vec<Diagnostic>> {
        // Reuse the closed typed preflight and intrinsic contract checks. The
        // plan never invokes host handlers while checking or folding.
        let plan = Plan::compile(program, inputs, operations, numeric_types)?;
        let mut nodes: Vec<Node> = Vec::with_capacity(program.nodes.len());
        let mut users = vec![vec![]; program.nodes.len()];
        let mut symbols = HashMap::new();
        let mut outputs = Vec::new();
        for statement in &program.statements {
            while nodes.len() <= statement.value as usize {
                let index = nodes.len();
                let node = &program.nodes[index];
                let term = match &node.kind {
                    HirKind::Constant(v) => Term::Constant(*v),
                    HirKind::Builtin(value) => Term::Input(
                        inputs
                            .iter()
                            .position(|i| {
                                i.kind == value.kind
                                    && i.name == value.name
                                    && i.ty == value.ty
                                    && i.handler == value.handler
                            })
                            .expect("validated input"),
                    ),
                    HirKind::Reference(symbol) => Term::Reference(symbols[symbol]),
                    HirKind::Operation { operation, args } => {
                        let signature = program.language.operations[*operation as usize];
                        let spec = operations
                            .iter()
                            .find(|o| o.signature == signature)
                            .expect("validated intrinsic");
                        Term::Operation {
                            id: signature.id.to_owned(),
                            intrinsic: spec.intrinsic,
                            operands: program.args[args.start as usize..args.end as usize]
                                .iter()
                                .map(|&id| id as usize)
                                .collect(),
                        }
                    }
                    _ => unreachable!("checked numeric plan admitted unsupported HIR"),
                };
                let deps = match &term {
                    Term::Input(slot) => 1u64 << slot,
                    _ => term
                        .operands()
                        .iter()
                        .fold(0, |mask, &id| mask | nodes[id].dependencies),
                };
                for &operand in term.operands() {
                    if users[operand].last() != Some(&index) {
                        users[operand].push(index);
                    }
                }
                // Independent derivation, checked against the optimized plan.
                let planned = &plan.nodes()[index];
                if deps != planned.dependencies || node.ty != planned.ty {
                    return Err(vec![Diagnostic::new(
                        "semantic-graph",
                        node.span,
                        "dependency or nominal type mismatch in numeric lowering",
                    )]);
                }
                let differentiation = if term.capability() == Capability::Piecewise {
                    Differentiation::Piecewise
                } else {
                    Differentiation::Smooth
                };
                nodes.push(Node {
                    term,
                    ty: node.ty.to_owned(),
                    dependencies: deps,
                    span: node.span,
                    origins: planned.origins.clone(),
                    differentiation,
                    tags: vec![],
                });
            }
            let root = statement.value as usize;
            if let Some(symbol) = statement.symbol {
                symbols.insert(symbol, root);
            } else {
                outputs.push(root);
            }
        }
        let inputs = inputs
            .iter()
            .map(|i| Input {
                kind: i.kind.to_owned(),
                name: i.name.to_owned(),
                ty: i.ty.to_owned(),
                handler: i.handler.to_owned(),
            })
            .collect();
        Ok(Self {
            nodes,
            users,
            inputs,
            outputs,
            plan,
            rewrites: vec![],
        })
    }

    /// Compile using the full declarative contract. Graph metadata is owned
    /// and remains valid after the profile source is dropped.
    pub fn compile_profile(
        program: &Program<'_>,
        inputs: &[InputSpec<'_>],
        profile: &SemanticProfile<'_>,
    ) -> Result<Self, Vec<Diagnostic>> {
        profile.validate_language(program.language)?;
        let mut graph = Self::compile(
            program,
            inputs,
            profile.operations(),
            profile.numeric_types(),
        )?;
        for node in &mut graph.nodes {
            if let Term::Operation { id, .. } = &node.term {
                node.differentiation = profile.differentiation(id).expect("checked operation");
                node.tags = profile.tags(id).expect("checked operation").to_vec();
            }
        }
        graph.rewrites = graph
            .plan
            .apply_profile_rewrites(&graph.nodes, profile.rules());
        Ok(graph)
    }

    /// Direct operation membership, in original graph order.
    pub fn with_tag<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = TermId> + 'a {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(move |(i, n)| n.tags.iter().any(|t| t == tag).then_some(i))
    }

    pub fn rewrites(&self) -> &[RewriteEvidence] {
        &self.rewrites
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    pub fn inputs(&self) -> &[Input] {
        &self.inputs
    }
    pub fn outputs(&self) -> &[TermId] {
        &self.outputs
    }
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    pub fn users(&self, term: TermId) -> Option<&[TermId]> {
        self.users.get(term).map(Vec::as_slice)
    }
    /// In postorder; includes the input terms themselves.
    pub fn affected(&self, slot: usize) -> impl Iterator<Item = TermId> + '_ {
        let mask = if slot < self.inputs.len() {
            1u64 << slot
        } else {
            0
        };
        self.nodes
            .iter()
            .enumerate()
            .filter_map(move |(id, node)| (node.dependencies & mask != 0).then_some(id))
    }

    /// Deterministic Graphviz text. Node indices are local to this graph.
    pub fn dot(&self) -> String {
        fn escape(text: &str) -> String {
            text.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
                .replace('\r', "\\r")
        }
        let mut result = String::from("digraph SemanticGraph {\n  rankdir=LR;\n");
        for (id, node) in self.nodes.iter().enumerate() {
            let label = match &node.term {
                Term::Constant(v) => v.to_string(),
                Term::Input(slot) => format!("input {}", self.inputs[*slot].name),
                Term::Reference(_) => "reference".to_owned(),
                Term::Operation { id, .. } => id.clone(),
            };
            let output = if self.outputs.contains(&id) {
                ",shape=doubleoctagon"
            } else {
                ""
            };
            writeln!(
                result,
                "  n{id} [label=\"{}\\n{}\\n{:?}\\n{:?}\"{output}];",
                escape(&label),
                escape(&node.ty),
                node.term.capability(),
                node.span
            )
            .unwrap();
            for &operand in node.term.operands() {
                writeln!(result, "  n{operand} -> n{id};").unwrap();
            }
        }
        result.push_str("}\n");
        result
    }

    pub fn evaluator(&self) -> Evaluator<'_> {
        Evaluator {
            graph: self,
            values: vec![0.0; self.nodes.len()],
        }
    }
}

/// Independent evaluation of the original graph without plan optimizations.
pub struct Evaluator<'a> {
    graph: &'a Graph,
    values: Vec<f64>,
}

impl Evaluator<'_> {
    pub fn evaluate(&mut self, input: &[f64]) -> Result<&[f64], RunError> {
        if input.len() != self.graph.inputs.len() {
            return Err(RunError::InputCount);
        }
        for (i, v) in input.iter().enumerate() {
            if !v.is_finite() {
                return Err(RunError::NonfiniteInput(i));
            }
        }
        for (id, node) in self.graph.nodes.iter().enumerate() {
            let value = match &node.term {
                Term::Constant(v) => *v,
                Term::Input(slot) => input[*slot],
                Term::Reference(id) => self.values[*id],
                Term::Operation {
                    intrinsic,
                    operands,
                    ..
                } => {
                    let a = self.values[operands[0]];
                    let b = operands.get(1).map_or(a, |&i| self.values[i]);
                    intrinsic.apply(a, b)
                }
            };
            if !value.is_finite() {
                return Err(RunError::NonfiniteNode(id));
            }
            self.values[id] = value;
        }
        Ok(&self.values)
    }
}
