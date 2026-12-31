//! Experimental typed relation algebra over catalog types, operations and
//! author-defined capabilities. Facts describe contracts, not host execution.
use crate::{Diagnostic, Language};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet, VecDeque},
};

const MAX_SOURCE: usize = 1024 * 1024;
const MAX_DECLARATIONS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelationId(pub usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntityKind {
    Type,
    Capability,
    Operation {
        catalog_id: String,
        inputs: Vec<EntityId>,
        output: EntityId,
        handler: String,
    },
}

#[derive(Clone, Debug)]
pub struct Entity {
    pub name: String,
    pub kind: EntityKind,
    pub span: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelationKind {
    Equivalent,
    Refines,
    Depends,
    Compatible,
    Incompatible,
    Satisfies,
    Implements,
    /// Exact unary catalog signature, not an implicit coercion.
    Converts {
        operation: EntityId,
        cost: u32,
    },
}

#[derive(Clone, Debug)]
pub struct Relation {
    pub name: String,
    pub kind: RelationKind,
    pub from: EntityId,
    pub to: EntityId,
    pub span: [u32; 2],
}

#[derive(Debug)]
pub struct Algebra {
    entities: Vec<Entity>,
    by_name: HashMap<String, EntityId>,
    by_operation: HashMap<String, EntityId>,
    relations: Vec<Relation>,
    by_relation: HashMap<String, RelationId>,
    incident: Vec<Vec<RelationId>>,
}

fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn diag(span: [u32; 2], message: impl Into<String>) -> Vec<Diagnostic> {
    vec![Diagnostic::new("relation-algebra", span, message)]
}

impl RelationKind {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "equivalent" => Self::Equivalent,
            "refines" => Self::Refines,
            "depends" => Self::Depends,
            "compatible" => Self::Compatible,
            "incompatible" => Self::Incompatible,
            "satisfies" => Self::Satisfies,
            "implements" => Self::Implements,
            _ => return None,
        })
    }

    fn symmetric(self) -> bool {
        matches!(
            self,
            Self::Equivalent | Self::Compatible | Self::Incompatible
        )
    }

    fn accepts(self, from: &EntityKind, to: &EntityKind) -> bool {
        use EntityKind::*;
        match self {
            Self::Equivalent | Self::Refines | Self::Compatible | Self::Incompatible => {
                matches!((from, to), (Type, Type) | (Capability, Capability))
            }
            Self::Depends => matches!((from, to), (Capability | Operation { .. }, Capability)),
            Self::Satisfies => matches!((from, to), (Capability, Capability)),
            Self::Implements => matches!((from, to), (Operation { .. }, Capability)),
            Self::Converts { .. } => matches!((from, to), (Type, Type)),
        }
    }
}

impl Algebra {
    /// One declaration per line, # comments. Multiple catalogs are accepted:
    /// identical qualified type names share nominal identity; operations with
    /// the same name must agree on every signature/handler in supplied catalogs.
    pub fn parse(source: &str, catalogs: &[&Language<'_>]) -> Result<Self, Vec<Diagnostic>> {
        if source.len() > MAX_SOURCE {
            return Err(diag([0, 0], "relation source exceeds 1 MiB"));
        }
        let mut result = Self {
            entities: vec![],
            by_name: HashMap::new(),
            by_operation: HashMap::new(),
            relations: vec![],
            by_relation: HashMap::new(),
            incident: vec![],
        };
        let mut header = false;
        let mut offset = 0;
        for raw in source.split_inclusive('\n') {
            let line = raw.split('#').next().unwrap_or("").trim();
            let span = [
                offset as u32,
                (offset + raw.trim_end_matches(['\r', '\n']).len()) as u32,
            ];
            offset += raw.len();
            if line.is_empty() {
                continue;
            }
            let fail = |message: &str| diag(span, message);
            let words: Vec<_> = line.split_whitespace().collect();
            if !header {
                if words != ["relations", "1"] {
                    return Err(fail("expected relations 1 header"));
                }
                header = true;
                continue;
            }
            if result.entities.len() + result.relations.len() >= MAX_DECLARATIONS {
                return Err(fail("relation declaration budget exceeded"));
            }
            match words.as_slice() {
                ["type", name] => {
                    if !catalogs.iter().any(|c| c.types.contains(name)) {
                        return Err(fail("unknown catalog type"));
                    }
                    result.add_entity(name, EntityKind::Type, span)?;
                }
                ["capability", name] => result.add_entity(name, EntityKind::Capability, span)?,
                ["operation", name, rest @ ..] => {
                    let (catalog_id, rest) = match rest {
                        ["=", catalog_id, rest @ ..] => (*catalog_id, rest),
                        _ => (*name, rest),
                    };
                    if result.by_operation.contains_key(catalog_id) {
                        return Err(fail("duplicate catalog operation declaration"));
                    }
                    let Some(arrow) = rest.iter().position(|w| *w == "->") else {
                        return Err(fail("expected -> after operation argument types"));
                    };
                    let [ret] = &rest[arrow + 1..] else {
                        return Err(fail("expected exactly one result type"));
                    };
                    let mut handler = None;
                    for catalog in catalogs {
                        for (i, sig) in catalog
                            .operations
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| s.id == catalog_id)
                        {
                            if rest[..arrow] != *sig.inputs || *ret != sig.result {
                                return Err(fail(
                                    "operation signature does not match supplied catalog",
                                ));
                            }
                            let h = catalog
                                .handlers
                                .get(i)
                                .ok_or_else(|| fail("missing catalog handler"))?;
                            if handler.is_some_and(|prior| prior != *h) {
                                return Err(fail("conflicting catalog handlers"));
                            }
                            handler = Some(*h);
                        }
                    }
                    let handler = handler.ok_or_else(|| fail("unknown catalog operation"))?;
                    let inputs = rest[..arrow]
                        .iter()
                        .map(|t| result.typed(t, span))
                        .collect::<Result<Vec<_>, _>>()?;
                    let output = result.typed(ret, span)?;
                    result.add_entity(
                        name,
                        EntityKind::Operation {
                            catalog_id: catalog_id.to_owned(),
                            inputs,
                            output,
                            handler: handler.to_owned(),
                        },
                        span,
                    )?;
                }
                ["relation", name, kind, from, to] => {
                    let kind =
                        RelationKind::parse(kind).ok_or_else(|| fail("unknown relation kind"))?;
                    let from = result.resolve(from, span)?;
                    let to = result.resolve(to, span)?;
                    result.add_relation(name, kind, from, to, span)?;
                }
                ["convert", name, op, cost] => {
                    let operation = result.resolve(op, span)?;
                    let EntityKind::Operation { inputs, output, .. } =
                        &result.entities[operation.0].kind
                    else {
                        return Err(fail("conversion requires a declared operation"));
                    };
                    let [from] = inputs.as_slice() else {
                        return Err(fail("conversion requires exactly one input"));
                    };
                    let cost = cost
                        .parse::<u32>()
                        .ok()
                        .filter(|&v| v > 0)
                        .ok_or_else(|| fail("conversion cost must be a positive u32"))?;
                    if result.relations.iter().any(|r| matches!(r.kind, RelationKind::Converts { operation: o, .. } if o == operation)) {
                        return Err(fail("one conversion declaration per operation"));
                    }
                    result.add_relation(
                        name,
                        RelationKind::Converts { operation, cost },
                        *from,
                        *output,
                        span,
                    )?;
                }
                _ => return Err(fail("unknown relation declaration")),
            }
        }
        if !header {
            return Err(diag([0, 0], "missing relations 1 header"));
        }
        result.validate_consistency()?;
        Ok(result)
    }

