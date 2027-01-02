//! Typed views: a Rust type for each syntax rule, with a method for each field.
//!
//! [`shape`] works out what a rule's nodes hold; the rest writes Rust from it.
use crate::interfaces::{snake, tail};
use crate::{array, context, quoted, text};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

#[cfg(test)]
mod tests;

/// How many nodes an expression yields, and of which rules.
#[derive(Debug, Default, Clone, PartialEq)]
struct Nodes {
    min: u32,
    max: u32,
    rules: BTreeSet<usize>,
}
impl Nodes {
    fn one(rule: usize) -> Self {
        Self {
            min: 1,
            max: 1,
            rules: [rule].into(),
        }
    }
    /// These nodes, then `other`'s.
    fn then(&mut self, other: Self) {
        self.min = self.min.saturating_add(other.min);
        self.max = self.max.saturating_add(other.max);
        self.rules.extend(other.rules);
    }
    /// Either these nodes or `other`'s.
    fn or(&mut self, other: Self) {
        self.min = self.min.min(other.min);
        self.max = self.max.max(other.max);
        self.rules.extend(other.rules);
    }
}

/// The children an expression yields: those without a label, and each field's.
#[derive(Debug, Default, Clone)]
struct Shape {
    open: Nodes,
    /// In order of first use. A field that never holds a node is kept.
    fields: Vec<(String, Nodes)>,
}
impl Shape {
    fn field(&mut self, label: &str) -> &mut Nodes {
        let at = (self.fields.iter().position(|(name, _)| name == label)).unwrap_or_else(|| {
            self.fields.push((label.to_owned(), Nodes::default()));
            self.fields.len() - 1
        });
        &mut self.fields[at].1
    }
    fn then(&mut self, other: Self) {
        self.open.then(other.open);
        for (label, nodes) in other.fields {
            self.field(&label).then(nodes);
        }
    }
    fn or(&mut self, mut other: Self) {
        for (label, _) in &self.fields {
            other.field(label);
        }
        self.open.or(other.open);
        for (label, nodes) in other.fields {
            self.field(&label).or(nodes);
        }
    }
    fn all(self) -> Nodes {
        let mut all = self.open;
        for (_, nodes) in self.fields {
            all.then(nodes);
        }
        all
    }
}

fn shape(e: &Value, ids: &HashMap<&str, usize>) -> Result<Shape, String> {
    let rule = |name: &Value| -> Result<Shape, String> {
        let name = text(name)?;
        let id = ids
            .get(name)
            .ok_or_else(|| format!("unknown rule {name}"))?;
        Ok(Shape {
            open: Nodes::one(*id),
            fields: vec![],
        })
    };
    Ok(match text(&e["kind"])? {
        "literal" | "class" | "any" | "predicate" | "context" | "scan" | "capture" | "run" => {
            Shape::default()
        }
        "ref" => rule(&e["name"])?,
        "text" | "node" => rule(&e["rule"])?,
        "scope" | "lexical" | "spaced" | "bounded" => shape(&e["inner"], ids)?,
        "sequence" => {
            let mut all = Shape::default();
            for item in array(&e["items"])? {
                all.then(shape(item, ids)?);
            }
            all
        }
        "choice" => {
            let mut arms = array(&e["items"])?.iter();
            let mut all = match arms.next() {
                Some(arm) => shape(arm, ids)?,
                None => Shape::default(),
            };
            for arm in arms {
                all.or(shape(arm, ids)?);
            }
            all
        }
        "repeat" => {
            let bound = |key: &str| -> Result<u32, String> {
                let n = e[key]
                    .as_u64()
                    .ok_or_else(|| format!("invalid repeat {key}"))?;
                Ok(n.min(u32::MAX.into()) as u32)
            };
            let (min, max) = (bound("min")?, bound("max")?);
            let mut all = shape(&e["inner"], ids)?;
            for nodes in
                std::iter::once(&mut all.open).chain(all.fields.iter_mut().map(|f| &mut f.1))
            {
                nodes.min = nodes.min.saturating_mul(min);
                nodes.max = nodes.max.saturating_mul(max);
            }
            all
        }
        // The outer label replaces any inside.
        "label" => Shape {
            open: Nodes::default(),
            fields: vec![(
                text(&e["label"])?.to_owned(),
                shape(&e["inner"], ids)?.all(),
            )],
        },
        kind => return Err(format!("no typed view for a {kind} expression")),
    })
}

/// The rules of an expression that is only unlabeled references, one of which
/// is its one child.
fn references<'v>(e: &'v Value, out: &mut Vec<&'v str>) -> bool {
    match e["kind"].as_str() {
        Some("ref") => {
            out.extend(e["name"].as_str());
            true
        }
        Some("scope") => references(&e["inner"], out),
        Some("choice") => (e["items"].as_array())
            .is_some_and(|items| !items.is_empty() && items.iter().all(|e| references(e, out))),
        _ => false,
    }
}

