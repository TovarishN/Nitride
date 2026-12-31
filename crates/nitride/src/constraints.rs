//! Bounded constraint algebra over checked numeric terms.
//! Logical nodes refer only to earlier predicates. Finite grid search makes
//! no claim of global optimality or mathematical infeasibility.
use crate::{
    numeric::RunError,
    semantic_graph::{Graph, TermId},
};

pub type PredicateId = usize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Relation {
    AtMost,
    AtLeast,
    /// Absolute tolerance in the terms' nominal unit.
    Within(f64),
}

#[derive(Debug)]
enum Predicate {
    Compare {
        lhs: TermId,
        rhs: TermId,
        relation: Relation,
    },
    All(Vec<PredicateId>),
    Any(Vec<PredicateId>),
    Not(PredicateId),
}

#[derive(Debug, PartialEq)]
pub enum Error {
    UnknownTerm(TermId),
    UnknownPredicate(PredicateId),
    TypeMismatch {
        lhs: String,
        rhs: String,
        span: [u32; 2],
    },
    InvalidTolerance,
    EmptyGroup,
    InvalidSearch,
    InputTypeMismatch {
        expected: String,
        supplied: String,
    },
    Evaluation(RunError),
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub predicate: PredicateId,
    pub lhs: TermId,
    pub lhs_span: [u32; 2],
    pub lhs_value: f64,
    pub rhs: TermId,
    pub rhs_span: [u32; 2],
    pub rhs_value: f64,
    pub relation: Relation,
    pub holds: bool,
}

#[derive(Debug)]
pub struct Evidence {
    pub root: PredicateId,
    pub holds: bool,
    /// Truth values of reachable atomic comparisons. An atom being false is
    /// not necessarily a violation of the root (e.g. under OR or NOT).
    pub comparisons: Vec<Comparison>,
}

pub struct Constraints<'a> {
    graph: &'a Graph,
    predicates: Vec<Predicate>,
}

