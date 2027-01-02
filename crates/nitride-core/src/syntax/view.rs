//! What generated typed syntax views share. A view is a node of a tree parsed
//! with [`ParseOptions::alias_nodes`](crate::ParseOptions), known to be of its
//! rule; `nitride_codegen::views` writes one type for each syntax rule.
use crate::{Edge, SyntaxTree};
use std::fmt;

/// A node of a tree: what every view wraps.
#[derive(Clone, Copy)]
pub struct Node<'t> {
    tree: &'t SyntaxTree<'static>,
    id: u32,
}
impl<'t> Node<'t> {
    /// The node `id` of `tree`, if there is one.
    pub fn new(tree: &'t SyntaxTree<'static>, id: u32) -> Option<Self> {
        tree.node(id).map(|_| Self { tree, id })
    }
    pub fn id(self) -> u32 {
        self.id
    }
    pub fn rule(self) -> u16 {
        self.tree.nodes[self.id as usize].rule
    }
    pub fn span(self) -> [u32; 2] {
        self.tree.nodes[self.id as usize].span
    }
    pub fn text(self) -> &'t str {
        let [start, end] = self.span();
        &self.tree.source[start as usize..end as usize]
    }
    /// The first child, labeled or not.
    pub fn first(self) -> Option<Self> {
        let edge = self.tree.children(self.id).first()?;
        Some(Self {
            tree: self.tree,
            id: edge.node,
        })
    }
    /// The children under `label`, each made a `T`.
    pub fn fields<T>(self, label: &'static str, make: fn(Node<'t>) -> Option<T>) -> Fields<'t, T> {
        Fields {
            tree: self.tree,
            edges: self.tree.children(self.id).iter(),
            label,
            make,
        }
    }
}
impl fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [start, end] = self.span();
        let name = self.tree.language.rules[self.rule() as usize].name;
        write!(f, "{name} [{start}..{end}]")
    }
}

/// A token: source text with no syntax inside.
#[derive(Clone, Copy)]
pub struct Token<'t>(Node<'t>);
impl<'t> Token<'t> {
    /// `node` as a token. Generated code checks its rule first.
    #[doc(hidden)]
    pub fn new(node: Node<'t>) -> Self {
        Self(node)
    }
    /// The node's number in the tree.
    pub fn id(self) -> u32 {
        self.0.id()
    }
    /// Byte offsets in the source.
    pub fn span(self) -> [u32; 2] {
        self.0.span()
    }
    pub fn text(self) -> &'t str {
        self.0.text()
    }
}
impl fmt::Debug for Token<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The values of a field that can have several, in source order.
pub struct Fields<'t, T> {
    tree: &'t SyntaxTree<'static>,
    edges: std::slice::Iter<'t, Edge>,
    label: &'static str,
    make: fn(Node<'t>) -> Option<T>,
}
impl<T> Clone for Fields<'_, T> {
    fn clone(&self) -> Self {
        Self {
            edges: self.edges.clone(),
            ..*self
        }
    }
}
impl<T> Iterator for Fields<'_, T> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        let edge = (self.edges).find(|edge| self.tree.label(edge) == self.label)?;
        let node = Node {
            tree: self.tree,
            id: edge.node,
        };
        Some((self.make)(node).unwrap_or_else(|| panic!("unexpected {node:?} in {}", self.label)))
    }
}
impl<T: fmt::Debug> fmt::Debug for Fields<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.clone()).finish()
    }
}
