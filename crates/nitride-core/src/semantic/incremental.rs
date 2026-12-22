//! Editor semantic facts. IDs are independent of byte offsets and flat node IDs.
use super::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeclarationId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScopeId(u64);

fn identity() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug)]
pub struct DeclarationIdentity {
    pub id: DeclarationId,
    pub scope: ScopeId,
    pub name_span: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Candidates {
    Missing,
    Unique(DeclarationId),
    Ambiguous,
}

/// A lookup bucket. Missing and ambiguous buckets matter as well as a winner:
/// inserting a nearer or higher-priority declaration can change the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameDependency<'g> {
    pub scope: ScopeId,
    pub kind: &'g str,
    pub candidates: Candidates,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SemanticReuse {
    pub reused_bindings: u64,
    pub computed_bindings: u64,
    pub reused_overloads: u64,
    pub computed_overloads: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Anchor {
    pub rule: u16,
    pub span: [u32; 2],
}

#[derive(Clone, Copy)]
pub(crate) enum Resolution<'g> {
    Local(&'g str, DeclarationId),
    Value(&'g BuiltinValue<'g>),
    Call(&'g Builtin<'g>),
    Missing,
}

struct Lookup<'g> {
    scope: ScopeId,
    dependencies: Vec<NameDependency<'g>>,
    resolution: Resolution<'g>,
}

pub(crate) type Overload = Result<Option<u16>, ()>;

struct Decision<'g> {
    candidates: &'g [u16],
    arguments: Vec<&'g str>,
    selected: Overload,
}

pub struct ReferenceIdentity<'a, 'g> {
    pub span: [u32; 2],
    pub scope: ScopeId,
    pub target: Option<DeclarationId>,
    pub dependencies: &'a [NameDependency<'g>],
}

/// Visit only the buckets that can influence the answer.
pub(crate) fn read_dependencies<'g>(
    ordered: impl Iterator<Item = NameDependency<'g>>,
) -> Vec<NameDependency<'g>> {
    let mut dependencies = Vec::new();
    for dependency in ordered {
        dependencies.push(dependency);
        if dependency.candidates != Candidates::Missing {
            break;
        }
    }
    dependencies
}

pub(crate) fn local_resolution<'g>(dependencies: &[NameDependency<'g>]) -> Resolution<'g> {
    match dependencies.last() {
        Some(NameDependency {
            kind,
            candidates: Candidates::Unique(id),
            ..
        }) => Resolution::Local(kind, *id),
        _ => Resolution::Missing,
    }
}

/// Facts for one revision of a document. The established compiler still
/// validates syntax storage and produces byte-based bindings and HIR.
pub struct SemanticFacts<'g> {
    language: &'g Language<'g>,
    source: Box<str>,
    document: ScopeId,
    declarations: HashMap<Anchor, DeclarationIdentity>,
    lookups: HashMap<Anchor, Lookup<'g>>,
    overloads: HashMap<Anchor, Decision<'g>>,
    reuse: SemanticReuse,
}

impl<'g> SemanticFacts<'g> {
    pub fn document_scope(&self) -> ScopeId {
        self.document
    }

    pub fn declarations(&self) -> impl Iterator<Item = &DeclarationIdentity> {
        self.declarations.values()
    }

    /// The scope introduced by a template declaration in this revision.
    pub fn template_scope(&self, id: DeclarationId) -> Option<ScopeId> {
        self.declarations.iter().find_map(|(anchor, declaration)| {
            (declaration.id == id
                && matches!(
                    self.language.rules[anchor.rule as usize].action,
                    Action::Template { .. }
                ))
            .then_some(ScopeId(id.0))
        })
    }

    pub fn references(&self) -> impl Iterator<Item = ReferenceIdentity<'_, 'g>> {
        self.lookups.iter().map(|(anchor, lookup)| {
            let target = match lookup.resolution {
                Resolution::Local(_, id) => Some(id),
                _ => None,
            };
            ReferenceIdentity {
                span: anchor.span,
                scope: lookup.scope,
                target,
                dependencies: &lookup.dependencies,
            }
        })
    }

    pub fn reuse(&self) -> SemanticReuse {
        self.reuse
    }
}

pub(crate) struct Revision<'a, 'g> {
    old: Option<&'a SemanticFacts<'g>>,
    edit: Option<&'a TextEdit>,
    pub(crate) facts: SemanticFacts<'g>,
    nodes: HashMap<u32, DeclarationId>,
    sites: HashMap<DeclarationId, (u32, u32)>,
    duplicate_declarations: HashSet<Anchor>,
    duplicate_lookups: HashSet<Anchor>,
    duplicate_overloads: HashSet<Anchor>,
}

impl<'a, 'g> Revision<'a, 'g> {
    fn new(
        language: &'g Language<'g>,
        source: &str,
        old: Option<&'a SemanticFacts<'g>>,
        edit: Option<&'a TextEdit>,
    ) -> Self {
        let old = old.filter(|old| {
            std::ptr::eq(old.language, language) && matches_edit(&old.source, source, edit)
        });
        Self {
            old,
            edit,
            facts: SemanticFacts {
                language,
                source: source.into(),
                document: old.map_or_else(|| ScopeId(identity()), |old| old.document),
                declarations: HashMap::new(),
                lookups: HashMap::new(),
                overloads: HashMap::new(),
                reuse: SemanticReuse::default(),
            },
            nodes: HashMap::new(),
            sites: HashMap::new(),
            duplicate_declarations: HashSet::new(),
            duplicate_lookups: HashSet::new(),
            duplicate_overloads: HashSet::new(),
        }
    }