const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];
/// The methods every view has.
const METHODS: &[&str] = &["id", "span", "text", "cast"];

fn usable(name: &str) -> bool {
    name != "_"
        && !KEYWORDS.contains(&name)
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}
fn method(field: &str) -> String {
    let mut name = snake(field);
    if KEYWORDS.contains(&name.as_str()) || METHODS.contains(&name.as_str()) {
        name.push('_');
    }
    name
}
/// The Rust module for a rule's grammar module.
fn module(rule: &str) -> String {
    let parts = rule
        .rsplit_once('.')
        .map_or("grammar", |(module, _)| module);
    let name = parts.split('.').map(snake).collect::<Vec<_>>().join("_");
    if KEYWORDS.contains(&name.as_str()) {
        name + "_"
    } else {
        name
    }
}

/// Names given out in one place, each with what took it.
#[derive(Default)]
struct Names(BTreeMap<String, String>);
impl Names {
    fn take(&mut self, name: &str, of: String) -> Result<(), String> {
        if !usable(name) {
            return Err(format!(
                "typed views cannot name {of}: {name:?} is not a Rust name"
            ));
        }
        if let Some(other) = self.0.get(name) {
            return Err(format!(
                "typed views give {other} and {of} the same name, {name}; rename one in the grammar"
            ));
        }
        self.0.insert(name.to_owned(), of);
        Ok(())
    }
}

struct Writer<'v> {
    rules: &'v [Value],
    ids: HashMap<&'v str, usize>,
    /// Each module's source and the type names in it.
    modules: BTreeMap<String, (String, Names)>,
}

/// Rust types for the syntax trees of prepared language JSON, as `generate`
/// takes it, to append to what `generate` returns: `tree::parse` and a type
/// for each syntax rule in `tree::<grammar module>`.
///
/// Fails when two names would be the same in Rust, or one is not a Rust name.
pub fn views(input: &str) -> Result<String, String> {
    let data: Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let data = context::specialize(&data)?.unwrap_or(data);
    let rules = array(&data["rules"])?;
    let mut ids = HashMap::new();
    for (i, rule) in rules.iter().enumerate() {
        ids.insert(text(&rule["name"])?, i);
    }
    let mut writer = Writer {
        rules,
        ids,
        modules: BTreeMap::new(),
    };
    // Two grammar modules can share a Rust name; their rules then share a module.
    for id in (0..rules.len()).filter(|id| rules[*id]["lexical"] != true) {
        writer.rule(id)?;
    }
    let start = text(&data["start"])?;
    if !writer.ids.contains_key(start) {
        return Err(format!("unknown rule {start}"));
    }
    let mut out = String::from(
        "\n/// Typed views of this language's syntax trees. Generated by nitride-codegen; do not edit.\n\
         #[allow(dead_code, unused_imports, non_camel_case_types, non_snake_case, clippy::all)]\npub mod tree {\n",
    );
    write!(
        out,
        r#"    /// A parsed source, which the views read.
    #[derive(Debug)]
    pub struct Tree(nitride_core::SyntaxTree<'static>);
    impl Tree {{
        /// The whole source.
        pub fn root(&self) -> {root}<'_> {{
            {root}::cast(self, self.0.root).expect("a tree starts with its start rule")
        }}
        /// The same tree, untyped. A view's `id()` is its node's number here.
        pub fn syntax(&self) -> &nitride_core::SyntaxTree<'static> {{
            &self.0
        }}
    }}
    /// Parses `source` for reading through views. Alias nodes are kept whatever
    /// `options` says, and an ambiguous parse is an error.
    pub fn parse(
        source: &::core::primitive::str,
        limits: nitride_core::Limits,
        mut options: nitride_core::ParseOptions,
    ) -> ::core::result::Result<Tree, ::std::vec::Vec<nitride_core::Diagnostic>> {{
        options.alias_nodes = true;
        let tree = nitride_core::parse_with_options(&super::LANGUAGE, source, limits, options)
            .map_err(|error| ::std::vec![error])?;
        let ambiguities = tree.ambiguity_diagnostics();
        if ambiguities.is_empty() {{
            ::core::result::Result::Ok(Tree(tree))
        }} else {{
            ::core::result::Result::Err(ambiguities)
        }}
    }}
"#,
        root = format_args!("{}::{}", module(start), tail(start)),
    )
    .unwrap();
    for (name, (body, _)) in writer.modules {
        write!(
            out,
            "    pub mod {name} {{\n        use nitride_core::view as __view;\n{body}    }}\n"
        )
        .unwrap();
    }
    out.push_str("}\n");
    Ok(out)
}

