//! Experimental typed relation algebra over catalog types, operations and
//! author-defined capabilities. Facts describe contracts, not host execution.
use crate::{Diagnostic, Language};
use std::collections::HashMap;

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
