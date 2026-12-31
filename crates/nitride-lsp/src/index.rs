//! A document's symbols: definitions, the uses that resolve to them,
//! built-ins and expression types.
use crate::analysis::DeclaredName;
use nitride_core::{Action, Language, Program, SyntaxTree};
use nitride_prepare::Prepared;

#[derive(Clone, Debug, Default)]
pub struct SymbolIndex {
    pub definitions: Vec<Definition>,
    pub references: Vec<Use>,
    pub builtins: Vec<BuiltinUse>,
    /// Literals of nodes whose rule lowers to catalog operations.
    pub operations: Vec<OperationUse>,
    /// Typed expression spans, from the engine's HIR.
    pub types: Vec<([u32; 2], String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub name: String,
    pub kind: String,
    pub name_span: [u32; 2],
    pub node_span: [u32; 2],
    pub ty: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Use {
    pub span: [u32; 2],
    /// An index into `definitions`.
    pub target: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltinUse {
    pub span: [u32; 2],
    pub kind: String,
    pub name: String,
}

/// A literal (`addtime`, `+`, `fortnights`) of a node whose rule lowers to a
/// catalog operation or an overload's candidates, or rewrites to a template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationUse {
    pub span: [u32; 2],
    /// Catalog ids, as `Module.Name`; for a rewrite, its grammar function
    /// (an inline template's may be synthetic), then the rule alternative.
    pub ids: Vec<String>,
    pub rewrite: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Definition(usize),
    Builtin(usize),
}

fn contains(span: [u32; 2], offset: u32) -> bool {
    span[0] <= offset && offset <= span[1]
}

impl SymbolIndex {
    /// The symbol whose name is at `offset` (its end included).
    pub fn at(&self, offset: u32) -> Option<Target> {
        if let Some(i) = self
            .definitions
            .iter()
            .position(|d| contains(d.name_span, offset))
        {
            return Some(Target::Definition(i));
        }
        if let Some(u) = self.references.iter().find(|u| contains(u.span, offset)) {
            return Some(Target::Definition(u.target));
        }
        self.builtins
            .iter()
            .position(|b| contains(b.span, offset))
            .map(Target::Builtin)
    }

    /// The operation literal at `offset` (its end included).
    pub fn operation_at(&self, offset: u32) -> Option<&OperationUse> {
        self.operations.iter().find(|o| contains(o.span, offset))
    }

    /// Records the literals of every node whose rule lowers to catalog
    /// operations or rewrites to a template: the node's text outside its children, in runs of visible
    /// characters other than brackets and separators.
    pub fn with_operations(mut self, tree: &SyntaxTree<'_>, language: &Language<'_>) -> Self {
        for (id, node) in tree.nodes.iter().enumerate() {
            let rule = |r: u16| language.rules.get(r as usize).map(|r| &r.action);
            let action = rule(node.rule);
            let operations = |ids: &[u16]| -> Vec<String> {
                ids.iter()
                    .filter_map(|&i| language.operations.get(i as usize).map(|o| o.id.to_owned()))
                    .collect()
            };
            let (ids, rewrite) = match action {
                Some(Action::Operation { id, .. }) => (operations(&[*id]), false),
                Some(Action::Overload { candidates, .. }) => (operations(candidates), false),
                Some(Action::Rewrite { helper, .. }) => {
                    let rule = language.rules.get(node.rule as usize);
                    let ids = language
                        .helpers
                        .get(*helper as usize)
                        .map(|h| h.name)
                        .into_iter()
                        .chain(rule.map(|r| r.name))
                        .map(str::to_owned)
                        .collect();
                    (ids, true)
                }
                _ => continue,
            };
            if ids.is_empty() {
                continue;
            }
            let mut children: Vec<[u32; 2]> = tree
                .children(id as u32)
                .iter()
                .filter_map(|e| tree.nodes.get(e.node as usize).map(|n| n.span))
                .collect();
            children.sort_by_key(|s| s[0]);
            let mut at = node.span[0];
            let mut gaps = Vec::new();
            for child in children.iter().chain([&[node.span[1], node.span[1]]]) {
                if child[0] > at {
                    gaps.push([at, child[0]]);
                }
                at = at.max(child[1]);
            }
            let text = tree.source.as_bytes();
            for [start, end] in gaps {
                let mut run: Option<u32> = None;
                for i in start..=end {
                    let literal = i < end
                        && text
                            .get(i as usize)
                            .is_some_and(|b| !b.is_ascii_whitespace() && !b"()[]{},;".contains(b));
                    match (literal, run) {
                        (true, None) => run = Some(i),
                        (false, Some(from)) => {
                            self.operations.push(OperationUse {
                                span: [from, i],
                                ids: ids.clone(),
                                rewrite,
                            });
                            run = None;
                        }
                        _ => {}
                    }
                }
            }
        }
        self.operations.sort_by_key(|o| o.span[0]);
        self
    }

    /// A definition's name and every use of it, in text order; true marks
    /// the declaration.
    pub fn occurrences(&self, definition: usize) -> Vec<([u32; 2], bool)> {
        let mut found = vec![(self.definitions[definition].name_span, true)];
        found.extend(
            self.references
                .iter()
                .filter(|u| u.target == definition)
                .map(|u| (u.span, false)),
        );
        found.sort_by_key(|(span, _)| span[0]);
        found
    }

    /// From the engine: its bindings resolve each use to the start of the
    /// declared name, and its HIR carries types.
    pub fn typed(declared: &[DeclaredName], program: &Program<'_>) -> Self {
        let mut index = Self::definitions(declared);
        let mut statements = std::collections::HashMap::new();
        for statement in &program.statements {
            if let Some(symbol) = statement.symbol {
                statements.entry(symbol).or_insert(statement.value);
            }
        }
        let mut definitions = std::collections::HashMap::new();
        for (i, definition) in index.definitions.iter_mut().enumerate() {
            definitions.entry(definition.name_span[0]).or_insert(i);
            definition.ty = statements
                .get(&definition.name_span[0])
                .and_then(|&node| program.nodes.get(node as usize))
                .map(|n| n.ty.to_owned());
        }
        for binding in &program.bindings {
            if let Some(&target) = definitions.get(&binding.symbol) {
                index.references.push(Use {
                    span: binding.span,
                    target,
                });
            }
        }
        index.builtins = program
            .builtin_bindings
            .iter()
            .map(|b| BuiltinUse {
                span: b.span,
                kind: b.kind.to_owned(),
                name: b.name.to_owned(),
            })
            .collect();
        index.types = program
            .nodes
            .iter()
            .filter(|n| n.ty != nitride_core::ERROR_TYPE && n.span[0] < n.span[1])
            .map(|n| (n.span, n.ty.to_owned()))
            .collect();
        index.references.sort_by_key(|u| u.span[0]);
        index
    }

    /// By spelling, from the grammar's `references` clauses: a use names the
    /// nearest earlier definition of a matching kind, else the first later one.
    /// A syntax-only alias rule (`Ref = Name:Identifier`) leaves no node, so its
    /// uses are the remaining tokens of the rule it stands for.
    pub fn by_name(
        declared: &[DeclaredName],
        prepared: &Prepared,
        tree: &SyntaxTree<'_>,
        language: &Language<'_>,
    ) -> Self {
        let mut index = Self::definitions(declared);
        // Each name span once: a clause on a real node wins over the alias
        // approximation; claims of the same standing pool their kinds.
        let mut uses: std::collections::BTreeMap<[u32; 2], (&str, Vec<String>, bool)> =
            Default::default();
        let mut claim = |span: [u32; 2], text, kinds: &[String], alias: bool| {
            let entry = uses.entry(span).or_insert((text, vec![], alias));
            if entry.2 && !alias {
                *entry = (text, vec![], false);
            }
            if entry.2 == alias {
                entry.1.extend(kinds.iter().cloned());
            }
        };
        for clause in &prepared.references {
            let Some(rule) = language.rules.iter().position(|r| r.name == clause.rule) else {
                continue;
            };
            if language.rules[rule].alias {
                let Some(token) = alias_target(prepared, &clause.rule, &clause.field) else {
                    continue;
                };
                for node in tree
                    .nodes
                    .iter()
                    .filter(|n| language.rules[n.rule as usize].name == token)
                {
                    if let Some(text) = tree
                        .source
                        .get(node.span[0] as usize..node.span[1] as usize)
                    {
                        claim(node.span, text, &clause.kinds, true);
                    }
                }
                continue;
            }
            for (id, _) in tree
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.rule as usize == rule)
            {
                let Some(field) = tree.field(id as u32, &clause.field) else {
                    continue;
                };
                if let Some(text) = tree.text(field) {
                    claim(tree.nodes[field as usize].span, text, &clause.kinds, false);
                }
            }
        }
        // A declared name is never a use, whatever its kind.
        let declared_at: std::collections::HashSet<[u32; 2]> =
            index.definitions.iter().map(|d| d.name_span).collect();
        let uses: Vec<_> = uses
            .into_iter()
            .filter(|(span, _)| !declared_at.contains(span))
            .map(|(span, (text, kinds, _))| (span, text, kinds))
            .collect();
        for (span, text, kinds) in uses {
            let candidates = index
                .definitions
                .iter()
                .enumerate()
                .filter(|(_, d)| d.name == text && kinds.contains(&d.kind));
            let target = candidates
                .clone()
                .rfind(|(_, d)| d.name_span[0] < span[0])
                .or_else(|| candidates.clone().next())
                .map(|(i, _)| i);
            if let Some(target) = target {
                index.references.push(Use { span, target });
            }
        }
        index
    }

    fn definitions(declared: &[DeclaredName]) -> Self {
        Self {
            definitions: declared
                .iter()
                .map(|d| Definition {
                    name: d.name.clone(),
                    kind: d.kind.clone(),
                    name_span: d.name_span,
                    node_span: d.node_span,
                    ty: None,
                })
                .collect(),
            ..Self::default()
        }
    }
}

/// The rule an alias rule's labelled field refers to, from the prepared JSON.
fn alias_target(prepared: &Prepared, rule: &str, field: &str) -> Option<String> {
    let rules = prepared.data["rules"].as_array()?;
    let expr = &rules.iter().find(|r| r["name"] == rule)?["expr"];
    fn find(e: &serde_json::Value, field: &str) -> Option<String> {
        if e["kind"] == "label" && e["label"] == field && e["inner"]["kind"] == "ref" {
            return e["inner"]["name"].as_str().map(str::to_owned);
        }
        e["items"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(e.get("inner"))
            .find_map(|c| find(c, field))
    }
    find(expr, field)
}