impl Writer<'_> {
    fn name(&self, id: usize) -> &str {
        self.rules[id]["name"].as_str().unwrap_or_default()
    }
    fn lexical(&self, id: usize) -> bool {
        self.rules[id]["lexical"] == true
    }
    /// The type a node of rule `id` has in a view.
    fn ty(&self, id: usize) -> String {
        if self.lexical(id) {
            "__view::Token".into()
        } else {
            let name = self.name(id);
            format!("super::{}::{}", module(name), tail(name))
        }
    }
    /// The function that makes a node of rule `id` its type, or `None`.
    fn make(&self, id: usize) -> String {
        if self.lexical(id) {
            format!("|n| (n.rule() == {id}).then(|| __view::Token::new(n))")
        } else {
            format!("{}::__make", self.ty(id))
        }
    }
    fn open(&mut self, rule: &str, name: &str, of: String) -> Result<&mut String, String> {
        let (body, names) = self.modules.entry(module(rule)).or_default();
        names.take(name, of)?;
        Ok(body)
    }

    fn rule(&mut self, id: usize) -> Result<(), String> {
        let rules = self.rules;
        let name = text(&rules[id]["name"])?;
        let ty = tail(name);
        let e = &rules[id]["expr"];
        let of = format!("rule {name}");
        let doc = format!("`{name}`.");
        if e["kind"] == "pratt" {
            // An alternative is a node of its own rule, or of what it stands for.
            let mut holds = BTreeSet::new();
            for list in ["prefixes", "infixes"] {
                for alternative in array(&e[list])? {
                    let alternative = self.ids[text(alternative)?];
                    let rule = &rules[alternative];
                    if rule["transparent"] != true {
                        holds.insert(alternative);
                        continue;
                    }
                    let nodes = shape(&rule["expr"], &self.ids)?.all();
                    if nodes.min == 0 {
                        holds.insert(alternative);
                    }
                    holds.extend(nodes.rules);
                }
            }
            return self.choice(name, ty, of, &doc, &holds, None);
        }
        let mut targets = Vec::new();
        if references(e, &mut targets) {
            let holds = targets.iter().map(|t| self.ids[t]).collect();
            return self.choice(name, ty, of, &doc, &holds, Some(id));
        }
        let shape = shape(e, &self.ids)?;
        let mut methods = Names::default();
        let mut body = String::new();
        let mut notes = String::new();
        let mut unions = Vec::new();
        for (field, nodes) in &shape.fields {
            if nodes.max == 0 {
                write!(
                    notes,
                    "        ///\n        /// `{field}` holds only words, which leave nothing in the tree. To read it,\n        /// give the words a rule of their own.\n"
                )
                .unwrap();
                continue;
            }
            let method = method(field);
            methods.take(&method, format!("field {name}.{field}"))?;
            let (value, make) = match nodes.rules.first() {
                Some(only) if nodes.rules.len() == 1 => (self.ty(*only), self.make(*only)),
                _ => {
                    let union = format!("{ty}{field}");
                    unions.push((union.clone(), field, nodes));
                    (union.clone(), format!("{union}::__make"))
                }
            };
            let fields = format!("self.0.fields({}, {make})", quoted(field));
            let value = format!("{value}<'t>");
            let (returns, read) = match (nodes.min, nodes.max) {
                (1, 1) => (
                    value,
                    format!("{fields}.next().expect(\"a required field\")"),
                ),
                (0, 1) => (
                    format!("::core::option::Option<{value}>"),
                    format!("{fields}.next()"),
                ),
                _ => (format!("__view::Fields<'t, {value}>"), fields),
            };
            write!(
                body,
                "            pub fn {method}(self) -> {returns} {{\n                {read}\n            }}\n"
            )
            .unwrap();
        }
        if shape.open.max > 0 {
            let rules: Vec<_> = (shape.open.rules.iter())
                .map(|id| format!("`{}`", self.name(*id)))
                .collect();
            write!(
                notes,
                "        ///\n        /// It also has children without a label, which no method reads: {}.\n        /// Label them in the grammar to read them here.\n",
                rules.join(", ")
            )
            .unwrap();
        }
        let out = self.open(name, ty, of)?;
        write!(
            out,
            r#"        /// {doc}
{notes}        #[derive(Clone, Copy)]
        pub struct {ty}<'t>(__view::Node<'t>);
        impl<'t> {ty}<'t> {{
{METHODS_DOC}            pub fn cast(tree: &'t super::Tree, id: ::core::primitive::u32) -> ::core::option::Option<Self> {{
                Self::__make(__view::Node::new(&tree.0, id)?)
            }}
            pub(super) fn __make(node: __view::Node<'t>) -> ::core::option::Option<Self> {{
                (node.rule() == {id}).then_some(Self(node))
            }}
            /// The node's number in the tree.
            pub fn id(self) -> ::core::primitive::u32 {{
                self.0.id()
            }}
            /// Byte offsets in the source.
            pub fn span(self) -> [::core::primitive::u32; 2] {{
                self.0.span()
            }}
            pub fn text(self) -> &'t ::core::primitive::str {{
                self.0.text()
            }}
{body}        }}
        impl ::core::fmt::Debug for {ty}<'_> {{
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {{
                ::core::fmt::Debug::fmt(&self.0, f)
            }}
        }}
