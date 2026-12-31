//! Forward-mode partial derivatives for the admitted numeric graph.
//! Differentiates the real arithmetic interpretation at a finite primal
//! point, not floating-point rounding itself.
use crate::{
    numeric::{Intrinsic, RunError},
    semantic_graph::{Evaluator, Graph, Term, TermId},
    semantic_profile::Differentiation,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TiePolicy {
    /// Conservatively reject a dependent min/max tie on the active path.
    Reject,
    /// Differentiate the branch selected by the numeric intrinsic (second
    /// operand at equality). This need not be a mathematical derivative.
    SelectedBranch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    UnknownTerm(TermId),
    UnknownInput(usize),
    Evaluation(RunError),
    Nonsmooth { term: TermId, span: [u32; 2] },
    Disabled { term: TermId, span: [u32; 2] },
    Nonfinite { term: TermId, span: [u32; 2] },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Partial {
    pub value: f64,
    pub slope: f64,
    /// True if the selected derivative passed through a dependent tie.
    pub selected_tie: bool,
}

pub struct Differentiator<'a> {
    graph: &'a Graph,
    evaluator: Evaluator<'a>,
    live: Vec<bool>,
    tangent: Vec<f64>,
}

impl<'a> Differentiator<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self {
            graph,
            evaluator: graph.evaluator(),
            live: vec![false; graph.nodes().len()],
            tangent: vec![0.0; graph.nodes().len()],
        }
    }

    /// Slope has units of output type / input type. Scratch storage is reused.
    pub fn partial(
        &mut self,
        output: TermId,
        slot: usize,
        inputs: &[f64],
        policy: TiePolicy,
    ) -> Result<Partial, Error> {
        let nodes = self.graph.nodes();
        if output >= nodes.len() {
            return Err(Error::UnknownTerm(output));
        }
        if slot >= self.graph.inputs().len() {
            return Err(Error::UnknownInput(slot));
        }
        let values = self.evaluator.evaluate(inputs).map_err(Error::Evaluation)?;
        let mask = 1u64 << slot;
        self.live.fill(false);
        self.tangent.fill(0.0);
        self.live[output] = true;
        let mut selected_tie = false;
        // Discover the active derivative slice. Primal failure semantics
        // still cover the whole program, including unselected branches.
        for i in (0..=output).rev() {
            let node = &nodes[i];
            if !self.live[i] || node.dependencies & mask == 0 {
                continue;
            }
            if node.differentiation == Differentiation::Disabled {
                return Err(Error::Disabled {
                    term: i,
                    span: node.span,
                });
            }
            if let Term::Operation {
                intrinsic: op @ (Intrinsic::Min | Intrinsic::Max),
                operands,
                ..
            } = &node.term
            {
                let (a, b) = (operands[0], operands[1]);
                if values[a] == values[b] {
                    if policy == TiePolicy::Reject {
                        return Err(Error::Nonsmooth {
                            term: i,
                            span: node.span,
                        });
                    }
                    selected_tie = true;
                }
                self.live[selected(*op, a, b, values)] = true;
            } else {
                for &id in node.term.operands() {
                    self.live[id] = true;
                }
            }
        }
        for i in 0..=output {
            let node = &nodes[i];
            if !self.live[i] || node.dependencies & mask == 0 {
                continue;
            }
            let d = match &node.term {
                Term::Constant(_) => 0.0,
                Term::Input(s) => f64::from(*s == slot),
                Term::Reference(id) => self.tangent[*id],
                Term::Operation {
                    intrinsic,
                    operands,
                    ..
                } => {
                    let a = operands[0];
                    let b = operands.get(1).copied().unwrap_or(a);
                    let (da, db) = (self.tangent[a], self.tangent[b]);
                    match intrinsic {
                        Intrinsic::Identity => da,
                        Intrinsic::Neg => -da,
                        Intrinsic::Add => da + db,
                        Intrinsic::Sub => da - db,
                        Intrinsic::Mul => da * values[b] + values[a] * db,
                        Intrinsic::Div => (da - values[i] * db) / values[b],
                        Intrinsic::Min | Intrinsic::Max => {
                            self.tangent[selected(*intrinsic, a, b, values)]
                        }
                    }
                }
            };
            if !d.is_finite() {
                return Err(Error::Nonfinite {
                    term: i,
                    span: node.span,
                });
            }
            self.tangent[i] = d;
        }
        Ok(Partial {
            value: values[output],
            slope: self.tangent[output],
            selected_tie,
        })
    }
}

fn selected(op: Intrinsic, a: TermId, b: TermId, values: &[f64]) -> TermId {
    if (op == Intrinsic::Min && values[a] < values[b])
        || (op == Intrinsic::Max && values[a] > values[b])
    {
        a
    } else {
        b
    }
}