impl<'a> Constraints<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self {
            graph,
            predicates: vec![],
        }
    }

    pub fn compare(
        &mut self,
        lhs: TermId,
        relation: Relation,
        rhs: TermId,
    ) -> Result<PredicateId, Error> {
        let l = self.graph.nodes().get(lhs).ok_or(Error::UnknownTerm(lhs))?;
        let r = self.graph.nodes().get(rhs).ok_or(Error::UnknownTerm(rhs))?;
        if l.ty != r.ty {
            return Err(Error::TypeMismatch {
                lhs: l.ty.clone(),
                rhs: r.ty.clone(),
                span: r.span,
            });
        }
        if let Relation::Within(tolerance) = relation {
            if !tolerance.is_finite() || tolerance < 0.0 {
                return Err(Error::InvalidTolerance);
            }
        }
        let id = self.predicates.len();
        self.predicates
            .push(Predicate::Compare { lhs, rhs, relation });
        Ok(id)
    }

    fn group(&mut self, ids: &[PredicateId], all: bool) -> Result<PredicateId, Error> {
        if ids.is_empty() {
            return Err(Error::EmptyGroup);
        }
        for &id in ids {
            if id >= self.predicates.len() {
                return Err(Error::UnknownPredicate(id));
            }
        }
        let id = self.predicates.len();
        self.predicates.push(if all {
            Predicate::All(ids.to_vec())
        } else {
            Predicate::Any(ids.to_vec())
        });
        Ok(id)
    }

    pub fn all(&mut self, ids: &[PredicateId]) -> Result<PredicateId, Error> {
        self.group(ids, true)
    }
    pub fn any(&mut self, ids: &[PredicateId]) -> Result<PredicateId, Error> {
        self.group(ids, false)
    }
    pub fn not(&mut self, id: PredicateId) -> Result<PredicateId, Error> {
        if id >= self.predicates.len() {
            return Err(Error::UnknownPredicate(id));
        }
        let result = self.predicates.len();
        self.predicates.push(Predicate::Not(id));
        Ok(result)
    }

    fn truth(&self, values: &[f64], truth: &mut [bool]) {
        for (i, p) in self.predicates.iter().enumerate() {
            truth[i] = match p {
                Predicate::Compare { lhs, rhs, relation } => match relation {
                    Relation::AtMost => values[*lhs] <= values[*rhs],
                    Relation::AtLeast => values[*lhs] >= values[*rhs],
                    Relation::Within(t) => (values[*lhs] - values[*rhs]).abs() <= *t,
                },
                Predicate::All(ids) => ids.iter().all(|&id| truth[id]),
                Predicate::Any(ids) => ids.iter().any(|&id| truth[id]),
                Predicate::Not(id) => !truth[*id],
            };
        }
    }

    fn evidence(&self, root: PredicateId, values: &[f64], truth: &[bool]) -> Evidence {
        let mut reachable = vec![false; self.predicates.len()];
        reachable[root] = true;
        for i in (0..=root).rev() {
            if !reachable[i] {
                continue;
            }
            match &self.predicates[i] {
                Predicate::All(ids) | Predicate::Any(ids) => {
                    for &id in ids {
                        reachable[id] = true;
                    }
                }
                Predicate::Not(id) => reachable[*id] = true,
                _ => {}
            }
        }
        let comparisons = self
            .predicates
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                if !reachable[i] {
                    return None;
                }
                match p {
                    Predicate::Compare { lhs, rhs, relation } => Some(Comparison {
                        predicate: i,
                        lhs: *lhs,
                        lhs_span: self.graph.nodes()[*lhs].span,
                        lhs_value: values[*lhs],
                        rhs: *rhs,
                        rhs_span: self.graph.nodes()[*rhs].span,
                        rhs_value: values[*rhs],
                        relation: *relation,
                        holds: truth[i],
                    }),
                    _ => None,
                }
            })
            .collect();
        Evidence {
            root,
            holds: truth[root],
            comparisons,
        }
    }

    pub fn evaluate(&self, root: PredicateId, inputs: &[f64]) -> Result<Evidence, Error> {
        if root >= self.predicates.len() {
            return Err(Error::UnknownPredicate(root));
        }
        let mut evaluator = self.graph.evaluator();
        let values = evaluator.evaluate(inputs).map_err(Error::Evaluation)?;
        let mut truth = vec![false; self.predicates.len()];
        self.truth(values, &mut truth);
        Ok(self.evidence(root, values, &truth))
    }

    /// Deterministic minimization over a finite grid. No solver host effects.
    /// The result is a sampled optimum only; narrower feasible regions may
    /// lie between samples. First sampled minimum wins ties.
    pub fn solve_grid(&self, search: GridSearch<'_>) -> Result<SearchResult, Error> {
        if search.root >= self.predicates.len() {
            return Err(Error::UnknownPredicate(search.root));
        }
        if search.objective >= self.graph.nodes().len() {
            return Err(Error::UnknownTerm(search.objective));
        }
        let slot = self
            .graph
            .inputs()
            .get(search.slot)
            .ok_or(Error::InvalidSearch)?;
        if slot.ty != search.ty {
            return Err(Error::InputTypeMismatch {
                expected: slot.ty.clone(),
                supplied: search.ty.to_owned(),
            });
        }
        if search.inputs.len() != self.graph.inputs().len()
            || search.inputs.iter().any(|v| !v.is_finite())
            || !search.min.is_finite()
            || !search.max.is_finite()
            || search.min > search.max
            || !(2..=100_000).contains(&search.samples)
        {
            return Err(Error::InvalidSearch);
        }
        let mut evaluator = self.graph.evaluator();
        let mut inputs = search.inputs.to_vec();
        let mut truth = vec![false; self.predicates.len()];
        let mut best: Option<(f64, f64)> = None;
        let mut first_failed = None;
        let mut last_valid = None;
        let mut invalid_samples = 0;
        let mut feasible_samples = 0;
        for i in 0..search.samples {
            let t = i as f64 / (search.samples - 1) as f64;
            let x = if i == 0 {
                search.min
            } else if i == search.samples - 1 {
                search.max
            } else {
                search.min * (1.0 - t) + search.max * t
            };
            // Finite endpoint convex combination, with explicit rounding guard.
            inputs[search.slot] = x.max(search.min).min(search.max);
            let x = inputs[search.slot];
            match evaluator.evaluate(&inputs) {
                Ok(values) => {
                    self.truth(values, &mut truth);
                    last_valid = Some(x);
                    if truth[search.root] {
                        feasible_samples += 1;
                        let score = values[search.objective];
                        if best.is_none_or(|(_, prior)| score < prior) {
                            best = Some((x, score));
                        }
                    }
                }
                Err(error) => {
                    invalid_samples += 1;
                    first_failed.get_or_insert(error);
                }
            }
        }
        let evidence = if let Some(x) = best.map(|(x, _)| x).or(last_valid) {
            inputs[search.slot] = x;
            Some(self.evaluate(search.root, &inputs)?)
        } else {
            None
        };
        Ok(SearchResult {
            status: if best.is_some() {
                SearchStatus::SampledOptimum
            } else {
                SearchStatus::NoFeasibleSample
            },
            best: best.map(|(input, objective)| Sample { input, objective }),
            samples: search.samples,
            feasible_samples,
            invalid_samples,
            first_failed,
            evidence,
        })
    }
}

/// All bounds use the declared nominal type of the selected input slot.
pub struct GridSearch<'a> {
    pub root: PredicateId,
    pub objective: TermId,
    pub inputs: &'a [f64],
    pub slot: usize,
    pub ty: &'a str,
    pub min: f64,
    pub max: f64,
    pub samples: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchStatus {
    SampledOptimum,
    NoFeasibleSample,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub input: f64,
    pub objective: f64,
}

#[derive(Debug)]
pub struct SearchResult {
    pub status: SearchStatus,
    pub best: Option<Sample>,
    pub samples: usize,
    pub feasible_samples: usize,
    pub invalid_samples: usize,
    pub first_failed: Option<RunError>,
    /// Evidence for the best point, or the last numerically valid sample.
    pub evidence: Option<Evidence>,
}
