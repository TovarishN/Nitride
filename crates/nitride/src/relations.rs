//! Experimental typed relation algebra over catalog types, operations and
//! author-defined capabilities. Facts describe contracts, not host execution.
use crate::{Diagnostic, Language};
use std::collections::{HashMap, VecDeque};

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
                            .filter(|(_, s)| s.id == *name)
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
                id: "Next",
                inputs: &["B"],
                result: "C",
            },
        ],
        handlers: &["convert", "combine", "next"],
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
            handlers: &["wrong", "combine", "next"],
            ..CATALOG
        };
        assert!(Algebra::parse(DECLARATIONS, &[&CATALOG, &conflicting]).is_err());
        assert!(Algebra::parse(DECLARATIONS, &[&CATALOG, &CATALOG]).is_ok());
    }
}