    pub(crate) fn document(&self) -> ScopeId {
        self.facts.document
    }

    pub(crate) fn declare(&mut self, anchor: Anchor, node: u32, scope: ScopeId) -> DeclarationId {
        let id = self
            .original(anchor)
            .and_then(|(old, anchor)| old.declarations.get(&anchor))
            .filter(|old| old.scope == scope && !self.sites.contains_key(&old.id))
            .map_or_else(|| DeclarationId(identity()), |old| old.id);
        self.nodes.insert(node, id);
        self.sites.insert(id, (anchor.span[0], node));
        retain_unique(
            &mut self.facts.declarations,
            &mut self.duplicate_declarations,
            anchor,
            DeclarationIdentity {
                id,
                scope,
                name_span: anchor.span,
            },
        );
        id
    }

    pub(crate) fn declaration(&self, node: u32) -> DeclarationId {
        self.nodes[&node]
    }

    pub(crate) fn scope(&self, template: u32) -> ScopeId {
        ScopeId(self.declaration(template).0)
    }

    pub(crate) fn site(&self, id: DeclarationId) -> (u32, u32) {
        self.sites[&id]
    }

    pub(crate) fn lookup(
        &mut self,
        anchor: Anchor,
        scope: ScopeId,
        dependencies: Vec<NameDependency<'g>>,
        resolve: impl FnOnce(&[NameDependency<'g>]) -> Result<Resolution<'g>, Diagnostic>,
    ) -> Result<Resolution<'g>, Diagnostic> {
        let previous = self
            .original(anchor)
            .and_then(|(old, anchor)| old.lookups.get(&anchor))
            .filter(|old| old.scope == scope && old.dependencies == dependencies);
        let resolution = if let Some(old) = previous {
            self.facts.reuse.reused_bindings += 1;
            old.resolution
        } else {
            self.facts.reuse.computed_bindings += 1;
            resolve(&dependencies)?
        };
        retain_unique(
            &mut self.facts.lookups,
            &mut self.duplicate_lookups,
            anchor,
            Lookup {
                scope,
                dependencies,
                resolution,
            },
        );
        Ok(resolution)
    }

    pub(crate) fn overload(
        &mut self,
        anchor: Anchor,
        candidates: &'g [u16],
        arguments: Vec<&'g str>,
        select: impl FnOnce() -> Result<Overload, Diagnostic>,
    ) -> Result<Overload, Diagnostic> {
        let previous = self
            .original(anchor)
            .and_then(|(old, anchor)| old.overloads.get(&anchor))
            .filter(|old| old.candidates == candidates && old.arguments == arguments);
        let selected = if let Some(old) = previous {
            self.facts.reuse.reused_overloads += 1;
            old.selected
        } else {
            self.facts.reuse.computed_overloads += 1;
            select()?
        };
        retain_unique(
            &mut self.facts.overloads,
            &mut self.duplicate_overloads,
            anchor,
            Decision {
                candidates,
                arguments,
                selected,
            },
        );
        Ok(selected)
    }

    fn original(&self, mut anchor: Anchor) -> Option<(&'a SemanticFacts<'g>, Anchor)> {
        let old = self.old?;
        if let Some(edit) = self.edit {
            let [start, end] = edit.range;
            if anchor.span[1] > start {
                let after = start + edit.replacement.len() as u32;
                if anchor.span[0] < after {
                    return None;
                }
                anchor.span = anchor.span.map(|offset| end + (offset - after));
            }
        }
        Some((old, anchor))
    }
}

fn retain_unique<T>(
    facts: &mut HashMap<Anchor, T>,
    duplicates: &mut HashSet<Anchor>,
    anchor: Anchor,
    value: T,
) {
    use std::collections::hash_map::Entry;
    match facts.entry(anchor) {
        Entry::Vacant(slot) if !duplicates.contains(&anchor) => {
            slot.insert(value);
        }
        Entry::Occupied(slot) => {
            slot.remove();
            duplicates.insert(anchor);
        }
        _ => {}
    }
}

fn matches_edit(before: &str, after: &str, edit: Option<&TextEdit>) -> bool {
    let Some(edit) = edit else {
        return before == after;
    };
    let [start, end] = edit.range.map(|offset| offset as usize);
    let Some(next_end) = start.checked_add(edit.replacement.len()) else {
        return false;
    };
    start <= end
        && before
            .get(..start)
            .zip(after.get(..start))
            .is_some_and(|(a, b)| a == b)
        && before
            .get(end..)
            .zip(after.get(next_end..))
            .is_some_and(|(a, b)| a == b)
        && after.get(start..next_end) == Some(edit.replacement.as_str())
}

/// Compile an editor revision. The cache is optional and is accepted only
/// for the same language and a verified source edit. Errors use current spans.
pub fn compile_editor_revision<'g>(
    language: &'g Language<'g>,
    tree: &SyntaxTree<'g>,
    limits: Limits,
    previous: Option<&SemanticFacts<'g>>,
    edit: Option<&TextEdit>,
) -> (RecoveredAnalysis<'g>, Option<SemanticFacts<'g>>) {
    if language.profile == Profile::SyntaxOnly {
        let parsed = crate::recovery::compile_editor_tree(language, tree, limits, None);
        return (parsed, None);
    }
    let mut revision = Revision::new(language, &tree.source, previous, edit);
    let checked = crate::recovery::compile_editor_tree(language, tree, limits, Some(&mut revision));
    let facts = checked.program.is_some().then_some(revision.facts);
    (checked, facts)
}