    fn add_entity(
        &mut self,
        name: &str,
        kind: EntityKind,
        span: [u32; 2],
    ) -> Result<(), Vec<Diagnostic>> {
        if !valid_name(name) || self.by_name.contains_key(name) {
            return Err(diag(span, "invalid or duplicate entity name"));
        }
        let id = EntityId(self.entities.len());
        self.by_name.insert(name.to_owned(), id);
        if let EntityKind::Operation { catalog_id, .. } = &kind {
            self.by_operation.insert(catalog_id.clone(), id);
        }
        self.incident.push(vec![]);
        self.entities.push(Entity {
            name: name.to_owned(),
            kind,
            span,
        });
        Ok(())
    }

    fn resolve(&self, name: &str, span: [u32; 2]) -> Result<EntityId, Vec<Diagnostic>> {
        self.id(name)
            .ok_or_else(|| diag(span, format!("unknown entity {name}")))
    }

    fn typed(&self, name: &str, span: [u32; 2]) -> Result<EntityId, Vec<Diagnostic>> {
        let id = self.resolve(name, span)?;
        if self.entities[id.0].kind != EntityKind::Type {
            return Err(diag(span, "operation endpoint must be a declared type"));
        }
        Ok(id)
    }

    fn add_relation(
        &mut self,
        name: &str,
        kind: RelationKind,
        from: EntityId,
        to: EntityId,
        span: [u32; 2],
    ) -> Result<(), Vec<Diagnostic>> {
        if !valid_name(name) || self.by_relation.contains_key(name) {
            return Err(diag(span, "invalid or duplicate relation name"));
        }
        if !kind.accepts(&self.entities[from.0].kind, &self.entities[to.0].kind) {
            return Err(diag(span, "relation endpoint kinds are incompatible"));
        }
        if self.relations.iter().any(|r| {
            r.kind == kind
                && ((r.from == from && r.to == to)
                    || (kind.symmetric() && r.from == to && r.to == from))
        }) {
            return Err(diag(span, "duplicate relation fact"));
        }
        let id = RelationId(self.relations.len());
        self.by_relation.insert(name.to_owned(), id);
        self.incident[from.0].push(id);
        if from != to {
            self.incident[to.0].push(id);
        }
        self.relations.push(Relation {
            name: name.to_owned(),
            kind,
            from,
            to,
            span,
        });
        Ok(())
    }

    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }
    pub fn relations(&self) -> &[Relation] {
        &self.relations
    }
    pub fn id(&self, name: &str) -> Option<EntityId> {
        self.by_name.get(name).copied()
    }
    pub fn operation_id(&self, catalog_id: &str) -> Option<EntityId> {
        self.by_operation.get(catalog_id).copied()
    }
    pub fn relation_id(&self, name: &str) -> Option<RelationId> {
        self.by_relation.get(name).copied()
    }
    pub fn entity(&self, id: EntityId) -> Option<&Entity> {
        self.entities.get(id.0)
    }
    pub fn relation(&self, id: RelationId) -> Option<&Relation> {
        self.relations.get(id.0)
    }
}

/// Relation queries are intentionally limited to explicit, documented
/// inference rules. Failure to find a proof is not proof of negation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryKind {
    Equivalent,
    Refines,
    Satisfies,
    Depends,
    Compatible,
    Incompatible,
    Implements,
}

impl QueryKind {
    fn relation(self) -> RelationKind {
        match self {
            Self::Equivalent => RelationKind::Equivalent,
            Self::Refines => RelationKind::Refines,
            Self::Satisfies => RelationKind::Satisfies,
            Self::Depends => RelationKind::Depends,
            Self::Compatible => RelationKind::Compatible,
            Self::Incompatible => RelationKind::Incompatible,
            Self::Implements => RelationKind::Implements,
        }
    }

    fn reflexive(self) -> bool {
        matches!(self, Self::Equivalent | Self::Refines | Self::Satisfies)
    }

    // True when a path must traverse at least one primary fact.
    fn marked(self) -> bool {
        matches!(self, Self::Compatible | Self::Incompatible | Self::Depends)
    }