"#
        )
        .unwrap();
        for (union, field, nodes) in unions {
            self.choice(
                name,
                &union,
                format!("field {name}.{field}"),
                &format!("What `{name}`'s `{field}` holds."),
                &nodes.rules,
                None,
            )?;
        }
        Ok(())
    }

    /// An enum `ty`, beside `rule`, with a variant for each rule in `holds`.
    /// With `wrapper`, the value is the one child of that rule's node.
    fn choice(
        &mut self,
        rule: &str,
        ty: &str,
        of: String,
        doc: &str,
        holds: &BTreeSet<usize>,
        wrapper: Option<usize>,
    ) -> Result<(), String> {
        let mut variants = Names::default();
        let mut list = String::new();
        let (mut made, mut cast) = (String::new(), String::new());
        let (mut ids, mut spans, mut texts) = (String::new(), String::new(), String::new());
        for id in holds {
            let name = self.name(*id);
            let variant = tail(name);
            variants.take(variant, format!("{name} in {of}"))?;
            writeln!(list, "            {variant}({}<'t>),", self.ty(*id)).unwrap();
            let make = if self.lexical(*id) {
                format!("(node.rule() == {id}).then(|| __view::Token::new(node))")
            } else {
                format!("{}(node)", self.make(*id))
            };
            write!(made, "                if let ::core::option::Option::Some(v) = {make} {{\n                    return ::core::option::Option::Some(Self::{variant}(v));\n                }}\n").unwrap();
            if !self.lexical(*id) {
                write!(cast, "                if let ::core::option::Option::Some(v) = {}::cast(tree, id) {{\n                    return ::core::option::Option::Some(Self::{variant}(v));\n                }}\n", self.ty(*id)).unwrap();
            }
            for (out, call) in [(&mut ids, "id"), (&mut spans, "span"), (&mut texts, "text")] {
                writeln!(out, "                    Self::{variant}(v) => v.{call}(),").unwrap();
            }
        }
        // An outer node first: a rule listed beside another wrapper of it must
        // be found as the one that was parsed.
        let (enter, direct) = match wrapper {
            Some(id) => (
                format!(
                    "                if node.rule() != {id} {{\n                    return ::core::option::Option::None;\n                }}\n                Self::__inner(node.first()?)\n"
                ),
                "                if let ::core::option::Option::Some(v) = Self::__inner(node) {\n                    return ::core::option::Option::Some(v);\n                }\n",
            ),
            None => ("                Self::__inner(node)\n".into(), ""),
        };
        let out = self.open(rule, ty, of)?;
        write!(
            out,
            r#"        /// {doc}
        #[derive(Clone, Copy, Debug)]
        pub enum {ty}<'t> {{
{list}        }}
        impl<'t> {ty}<'t> {{
{METHODS_DOC}            pub fn cast(tree: &'t super::Tree, id: ::core::primitive::u32) -> ::core::option::Option<Self> {{
                let node = __view::Node::new(&tree.0, id)?;
                if let ::core::option::Option::Some(v) = Self::__make(node) {{
                    return ::core::option::Option::Some(v);
                }}
{direct}{cast}                ::core::option::Option::None
            }}
            pub(super) fn __make(node: __view::Node<'t>) -> ::core::option::Option<Self> {{
{enter}            }}
            fn __inner(node: __view::Node<'t>) -> ::core::option::Option<Self> {{
{made}                ::core::option::Option::None
            }}
            /// The number in the tree of the node this holds.
            pub fn id(self) -> ::core::primitive::u32 {{
                match self {{
{ids}                }}
            }}
            /// Byte offsets in the source.
            pub fn span(self) -> [::core::primitive::u32; 2] {{
                match self {{
{spans}                }}
            }}
            pub fn text(self) -> &'t ::core::primitive::str {{
                match self {{
{texts}                }}
            }}
        }}
"#
        )
        .unwrap();
        Ok(())
    }
}
const METHODS_DOC: &str =
    "            /// The view of node `id`, or `None` when the node is something else.\n";