    fn permits(self, kind: RelationKind, marked: bool) -> bool {
        match self {
            Self::Equivalent => kind == RelationKind::Equivalent,
            Self::Refines => matches!(kind, RelationKind::Equivalent | RelationKind::Refines),
            Self::Satisfies | Self::Implements => {
                matches!(
                    kind,
                    RelationKind::Equivalent | RelationKind::Refines | RelationKind::Satisfies
                ) || (self == Self::Implements && kind == RelationKind::Implements)
            }
            Self::Depends => kind == RelationKind::Depends,
            Self::Compatible | Self::Incompatible => {
                kind == RelationKind::Equivalent || (!marked && kind == self.relation())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryError {
    UnknownEntity(EntityId),
    WrongEndpointKind,
    InvalidBudget,
    ContextTooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofStep {
    pub relation: RelationId,
    /// Traversal direction (may reverse a symmetric declared fact).
    pub from: EntityId,
    pub to: EntityId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub kind: QueryKind,
    pub from: EntityId,
    pub to: EntityId,
    pub steps: Vec<ProofStep>,
    pub examined: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryResult {
    Proven(Proof),
    NoProof { examined: usize },
    BudgetExceeded { examined: usize },
}

const MAX_QUERY_BUDGET: usize = 1_000_000;

impl Algebra {
    /// Deterministic breadth-first proof search. Budget counts incident edge
    /// examinations (including rejected edges), not elapsed time. IDs are local
    /// to this algebra. Equivalence is never executable conversion evidence.
    pub fn query(
        &self,
        kind: QueryKind,
        from: EntityId,
        to: EntityId,
        budget: usize,
    ) -> Result<QueryResult, QueryError> {
        let a = self.entity(from).ok_or(QueryError::UnknownEntity(from))?;
        let b = self.entity(to).ok_or(QueryError::UnknownEntity(to))?;
        if !kind.relation().accepts(&a.kind, &b.kind) {
            return Err(QueryError::WrongEndpointKind);
        }
        if !(1..=MAX_QUERY_BUDGET).contains(&budget) {
            return Err(QueryError::InvalidBudget);
        }
        if from == to && kind.reflexive() {
            return Ok(QueryResult::Proven(Proof {
                kind,
                from,
                to,
                steps: vec![],
                examined: 0,
            }));
        }
        let start = from.0 * 2;
        let goal = to.0 * 2 + usize::from(kind.marked());
        let mut previous: Vec<Option<(usize, ProofStep)>> = vec![None; self.entities.len() * 2];
        let mut visited = vec![false; previous.len()];
        visited[start] = true;
        let mut queue = VecDeque::from([start]);
        let mut examined = 0;
        while let Some(state) = queue.pop_front() {
            let at = EntityId(state / 2);
            let marked = state % 2 != 0;
            for &id in &self.incident[at.0] {
                if examined == budget {
                    return Ok(QueryResult::BudgetExceeded { examined });
                }
                examined += 1;
                let r = &self.relations[id.0];
                if !kind.permits(r.kind, marked) {
                    continue;
                }
                let next = if r.from == at {
                    r.to
                } else if r.kind.symmetric() {
                    r.from
                } else {
                    continue;
                };
                let next_marked = marked || (kind.marked() && r.kind == kind.relation());
                let index = next.0 * 2 + usize::from(next_marked);
                if visited[index] {
                    continue;
                }
                visited[index] = true;
                previous[index] = Some((
                    state,
                    ProofStep {
                        relation: id,
                        from: at,
                        to: next,
                    },
                ));
                if index == goal {
                    let mut steps = vec![];
                    let mut cursor = goal;
                    while let Some((prior, step)) = previous[cursor] {
                        steps.push(step);
                        cursor = prior;
                    }
                    steps.reverse();
                    return Ok(QueryResult::Proven(Proof {
                        kind,
                        from,
                        to,
                        steps,
                        examined,
                    }));
                }
                queue.push_back(index);
            }
        }
        Ok(QueryResult::NoProof { examined })
    }
}

/// Static context for unary operation composition. Context capabilities are
/// supplied facts, not values generated by selected operations. If a capability
/// goal is specified it must be implemented by the final conversion step.
pub struct CompositionRequest<'a> {
    pub from: EntityId,
    pub to: EntityId,
    pub goal: Option<EntityId>,
    pub available: &'a [EntityId],
    pub budget: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequirementWitness {
    /// A declared dependency leading to this required capability.
    pub relation: RelationId,
    pub capability: EntityId,
    /// An explicitly available capability satisfying the requirement.
    pub supplied: EntityId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedConversion {
    pub conversion: RelationId,
    pub missing: EntityId,
    pub dependency: RelationId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompositionStep {
    pub conversion: RelationId,
    pub operation: EntityId,
    pub from: EntityId,
    pub to: EntityId,
    pub cost: u32,
    pub requirements: Vec<RequirementWitness>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Composition {
    pub steps: Vec<CompositionStep>,
    pub cost: u64,
    pub goal_proof: Option<Proof>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositionStatus {
    Found,
    NoPath,
    BudgetExceeded,
}

#[derive(Clone, Debug)]
pub struct CompositionResult {
    pub status: CompositionStatus,
    pub plan: Option<Composition>,
    /// First unavailable prerequisite per blocked conversion examined.
    pub blocked: Vec<BlockedConversion>,
    pub examined: usize,
}

pub(crate) struct Work {
    pub(crate) budget: usize,
    pub(crate) examined: usize,
}
impl Work {
    pub(crate) fn spend(&mut self) -> Result<(), ()> {
        if self.examined == self.budget {
            return Err(());
        }
        self.examined += 1;
        Ok(())
    }
}

pub(crate) enum Gate {
    Ready(Vec<RequirementWitness>),
    Blocked {
        missing: EntityId,
        dependency: RelationId,
    },
}

impl Algebra {
    /// Cheapest exact-type path over declared unary conversions, using positive
    /// integer costs. Dijkstra tie-breaking is deterministic (state ID then
    /// declaration order). No executable substitution based on equivalence.
    /// The work budget covers edge examinations in context closure, prerequisite
    /// queries, capability proofs and path search.
    pub fn compose(
        &self,
        request: CompositionRequest<'_>,
    ) -> Result<CompositionResult, QueryError> {
        let kind = |id| {
            self.entity(id)
                .map(|e| &e.kind)
                .ok_or(QueryError::UnknownEntity(id))
        };
        if *kind(request.from)? != EntityKind::Type || *kind(request.to)? != EntityKind::Type {
            return Err(QueryError::WrongEndpointKind);
        }
        if let Some(goal) = request.goal {
            if *kind(goal)? != EntityKind::Capability {
                return Err(QueryError::WrongEndpointKind);
            }
        }
        if request.available.len() > MAX_DECLARATIONS {
            return Err(QueryError::ContextTooLarge);
        }
        for &id in request.available {
            if *kind(id)? != EntityKind::Capability {
                return Err(QueryError::WrongEndpointKind);
            }
        }
        if !(1..=MAX_QUERY_BUDGET).contains(&request.budget) {
            return Err(QueryError::InvalidBudget);
        }
        let mut work = Work {
            budget: request.budget,
            examined: 0,
        };
        let mut blocked = vec![];
        let result = self.compose_inner(&request, &mut work, &mut blocked);
        let (status, plan) = match result {
            Ok(Some(plan)) => (CompositionStatus::Found, Some(plan)),
            Ok(None) => (CompositionStatus::NoPath, None),
            Err(()) => (CompositionStatus::BudgetExceeded, None),
        };
        Ok(CompositionResult {
            status,
            plan,
            blocked,
            examined: work.examined,
        })
    }

    pub(crate) fn available_origins(
        &self,
        supplied: &[EntityId],
        work: &mut Work,
    ) -> Result<Vec<Option<EntityId>>, ()> {
        let mut origins = vec![None; self.entities.len()];
        let mut queue = VecDeque::new();
        // Sort by declaration ID so equivalent supplied sets give the same witness.
        let mut supplied = supplied.to_vec();
        supplied.sort_unstable();
        supplied.dedup();
        for id in supplied {
            origins[id.0] = Some(id);
            queue.push_back(id);
        }
        while let Some(at) = queue.pop_front() {
            for &id in &self.incident[at.0] {
                work.spend()?;
                let r = &self.relations[id.0];
                if !matches!(
                    r.kind,
                    RelationKind::Equivalent | RelationKind::Refines | RelationKind::Satisfies
                ) {
                    continue;
                }
                let next = if r.from == at {
                    r.to
                } else if r.kind == RelationKind::Equivalent {
                    r.from
                } else {
                    continue;
                };
                if origins[next.0].is_none() {
                    origins[next.0] = origins[at.0];
                    queue.push_back(next);
                }
            }
        }
        Ok(origins)
    }

    pub(crate) fn gate(
        &self,
        operation: EntityId,
        origins: &[Option<EntityId>],
        work: &mut Work,
    ) -> Result<Gate, ()> {
        let mut visited = vec![false; self.entities.len()];
        let mut required = vec![false; self.entities.len()];
        visited[operation.0] = true;
        let mut queue = VecDeque::from([operation]);
        let mut requirements = vec![];
        while let Some(at) = queue.pop_front() {
            for &id in &self.incident[at.0] {
                work.spend()?;
                let r = &self.relations[id.0];
                // An implementation promises all its declared capabilities.
                // Follow those and their implications to discover inherited
                // prerequisites, but do not assume the promises are available.
                let next = match r.kind {
                    RelationKind::Depends if r.from == at => {
                        if !required[r.to.0] {
                            required[r.to.0] = true;
                            let Some(supplied) = origins[r.to.0] else {
                                return Ok(Gate::Blocked {
                                    missing: r.to,
                                    dependency: id,
                                });
                            };
                            requirements.push(RequirementWitness {
                                relation: id,
                                capability: r.to,
                                supplied,
                            });
                        }
                        r.to
                    }
                    RelationKind::Implements | RelationKind::Refines | RelationKind::Satisfies
                        if r.from == at =>
                    {
                        r.to
                    }
                    RelationKind::Equivalent => {
                        if r.from == at {
                            r.to
                        } else {
                            r.from
                        }
                    }
                    _ => continue,
                };
                if !visited[next.0] {
                    visited[next.0] = true;
                    queue.push_back(next);
                }
            }
        }
        Ok(Gate::Ready(requirements))
    }

    fn compose_inner(
        &self,
        request: &CompositionRequest<'_>,
        work: &mut Work,
        blocked: &mut Vec<BlockedConversion>,
    ) -> Result<Option<Composition>, ()> {
        let start = request.from.0 * 2;
        let goal = request.to.0 * 2 + usize::from(request.goal.is_some());
        if start == goal {
            return Ok(Some(Composition {
                steps: vec![],
                cost: 0,
                goal_proof: None,
            }));
        }
        let origins = self.available_origins(request.available, work)?;
        let mut distance = vec![u64::MAX; self.entities.len() * 2];
        let mut previous: Vec<Option<(usize, RelationId)>> = vec![None; distance.len()];
        let mut gates = HashMap::new();
        let mut goal_proofs: HashMap<EntityId, Option<Proof>> = HashMap::new();
        let mut heap = BinaryHeap::from([Reverse((0u64, start))]);
        distance[start] = 0;
        while let Some(Reverse((cost, state))) = heap.pop() {
            if cost != distance[state] {
                continue;
            }
            if state == goal {
                let mut steps = vec![];
                let mut cursor = goal;
                while let Some((prior, id)) = previous[cursor] {
                    let r = &self.relations[id.0];
                    let RelationKind::Converts { operation, cost } = r.kind else {
                        unreachable!()
                    };
                    let Gate::Ready(requirements) = &gates[&operation] else {
                        unreachable!()
                    };
                    steps.push(CompositionStep {
                        conversion: id,
                        operation,
                        from: r.from,
                        to: r.to,
                        cost,
                        requirements: requirements.clone(),
                    });
                    cursor = prior;
                }
                steps.reverse();
                let goal_proof = request
                    .goal
                    .and_then(|_| steps.last())
                    .and_then(|s| goal_proofs.get(&s.operation))
                    .cloned()
                    .flatten();
                return Ok(Some(Composition {
                    steps,
                    cost,
                    goal_proof,
                }));
            }
            let at = EntityId(state / 2);
            for &id in &self.incident[at.0] {
                work.spend()?;
                let r = &self.relations[id.0];
                let RelationKind::Converts {
                    operation,
                    cost: edge_cost,
                } = r.kind
                else {
                    continue;
                };
                if r.from != at {
                    continue;
                }
                let gate = match gates.entry(operation) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(self.gate(operation, &origins, work)?)
                    }
                };
                if let Gate::Blocked {
                    missing,
                    dependency,
                } = gate
                {
                    if !blocked.iter().any(|b| b.conversion == id) {
                        blocked.push(BlockedConversion {
                            conversion: id,
                            missing: *missing,
                            dependency: *dependency,
                        });
                    }
                    continue;
                }
                let mut achieved = false;
                if let Some(cap) = request.goal {
                    let proof = match goal_proofs.entry(operation) {
                        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::hash_map::Entry::Vacant(e) => {
                            let remaining = work.budget - work.examined;
                            if remaining == 0 {
                                return Err(());
                            }
                            let query = self
                                .query(QueryKind::Implements, operation, cap, remaining)
                                .expect("checked kinds and budget");
                            match query {
                                QueryResult::Proven(proof) => {
                                    work.examined += proof.examined;
                                    e.insert(Some(proof))
                                }
                                QueryResult::NoProof { examined } => {
                                    work.examined += examined;
                                    e.insert(None)
                                }
                                QueryResult::BudgetExceeded { examined } => {
                                    work.examined += examined;
                                    return Err(());
                                }
                            }
                        }
                    };
                    achieved = proof.is_some();
                }
                let next = r.to.0 * 2 + usize::from(achieved);
                // At most twice the declared entity count on a shortest path,
                // so a positive u32 edge cost cannot overflow u64.
                let next_cost = cost + u64::from(edge_cost);
                if next_cost < distance[next] {
                    distance[next] = next_cost;
                    previous[next] = Some((state, id));
                    heap.push(Reverse((next_cost, next)));
                }
            }
        }
        Ok(None)
    }
}

/// Canonical equivalence classes for consistency checking only. This never
/// changes catalog type identities or executable conversion endpoints.
fn root(parent: &mut [usize], mut at: usize) -> usize {
    while parent[at] != at {
        parent[at] = parent[parent[at]];
        at = parent[at];
    }
    at
}

impl Algebra {
    fn validate_consistency(&self) -> Result<(), Vec<Diagnostic>> {
        let mut classes: Vec<_> = (0..self.entities.len()).collect();
        for r in &self.relations {
            if r.kind == RelationKind::Equivalent {
                let a = root(&mut classes, r.from.0);
                let b = root(&mut classes, r.to.0);
                classes[a.max(b)] = a.min(b);
            }
        }
        for i in 0..classes.len() {
            classes[i] = root(&mut classes, i);
        }
        let mut compatibility: HashMap<(usize, usize), RelationId> = HashMap::new();
        for (i, r) in self.relations.iter().enumerate() {
            if !matches!(
                r.kind,
                RelationKind::Compatible | RelationKind::Incompatible
            ) {
                continue;
            }
            let a = classes[r.from.0];
            let b = classes[r.to.0];
            let id = RelationId(i);
            if r.kind == RelationKind::Incompatible && a == b {
                let mut facts = vec![id];
                self.equivalent_evidence(r.from, r.to, &mut facts);
                return Err(
                    self.conflict_diagnostics("incompatibility contradicts equivalence", facts)
                );
            }
            if let Some(&prior) = compatibility.get(&(a.min(b), a.max(b))) {
                let p = &self.relations[prior.0];
                if p.kind != r.kind {
                    let mut facts = vec![prior, id];
                    if classes[p.from.0] == a {
                        self.equivalent_evidence(p.from, r.from, &mut facts);
                        self.equivalent_evidence(p.to, r.to, &mut facts);
                    } else {
                        self.equivalent_evidence(p.from, r.to, &mut facts);
                        self.equivalent_evidence(p.to, r.from, &mut facts);
                    }
                    return Err(
                        self.conflict_diagnostics("contradictory compatibility facts", facts)
                    );
                }
            } else {
                compatibility.insert((a.min(b), a.max(b)), id);
            }
        }
        // Strict refinement and capability implication form an acyclic order
        // after equivalence collapse. Express mutual implication explicitly as
        // equivalence. Dependencies similarly cannot require themselves.
        for (kinds, message) in [
            (
                &[RelationKind::Refines, RelationKind::Satisfies][..],
                "strict refinement/implication cycle",
            ),
            (&[RelationKind::Depends][..], "capability dependency cycle"),
        ] {
            if let Some(cycle) = self.cycle(&classes, kinds) {
                let mut facts = cycle.clone();
                for i in 0..cycle.len() {
                    let a = &self.relations[cycle[i].0];
                    let b = &self.relations[cycle[(i + 1) % cycle.len()].0];
                    self.equivalent_evidence(a.to, b.from, &mut facts);
                }
                return Err(self.conflict_diagnostics(message, facts));
            }
        }
        Ok(())
    }

    fn equivalent_evidence(&self, a: EntityId, b: EntityId, facts: &mut Vec<RelationId>) {
        if a == b {
            return;
        }
        // All declared facts are bounded; a plain equivalence BFS examines
        // at most twice the declaration count, far below the global limit.
        if let Ok(QueryResult::Proven(proof)) =
            self.query(QueryKind::Equivalent, a, b, MAX_QUERY_BUDGET)
        {
            facts.extend(proof.steps.iter().map(|s| s.relation));
        }
    }

    fn conflict_diagnostics(&self, message: &str, facts: Vec<RelationId>) -> Vec<Diagnostic> {
        let mut seen = HashSet::new();
        facts
            .into_iter()
            .filter(|id| seen.insert(*id))
            .map(|id| {
                let r = &self.relations[id.0];
                Diagnostic::new("relation-algebra", r.span, format!("{message}: {}", r.name))
            })
            .collect()
    }

    /// Iterative DFS on canonical classes, preserving deterministic declared
    /// edge order. Returns a concrete cycle rather than simply a visited set.
    fn cycle(&self, classes: &[usize], kinds: &[RelationKind]) -> Option<Vec<RelationId>> {
        let mut outgoing = vec![vec![]; classes.len()];
        for (i, r) in self.relations.iter().enumerate() {
            if kinds.contains(&r.kind) {
                outgoing[classes[r.from.0]].push((classes[r.to.0], RelationId(i)));
            }
        }
        let mut color = vec![0u8; classes.len()];
        let mut parent: Vec<Option<(usize, RelationId)>> = vec![None; classes.len()];
        for start in 0..classes.len() {
            if color[start] != 0 {
                continue;
            }
            color[start] = 1;
            let mut stack = vec![(start, 0usize)];
            while let Some((at, index)) = stack.last_mut() {
                if *index == outgoing[*at].len() {
                    color[*at] = 2;
                    stack.pop();
                    continue;
                }
                let (next, edge) = outgoing[*at][*index];
                *index += 1;
                match color[next] {
                    0 => {
                        color[next] = 1;
                        parent[next] = Some((*at, edge));
                        stack.push((next, 0));
                    }
                    1 => {
                        let mut chain = vec![edge];
                        let mut cursor = *at;
                        while cursor != next {
                            let (prior, relation) = parent[cursor].expect("gray ancestor");
                            chain.push(relation);
                            cursor = prior;
                        }
                        chain.reverse();
                        return Some(chain);
                    }
                    _ => {}
                }
            }
        }
        None
    }
}

/// Bind a direct original semantic-graph operation to a declared relation
/// operation, rechecking ordered nominal operands, result and handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphBindingError {
    UnknownTerm(usize),
    ContractMismatch { term: usize, span: [u32; 2] },
}

impl Algebra {
    pub fn operation_for_term(
        &self,
        graph: &crate::semantic_graph::Graph,
        term: crate::semantic_graph::TermId,
    ) -> Result<Option<EntityId>, GraphBindingError> {
        use crate::semantic_graph::Term;
        let node = graph
            .nodes()
            .get(term)
            .ok_or(GraphBindingError::UnknownTerm(term))?;
        let Term::Operation {
            id,
            intrinsic,
            operands,
        } = &node.term
        else {
            return Ok(None);
        };
        let Some(entity) = self.operation_id(id) else {
            return Ok(None);
        };
        let EntityKind::Operation {
            inputs,
            output,
            handler,
            ..
        } = &self.entities[entity.0].kind
        else {
            return Err(GraphBindingError::ContractMismatch {
                term,
                span: node.span,
            });
        };
        if self.entities[output.0].name != node.ty
            || handler != intrinsic.handler()
            || inputs.len() != operands.len()
            || !inputs.iter().zip(operands).all(|(expected, &actual)| {
                self.entities[expected.0].name == graph.nodes()[actual].ty
            })
        {
            return Err(GraphBindingError::ContractMismatch {
                term,
                span: node.span,
            });
        }
        Ok(Some(entity))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Profile, Signature, TriviaPolicy};

    const CATALOG: Language<'static> = Language {
        trivia: TriviaPolicy::Nitrogen,
        profile: Profile::Typed,
        rules: &[],
        start: 0,
        types: &["A", "B", "C"],
        operations: &[
            Signature {
                id: "Convert",
                inputs: &["A"],
                result: "B",
            },
            Signature {
                id: "Combine",
                inputs: &["A", "B"],
                result: "C",
            },
            Signature {
                id: "Direct",
                inputs: &["A"],
                result: "C",
            },
            Signature {
                id: "Finish",
                inputs: &["C"],
                result: "C",
            },
            Signature {
                id: "Next",
                inputs: &["B"],
                result: "C",
            },
        ],
        handlers: &["convert", "combine", "direct", "finish", "next"],
        checks: &[],
        helpers: &[],
        rule_checks: &[],
        patterns: &[],
        source_hash: "",
    };
    const DECLARATIONS: &str = "relations 1\ntype A\ntype B\ntype C\ncapability Fast\ncapability Ready\noperation Convert A -> B\noperation Combine A B -> C\noperation Next B -> C\n";
    fn parse(extra: &str) -> Result<Algebra, Vec<Diagnostic>> {
        Algebra::parse(&format!("{DECLARATIONS}{extra}"), &[&CATALOG])
    }
    #[test]
    fn catalog_operations_can_have_local_aliases_without_duplicate_identity() {
        let a = Algebra::parse("relations 1\ntype A\ntype B\noperation convert-alias = Convert A -> B\nconvert ab convert-alias 1", &[&CATALOG]).unwrap();
        assert_eq!(a.operation_id("Convert"), a.id("convert-alias"));
        assert!(a.id("Convert").is_none());
        let op = a.entity(a.operation_id("Convert").unwrap()).unwrap();
        assert!(
            matches!(&op.kind, EntityKind::Operation { catalog_id, .. } if catalog_id == "Convert")
        );
    }

    #[test]
    fn inconsistent_facts_report_cycle_or_conflict_sources() {
        for (facts, names) in [
            (
                "relation a refines A B\nrelation b refines B A",
                vec!["a", "b"],
            ),
            (
                "relation eq equivalent A B\nrelation cycle refines A B",
                vec!["eq", "cycle"],
            ),
            (
                "relation a depends Fast Ready\nrelation b depends Ready Fast",
                vec!["a", "b"],
            ),
            (
                "relation eq equivalent Fast Ready\nrelation a depends Fast Ready",
                vec!["eq", "a"],
            ),
            (
                "relation a satisfies Fast Ready\nrelation b refines Ready Fast",
                vec!["a", "b"],
            ),
            (
                "relation eq equivalent A B\nrelation a compatible A C\nrelation b incompatible C B",
                vec!["eq", "a", "b"],
            ),
            (
                "relation eq equivalent A B\nrelation a incompatible A B",
                vec!["eq", "a"],
            ),
            ("relation a incompatible A A", vec!["a"]),
        ] {
            let d = parse(facts).unwrap_err();
            let source = format!("{DECLARATIONS}{facts}");
            for name in names {
                assert!(
                    d.iter()
                        .any(|d| source[d.span[0] as usize..d.span[1] as usize]
                            .starts_with(&format!("relation {name} "))),
                    "{facts}: {d:?}"
                );
            }
        }
        let a = parse(
            "relation ab equivalent A B\nrelation bc equivalent B C\nrelation ca equivalent C A",
        )
        .unwrap();
        assert!(matches!(
            a.query(
                QueryKind::Equivalent,
                a.id("A").unwrap(),
                a.id("C").unwrap(),
                10
            )
            .unwrap(),
            QueryResult::Proven(_)
        ));
        assert!(matches!(
            a.query(
                QueryKind::Incompatible,
                a.id("A").unwrap(),
                a.id("C").unwrap(),
                100
            )
            .unwrap(),
            QueryResult::NoProof { .. }
        ));
    }

    #[test]
    fn composition_budget_and_tie_breaks_are_deterministic() {
        let a = parse("operation Direct A -> C\noperation Finish C -> C\nconvert ab Convert 2\nconvert bc Next 3\nconvert ac Direct 5\nconvert loop Finish 1").unwrap();
        let id = |n| a.id(n).unwrap();
        let go = |budget| {
            a.compose(CompositionRequest {
                from: id("A"),
                to: id("C"),
                goal: None,
                available: &[],
                budget,
            })
            .unwrap()
        };
        let full = go(100);
        let plan = full.plan.unwrap();
        assert_eq!(plan.cost, 5);
        assert_eq!(plan, go(100).plan.unwrap());
        assert_eq!(plan.steps.len(), 1);
        for budget in 1..full.examined {
            let result = go(budget);
            assert_eq!(result.status, CompositionStatus::BudgetExceeded);
            assert_eq!(result.examined, budget);
            assert!(result.plan.is_none());
        }
        assert_eq!(go(full.examined).plan.unwrap(), plan);
        let too_many = vec![id("Fast"); MAX_DECLARATIONS + 1];
        assert!(matches!(
            a.compose(CompositionRequest {
                from: id("A"),
                to: id("C"),
                goal: None,
                available: &too_many,
                budget: 10
            }),
            Err(QueryError::ContextTooLarge)
        ));
    }

    #[test]
    fn implementation_inherits_capability_prerequisites_without_fabricating_context() {
        let a = parse("capability Base\nrelation impl implements Next Fast\nrelation refine refines Fast Base\nrelation need depends Base Ready\nconvert bc Next 3\n").unwrap();
        let id = |n| a.id(n).unwrap();
        let go = |available: &[EntityId]| {
            a.compose(CompositionRequest {
                from: id("B"),
                to: id("C"),
                goal: Some(id("Base")),
                available,
                budget: 100,
            })
            .unwrap()
        };
        let missing = go(&[]);
        assert_eq!(missing.status, CompositionStatus::NoPath);
        assert_eq!(missing.blocked[0].missing, id("Ready"));
        let plan = go(&[id("Ready")]).plan.unwrap();
        assert_eq!(plan.cost, 3);
        assert_eq!(
            plan.steps[0].requirements[0].relation,
            a.relation_id("need").unwrap()
        );
    }

    #[test]
    fn composition_selects_cheapest_eligible_exact_path_and_goal() {
        let a = parse("operation Direct A -> C\noperation Finish C -> C\ncapability Context\ncapability Calibration\ncapability Basic\nrelation ctx refines Context Ready\nrelation req depends Convert Ready\nrelation extra depends Ready Calibration\nrelation impl implements Next Fast\nrelation finish implements Finish Fast\nrelation direct_req depends Direct Basic\nconvert ab Convert 2\nconvert bc Next 3\nconvert ac Direct 8\nconvert cc Finish 1\n").unwrap();
        let id = |name| a.id(name).unwrap();
        let go = |available: &[EntityId], goal, budget| {
            a.compose(CompositionRequest {
                from: id("A"),
                to: id("C"),
                goal,
                available,
                budget,
            })
            .unwrap()
        };
        let unavailable = go(&[], None, 1000);
        assert_eq!(unavailable.status, CompositionStatus::NoPath);
        assert!(unavailable.blocked.iter().any(|b| b.missing == id("Ready")));
        let partial = go(&[id("Context"), id("Basic")], Some(id("Fast")), 1000);
        let plan = partial.plan.unwrap();
        assert_eq!(plan.cost, 9); // Direct then same-type Finish
        assert_eq!(
            plan.steps.iter().map(|s| s.operation).collect::<Vec<_>>(),
            [id("Direct"), id("Finish")]
        );
        assert!(
            partial
                .blocked
                .iter()
                .any(|b| b.missing == id("Calibration"))
        );
        let full = go(&[id("Context"), id("Calibration")], Some(id("Fast")), 1000);
        let plan = full.plan.unwrap();
        assert_eq!(plan.cost, 5);
        assert_eq!(
            plan.steps.iter().map(|s| s.operation).collect::<Vec<_>>(),
            [id("Convert"), id("Next")]
        );
        assert_eq!(plan.steps[0].requirements.len(), 2);
        assert_eq!(plan.steps[0].requirements[0].supplied, id("Context"));
        assert!(plan.goal_proof.is_some());
        assert_eq!(
            go(&[id("Context")], None, 1).status,
            CompositionStatus::BudgetExceeded
        );
        // Equivalence does not authorize implicit conversion.
        let b = parse("relation eq equivalent A C").unwrap();
        let result = b
            .compose(CompositionRequest {
                from: b.id("A").unwrap(),
                to: b.id("C").unwrap(),
                goal: None,
                available: &[],
                budget: 10,
            })
            .unwrap();
        assert_eq!(result.status, CompositionStatus::NoPath);
    }

    #[test]
    fn bounded_queries_preserve_direction_and_evidence() {
        let a = parse(
            "capability Base\ncapability Alias\nrelation eq equivalent A B\nrelation ref refines B C\nrelation eqcap equivalent Base Alias\nrelation sat satisfies Fast Base\nrelation impl implements Convert Fast\nrelation req depends Convert Ready\nrelation req2 depends Ready Base\nrelation comp compatible A C\n",
        ).unwrap();
        let id = |name| a.id(name).unwrap();
        let q = |kind, from, to| a.query(kind, id(from), id(to), 100).unwrap();
        let QueryResult::Proven(p) = q(QueryKind::Refines, "A", "C") else {
            panic!()
        };
        assert_eq!(
            p.steps
                .iter()
                .map(|s| a.relation(s.relation).unwrap().name.as_str())
                .collect::<Vec<_>>(),
            ["eq", "ref"]
        );
        let QueryResult::Proven(p) = q(QueryKind::Equivalent, "B", "A") else {
            panic!()
        };
        assert_eq!((p.steps[0].from, p.steps[0].to), (id("B"), id("A")));
        assert!(matches!(
            q(QueryKind::Refines, "C", "A"),
            QueryResult::NoProof { .. }
        ));
        let QueryResult::Proven(p) = q(QueryKind::Implements, "Convert", "Alias") else {
            panic!()
        };
        assert_eq!(p.steps.len(), 3);
        assert!(matches!(
            q(QueryKind::Depends, "Convert", "Base"),
            QueryResult::Proven(_)
        ));
        assert_eq!(
            a.query(QueryKind::Depends, id("Base"), id("Convert"), 100),
            Err(QueryError::WrongEndpointKind)
        );
        assert!(matches!(
            q(QueryKind::Compatible, "B", "C"),
            QueryResult::Proven(_)
        ));
        // A compatibility fact cannot be chained through another.
        let b = parse("relation ab compatible A B\nrelation bc compatible B C").unwrap();
        assert!(matches!(
            b.query(
                QueryKind::Compatible,
                b.id("A").unwrap(),
                b.id("C").unwrap(),
                100
            )
            .unwrap(),
            QueryResult::NoProof { .. }
        ));
        assert!(matches!(
            a.query(QueryKind::Refines, id("A"), id("C"), 1).unwrap(),
            QueryResult::BudgetExceeded { examined: 1 }
        ));
        assert_eq!(
            a.query(QueryKind::Equivalent, EntityId(999), id("C"), 1),
            Err(QueryError::UnknownEntity(EntityId(999)))
        );
        assert_eq!(
            a.query(QueryKind::Equivalent, id("A"), id("B"), 0),
            Err(QueryError::InvalidBudget)
        );
        assert!(
            matches!(q(QueryKind::Equivalent, "C", "C"), QueryResult::Proven(Proof { steps, .. }) if steps.is_empty())
        );
    }

    #[test]
    fn declarations_are_typed_and_provenanced() {
        let a = parse("relation impl implements Convert Fast\nrelation req depends Convert Ready\nconvert ab Convert 5\n").unwrap();
        let ab = a.relation(a.relation_id("ab").unwrap()).unwrap();
        assert_eq!((ab.from, ab.to), (a.id("A").unwrap(), a.id("B").unwrap()));
        assert!(matches!(ab.kind, RelationKind::Converts { cost: 5, .. }));
        assert!(ab.span[1] > ab.span[0]);
        assert_eq!(a.entities().len(), 8);
        assert!(a.entity(EntityId(999)).is_none());
    }
    #[test]
    fn rejects_bad_contracts_and_cardinality() {
        for bad in [
            "type Unknown",
            "capability A",
            "operation Fake A -> B",
            "operation another = Convert A -> B",
            "relation wrong equivalent A Fast",
            "relation wrong implements A Fast",
            "relation wrong depends Fast A",
            "convert wrong Combine 1",
            "convert wrong Convert 0",
            "convert wrong Convert 4294967296",
            "convert first Convert 1\nconvert second Convert 2",
            "relation first compatible A B\nrelation second compatible B A",
        ] {
            let d = parse(bad).unwrap_err();
            assert_eq!(d[0].category, "relation-algebra");
            assert!(d[0].span[0] >= DECLARATIONS.len() as u32, "{bad}");
        }
        for bad in [
            "relations 2",
            "relations 1\ntype A\ntype B\noperation Convert B -> A",
        ] {
            assert!(Algebra::parse(bad, &[&CATALOG]).is_err());
        }
        let conflicting = Language {
            handlers: &["wrong", "combine", "direct", "finish", "next"],
            ..CATALOG
        };
        assert!(Algebra::parse(DECLARATIONS, &[&CATALOG, &conflicting]).is_err());
        assert!(Algebra::parse(DECLARATIONS, &[&CATALOG, &CATALOG]).is_ok());
    }
}
