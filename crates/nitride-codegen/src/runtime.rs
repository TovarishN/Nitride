//! Runtime languages: the tables `generate` emits, built in owned storage.
//!
//! The emitted Rust is read back as data, so a loaded language is the
//! generated static table value for value; no second lowering of prepared
//! JSON can drift from the first.
use nitride_core::natives::Natives;
use nitride_core::*;
use std::any::Any;

/// A language prepared at runtime. Its tables live in storage it owns and are
/// freed when it is dropped.
pub struct LoadedLanguage {
    // Declared first, so it is dropped before the storage it points into.
    language: Language<'static>,
    _storage: Vec<Box<dyn Any + Send + Sync>>,
}

impl LoadedLanguage {
    /// Validates and lowers prepared language JSON (as `generate` does).
    pub fn load(prepared_json: &str) -> Result<LoadedLanguage, String> {
        Self::load_in(prepared_json, &nitride_core::natives::Natives::NONE)
    }

    /// `load`, with the host functions of `natives`.
    pub fn load_in(prepared_json: &str, natives: &Natives) -> Result<LoadedLanguage, String> {
        let loaded = Self::read(
            &crate::generate_with(prepared_json, natives, false)?,
            natives,
        )?;
        nitride_core::validate_rule_checks(&loaded.language)?;
        Ok(loaded)
    }

    /// Reads back the language table in generated `source`.
    pub(crate) fn read(source: &str, natives: &Natives) -> Result<LoadedLanguage, String> {
        let start = source
            .find("Language {")
            .ok_or("generated language has no table")?;
        let value = Reader {
            text: source,
            at: start,
        }
        .value()?;
        let mut builder = Builder {
            natives: *natives,
            storage: Vec::new(),
        };
        let language = builder.language(&value)?;
        Ok(LoadedLanguage {
            language,
            _storage: builder.storage,
        })
    }

    /// The tables, borrowed for no longer than this value lives.
    pub fn language(&self) -> &Language<'_> {
        &self.language
    }
}

/// A value of the generated Rust subset: struct literals, calls, paths,
/// references, slices, tuples and scalar literals.
#[derive(Debug)]
enum Node {
    Struct(String, Vec<(String, Node)>),
    Call(String, Vec<Node>),
    Path(String),
    Ref(Box<Node>),
    Slice(Vec<Node>),
    Tuple(Vec<Node>),
    Str(String),
    Char(char),
    Int(u64),
    Bool(bool),
}

struct Reader<'a> {
    text: &'a str,
    /// A character boundary.
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }
    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!(
                "generated table: expected '{}' at {}",
                byte as char, self.at
            ))
        }
    }
    fn skip_spaces(&mut self) {
        while self.peek() == Some(b' ') {
            self.at += 1;
        }
    }
    /// An identifier, or a `::` path when `path` is set.
    fn word(&mut self, path: bool) -> String {
        let start = self.at;
        loop {
            match self.peek() {
                Some(b) if b.is_ascii_alphanumeric() || b == b'_' => self.at += 1,
                Some(b':') if path && self.text.as_bytes().get(self.at + 1) == Some(&b':') => {
                    self.at += 2
                }
                _ => break,
            }
        }
        self.text[start..self.at].to_owned()
    }
    fn list(&mut self, close: u8) -> Result<Vec<Node>, String> {
        let mut items = Vec::new();
        while self.peek() != Some(close) {
            items.push(self.value()?);
            if self.peek() == Some(b',') {
                self.at += 1;
            }
        }
        self.at += 1;
        Ok(items)
    }
    fn value(&mut self) -> Result<Node, String> {
        self.skip_spaces();
        match self.peek().ok_or("generated table: unexpected end")? {
            b'&' => {
                self.at += 1;
                if self.peek() == Some(b'[') {
                    self.at += 1;
                    Ok(Node::Slice(self.list(b']')?))
                } else {
                    Ok(Node::Ref(Box::new(self.value()?)))
                }
            }
            b'(' => {
                self.at += 1;
                Ok(Node::Tuple(self.list(b')')?))
            }
            b'"' => Ok(Node::Str(self.string()?)),
            b'\'' => {
                self.at += 1;
                let c = self.escaped(b'\'')?;
                self.expect(b'\'')?;
                Ok(Node::Char(c))
            }
            b'0'..=b'9' => {
                let digits = self.word(false);
                digits
                    .parse()
                    .map(Node::Int)
                    .map_err(|_| format!("generated table: bad number {digits}"))
            }
            _ => {
                let path = self.word(true);
                if path.is_empty() {
                    return Err(format!("generated table: unexpected input at {}", self.at));
                }
                self.skip_spaces();
                match (path.as_str(), self.peek()) {
                    ("true", _) => Ok(Node::Bool(true)),
                    ("false", _) => Ok(Node::Bool(false)),
                    (_, Some(b'(')) => {
                        self.at += 1;
                        Ok(Node::Call(path, self.list(b')')?))
                    }
                    (_, Some(b'{')) => {
                        self.at += 1;
                        let mut fields = Vec::new();
                        loop {
                            self.skip_spaces();
                            if self.peek() == Some(b'}') {
                                self.at += 1;
                                break;
                            }
                            let name = self.word(false);
                            self.expect(b':')?;
                            fields.push((name, self.value()?));
                            self.skip_spaces();
                            if self.peek() == Some(b',') {
                                self.at += 1;
                            }
                        }
                        Ok(Node::Struct(path, fields))
                    }
                    _ => Ok(Node::Path(path)),
                }
            }
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while self.peek() != Some(b'"') {
            out.push(self.escaped(b'"')?);
        }
        self.at += 1;
        Ok(out)
    }
    /// One character of a Rust `{:?}` string or char literal.
    fn escaped(&mut self, quote: u8) -> Result<char, String> {
        let mut chars = self.text[self.at..].chars();
        let c = chars
            .next()
            .ok_or("generated table: unterminated literal")?;
        if c as u32 == quote as u32 {
            return Err("generated table: empty literal".into());
        }
        if c != '\\' {
            self.at += c.len_utf8();
            return Ok(c);
        }
        let e = chars.next().ok_or("generated table: unterminated escape")?;
        self.at += 1 + e.len_utf8();
        Ok(match e {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '0' => '\0',
            '\\' | '"' | '\'' => e,
            'u' => {
                self.expect(b'{')?;
                let digits = self.word(false);
                self.expect(b'}')?;
                u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or("generated table: bad unicode escape")?
            }
            _ => return Err(format!("generated table: unknown escape \\{e}")),
        })
    }
}

struct Builder {
    natives: Natives,
    storage: Vec<Box<dyn Any + Send + Sync>>,
}

struct Fields<'n>(&'n [(String, Node)]);

impl<'n> Fields<'n> {
    fn get(&self, name: &str) -> Result<&'n Node, String> {
        self.0
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
            .ok_or_else(|| format!("generated table: missing field {name}"))
    }
}

fn fields(node: &Node) -> Result<Fields<'_>, String> {
    match node {
        Node::Struct(_, fields) => Ok(Fields(fields)),
        _ => Err(format!("generated table: expected struct, found {node:?}")),
    }
}

fn tail(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

fn int<T: TryFrom<u64>>(node: &Node) -> Result<T, String> {
    match node {
        Node::Int(n) => T::try_from(*n).map_err(|_| "generated table: number out of range".into()),
        _ => Err(format!("generated table: expected number, found {node:?}")),
    }
}

fn character(node: &Node) -> Result<char, String> {
    match node {
        Node::Char(c) => Ok(*c),
        other => Err(format!(
            "generated table: expected a character, found {other:?}"
        )),
    }
}
fn width_slot(node: &Node) -> Result<u8, String> {
    let slot: u8 = int(node)?;
    if (slot as usize) < nitride_core::WIDTH_SLOTS {
        Ok(slot)
    } else {
        Err(format!("generated table: bad width slot {slot}"))
    }
}
fn boolean(node: &Node) -> Result<bool, String> {
    match node {
        Node::Bool(b) => Ok(*b),
        _ => Err(format!("generated table: expected bool, found {node:?}")),
    }
}

fn items(node: &Node) -> Result<&[Node], String> {
    match node {
        Node::Slice(items) => Ok(items),
        _ => Err(format!("generated table: expected slice, found {node:?}")),
    }
}

impl Builder {
    /// Moves `value` into storage owned by the language being built.
    fn keep<T: ?Sized + Send + Sync + 'static>(&mut self, value: Box<T>) -> &'static T
    where
        Box<T>: Send + Sync,
    {
        // Store first; the reference is then taken through the stored box,
        // whose heap contents are never moved again.
        self.storage.push(Box::new(value));
        let pointer: *const T = self
            .storage
            .last()
            .and_then(|b| b.downcast_ref::<Box<T>>())
            .map(|inner| &**inner as *const T)
            .expect("the box just stored");
        // SAFETY: `pointer` addresses the heap contents of a `Box<T>` owned by
        // `storage`. That inner box is never moved, mutated or dropped until
        // the `LoadedLanguage` is dropped (growing `storage` moves only the
        // outer boxes). The `'static` lifetime never escapes:
        // `LoadedLanguage::language` shortens it to the borrow of `self`
        // (sound because `Language` is covariant), and `language` is dropped
        // before `storage`.
        unsafe { &*pointer }
    }
    fn str(&mut self, node: &Node) -> Result<&'static str, String> {
        match node {
            Node::Str(s) => Ok(self.keep(s.clone().into_boxed_str())),
            _ => Err(format!("generated table: expected string, found {node:?}")),
        }
    }
    fn slice<T: Send + Sync + 'static>(
        &mut self,
        node: &Node,
        mut each: impl FnMut(&mut Self, &Node) -> Result<T, String>,
    ) -> Result<&'static [T], String> {
        let built = items(node)?
            .iter()
            .map(|item| each(self, item))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self.keep(built.into_boxed_slice()))
    }
    fn strs(&mut self, node: &Node) -> Result<&'static [&'static str], String> {
        self.slice(node, Self::str)
    }
    fn u16s(&mut self, node: &Node) -> Result<&'static [u16], String> {
        self.slice(node, |_, n| int(n))
    }
    fn reference<T: Send + Sync + 'static>(
        &mut self,
        node: &Node,
        build: impl FnOnce(&mut Self, &Node) -> Result<T, String>,
    ) -> Result<&'static T, String> {
        let Node::Ref(inner) = node else {
            return Err(format!(
                "generated table: expected reference, found {node:?}"
            ));
        };
        let value = build(self, inner)?;
        Ok(self.keep(Box::new(value)))
    }

    fn language(&mut self, node: &Node) -> Result<Language<'static>, String> {
        let f = fields(node)?;
        Ok(Language {
            trivia: match f.get("trivia")? {
                Node::Path(p) if tail(p) == "Nitrogen" => TriviaPolicy::Nitrogen,
                Node::Path(p) if tail(p) == "Json" => TriviaPolicy::Json,
                Node::Call(p, args) if tail(p) == "Preprocessed" => {
                    let path = match args.as_slice() {
                        [Node::Ref(path)] => match &**path {
                            Node::Path(path) => path,
                            other => return Err(format!("generated table: bad trivia {other:?}")),
                        },
                        other => return Err(format!("generated table: bad trivia {other:?}")),
                    };
                    let preprocessor = self.natives.trivia.iter().find(|t| t.path == path);
                    TriviaPolicy::Preprocessed(
                        preprocessor.ok_or_else(|| {
                            format!("generated table: unknown preprocessor {path}")
                        })?,
                    )
                }
                other => return Err(format!("generated table: bad trivia policy {other:?}")),
            },
            profile: match f.get("profile")? {
                Node::Path(p) if tail(p) == "Typed" => Profile::Typed,
                Node::Path(p) if tail(p) == "SyntaxOnly" => Profile::SyntaxOnly,
                other => return Err(format!("generated table: bad profile {other:?}")),
            },
            rules: self.slice(f.get("rules")?, Self::rule)?,
            start: int(f.get("start")?)?,
            types: self.strs(f.get("types")?)?,
            operations: self.slice(f.get("operations")?, Self::signature)?,
            handlers: self.strs(f.get("handlers")?)?,
            checks: self.slice(f.get("checks")?, Self::check)?,
            helpers: self.slice(f.get("helpers")?, Self::helper)?,
            rule_checks: self.slice(f.get("rule_checks")?, Self::rule_check)?,
            patterns: self.slice(f.get("patterns")?, Self::named_pattern)?,
            source_hash: self.str(f.get("source_hash")?)?,
        })
    }
    fn signature(&mut self, node: &Node) -> Result<Signature<'static>, String> {
        let f = fields(node)?;
        Ok(Signature {
            id: self.str(f.get("id")?)?,
            inputs: self.strs(f.get("inputs")?)?,
            result: self.str(f.get("result")?)?,
        })
    }
    fn check(&mut self, node: &Node) -> Result<Check<'static>, String> {
        let f = fields(node)?;
        Ok(Check {
            rule: int(f.get("rule")?)?,
            field: self.str(f.get("field")?)?,
            predicate: match f.get("predicate")? {
                Node::Path(p) if tail(p) == "IsoDate" => Predicate::IsoDate,
                other => return Err(format!("generated table: bad predicate {other:?}")),
            },
            code: self.str(f.get("code")?)?,
            message: self.str(f.get("message")?)?,
        })
    }
    fn hole(&mut self, node: &Node) -> Result<Hole<'static>, String> {
        let f = fields(node)?;
        Ok(Hole {
            name: self.str(f.get("name")?)?,
            category: int(f.get("category")?)?,
            pattern: match f.get("pattern")? {
                Node::Path(p) if p == "None" => None,
                Node::Call(p, args) if p == "Some" && args.len() == 1 => Some(int(&args[0])?),
                other => return Err(format!("generated table: bad hole pattern {other:?}")),
            },
            descendant: match f.get("descendant")? {
                Node::Bool(b) => *b,
                other => return Err(format!("generated table: bad descendant {other:?}")),
            },
        })
    }
    fn named_pattern(&mut self, node: &Node) -> Result<NamedPattern<'static>, String> {
        let f = fields(node)?;
        Ok(NamedPattern {
            name: self.str(f.get("name")?)?,
            category: int(f.get("category")?)?,
            alternatives: self.slice(f.get("alternatives")?, Self::alternative)?,
        })
    }
    fn alternative(&mut self, node: &Node) -> Result<PatternAlternative<'static>, String> {
        let f = fields(node)?;
        Ok(PatternAlternative {
            captures: self.slice(f.get("captures")?, Self::hole)?,
            pattern: self.str(f.get("pattern")?)?,
        })
    }
    fn context(&mut self, node: &Node) -> Result<MatchContext<'static>, String> {
        let f = fields(node)?;
        Ok(MatchContext {
            parent_only: match f.get("parent_only")? {
                Node::Bool(b) => *b,
                other => return Err(format!("generated table: bad context kind {other:?}")),
            },
            category: int(f.get("category")?)?,
            captures: self.slice(f.get("captures")?, Self::hole)?,
            pattern: self.str(f.get("pattern")?)?,
        })
    }
    fn arm(&mut self, node: &Node) -> Result<Arm<'static>, String> {
        let f = fields(node)?;
        Ok(Arm {
            captures: self.slice(f.get("captures")?, Self::hole)?,
            pattern: self.str(f.get("pattern")?)?,
            result: self.str(f.get("result")?)?,
        })
    }
    fn helper(&mut self, node: &Node) -> Result<Helper<'static>, String> {
        let f = fields(node)?;
        Ok(Helper {
            name: self.str(f.get("name")?)?,
            parameters: self.slice(f.get("parameters")?, Self::hole)?,
            result: int(f.get("result")?)?,
            body: self.str(f.get("body")?)?,
            selector: match f.get("selector")? {
                Node::Path(p) if p == "None" => None,
                Node::Call(p, args) if p == "Some" && args.len() == 1 => Some(int(&args[0])?),
                other => return Err(format!("generated table: bad selector {other:?}")),
            },
            arms: self.slice(f.get("arms")?, Self::arm)?,
        })
    }
    fn rule_check(&mut self, node: &Node) -> Result<RuleCheck<'static>, String> {
        let f = fields(node)?;
        let test = match f.get("test")? {
            Node::Struct(p, _) if tail(p) == "Compare" => {
                let t = fields(f.get("test")?)?;
                RuleTest::Compare {
                    left: self.str(t.get("left")?)?,
                    right: self.str(t.get("right")?)?,
                    equal: match t.get("equal")? {
                        Node::Bool(b) => *b,
                        other => return Err(format!("generated table: bad equal {other:?}")),
                    },
                }
            }
            Node::Struct(p, _) if tail(p) == "Match" => {
                let t = fields(f.get("test")?)?;
                RuleTest::Match {
                    captures: self.slice(t.get("captures")?, Self::hole)?,
                    pattern: self.str(t.get("pattern")?)?,
                    context: match t.get("context")? {
                        Node::Path(p) if p == "None" => None,
                        Node::Call(p, args) if p == "Some" && args.len() == 1 => {
                            Some(self.context(&args[0])?)
                        }
                        other => {
                            return Err(format!("generated table: bad match context {other:?}"));
                        }
                    },
                }
            }
            other => return Err(format!("generated table: bad rule test {other:?}")),
        };
        Ok(RuleCheck {
            rule: int(f.get("rule")?)?,
            code: self.str(f.get("code")?)?,
            severity: match f.get("severity")? {
                Node::Path(p) if tail(p) == "Error" => Severity::Error,
                Node::Path(p) if tail(p) == "Warning" => Severity::Warning,
                other => return Err(format!("generated table: bad severity {other:?}")),
            },
            test,
            message: self.str(f.get("message")?)?,
            at: match f.get("at")? {
                Node::Path(p) if p == "None" => None,
                Node::Call(p, args) if p == "Some" && args.len() == 1 => Some(self.str(&args[0])?),
                other => return Err(format!("generated table: bad check target {other:?}")),
            },
        })
    }
    fn builtin(&mut self, node: &Node) -> Result<Builtin<'static>, String> {
        let f = fields(node)?;
        Ok(Builtin {
            kind: self.str(f.get("kind")?)?,
            name: self.str(f.get("name")?)?,
            candidates: self.u16s(f.get("candidates")?)?,
        })
    }
    fn builtin_value(&mut self, node: &Node) -> Result<BuiltinValue<'static>, String> {
        let f = fields(node)?;
        Ok(BuiltinValue {
            kind: self.str(f.get("kind")?)?,
            name: self.str(f.get("name")?)?,
            ty: self.str(f.get("ty")?)?,
            handler: self.str(f.get("handler")?)?,
        })
    }
    fn rule(&mut self, node: &Node) -> Result<Rule<'static>, String> {
        let f = fields(node)?;
        Ok(Rule {
            name: self.str(f.get("name")?)?,
            lexical: boolean(f.get("lexical")?)?,
            expr: self.expr(f.get("expr")?)?,
            except: self.strs(f.get("except")?)?,
            precedence: int(f.get("precedence")?)?,
            right_associative: boolean(f.get("right_associative")?)?,
            transparent: boolean(f.get("transparent")?)?,
            alias: boolean(f.get("alias")?)?,
            owner: match f.get("owner")? {
                Node::Path(p) if p == "None" => None,
                Node::Call(p, args) if p == "Some" && args.len() == 1 => Some(int(&args[0])?),
                other => return Err(format!("generated table: bad owner {other:?}")),
            },
            reads: int(f.get("reads")?)?,
            operand_arms: boolean(f.get("operand_arms")?)?,
            action: self.action(f.get("action")?)?,
        })
    }
    fn ranges(&mut self, node: &Node) -> Result<&'static [(char, char)], String> {
        self.slice(node, |_, pair| match pair {
            Node::Tuple(items) => match items.as_slice() {
                [Node::Char(a), Node::Char(b)] => Ok((*a, *b)),
                _ => Err("generated table: bad character range".into()),
            },
            _ => Err("generated table: bad character range".into()),
        })
    }
    fn expr(&mut self, node: &Node) -> Result<Expr<'static>, String> {
        Ok(match node {
            Node::Path(p) if tail(p) == "Any" => Expr::Any,
            Node::Call(p, args) => match (tail(p), args.as_slice()) {
                ("Literal", [s]) => Expr::Literal(self.str(s)?),
                ("Class", [r]) => Expr::Class(self.ranges(r)?),
                ("NotClass", [r]) => Expr::NotClass(self.ranges(r)?),
                ("Ref", [id]) => Expr::Ref(int(id)?),
                ("Context", [flag]) => Expr::Context(int(flag)?),
                ("Sequence", [items]) => Expr::Sequence(self.slice(items, Self::expr)?),
                ("Choice", [items]) => Expr::Choice(self.slice(items, Self::expr)?),
                ("Label", [label, inner]) => {
                    Expr::Label(self.str(label)?, self.reference(inner, Self::expr)?)
                }
                ("Lexical", [inner]) => Expr::Lexical(self.reference(inner, Self::expr)?),
                ("Spaced", [inner]) => Expr::Spaced(self.reference(inner, Self::expr)?),
                _ => return Err(format!("generated table: bad expression {p}")),
            },
            Node::Struct(p, _) => {
                let f = fields(node)?;
                match tail(p) {
                    "Predicate" => Expr::Predicate {
                        positive: boolean(f.get("positive")?)?,
                        inner: self.reference(f.get("inner")?, Self::expr)?,
                    },
                    "Scope" => Expr::Scope {
                        flag: int(f.get("flag")?)?,
                        value: boolean(f.get("value")?)?,
                        inner: self.reference(f.get("inner")?, Self::expr)?,
                    },
                    "Repeat" => Expr::Repeat {
                        inner: self.reference(f.get("inner")?, Self::expr)?,
                        min: int(f.get("min")?)?,
                        max: int(f.get("max")?)?,
                    },
                    "Pratt" => Expr::Pratt {
                        prefixes: self.u16s(f.get("prefixes")?)?,
                        infixes: self.u16s(f.get("infixes")?)?,
                        memoize: boolean(f.get("memoize")?)?,
                    },
                    "Capture" => Expr::Capture {
                        slot: width_slot(f.get("slot")?)?,
                        character: character(f.get("character")?)?,
                        minimum: int(f.get("minimum")?)?,
                    },
                    "Run" => Expr::Run {
                        slot: width_slot(f.get("slot")?)?,
                        character: character(f.get("character")?)?,
                        mode: match f.get("mode")? {
                            Node::Path(p) => nitride_core::RunMode::named(&tail(p).to_lowercase())
                                .ok_or_else(|| format!("generated table: bad run mode {p}"))?,
                            other => {
                                return Err(format!("generated table: bad run mode {other:?}"));
                            }
                        },
                    },
                    "Text" => Expr::Text {
                        rule: int(f.get("rule")?)?,
                        inner: self.reference(f.get("inner")?, Self::expr)?,
                    },
                    "Node" => Expr::Node {
                        rule: int(f.get("rule")?)?,
                        inner: self.reference(f.get("inner")?, Self::expr)?,
                    },
                    "Scan" => {
                        let boundary = self.str(f.get("boundary")?)?;
                        let scan = self.natives.scan(boundary).ok_or_else(|| {
                            format!("generated table: unknown scan finder {boundary}")
                        })?;
                        Expr::Scan {
                            boundary,
                            find: scan.find,
                        }
                    }
                    "Bounded" => {
                        let boundary = self.str(f.get("boundary")?)?;
                        let found = self.natives.boundary(boundary).ok_or_else(|| {
                            format!("generated table: unknown boundary {boundary}")
                        })?;
                        Expr::Bounded {
                            boundary,
                            find: found.find,
                            inner: self.reference(f.get("inner")?, Self::expr)?,
                        }
                    }
                    _ => return Err(format!("generated table: bad expression {p}")),
                }
            }
            other => return Err(format!("generated table: bad expression {other:?}")),
        })
    }
    fn action(&mut self, node: &Node) -> Result<Action<'static>, String> {
        if let Node::Path(p) = node {
            return match tail(p) {
                "None" => Ok(Action::None),
                _ => Err(format!("generated table: bad action {p}")),
            };
        }
        let Node::Struct(p, _) = node else {
            return Err(format!("generated table: bad action {node:?}"));
        };
        let f = fields(node)?;
        Ok(match tail(p) {
            "Literal" => Action::Literal {
                ty: self.str(f.get("ty")?)?,
                field: self.str(f.get("field")?)?,
            },
            "Reference" => Action::Reference {
                kinds: self.strs(f.get("kinds")?)?,
                field: self.str(f.get("field")?)?,
                values: self.slice(f.get("values")?, Self::builtin_value)?,
            },
            "Operation" => Action::Operation {
                id: int(f.get("id")?)?,
                fields: self.strs(f.get("fields")?)?,
                texts: self.slice(f.get("texts")?, |_, n| boolean(n))?,
            },
            "Overload" => Action::Overload {
                candidates: self.u16s(f.get("candidates")?)?,
                fields: self.strs(f.get("fields")?)?,
            },
            "Call" => Action::Call {
                kinds: self.strs(f.get("kinds")?)?,
                field: self.str(f.get("field")?)?,
                fields: self.strs(f.get("fields")?)?,
                builtins: self.slice(f.get("builtins")?, Self::builtin)?,
            },
            "Template" => Action::Template {
                kind: self.str(f.get("kind")?)?,
                field: self.str(f.get("field")?)?,
                body: self.str(f.get("body")?)?,
                parameters: self.str(f.get("parameters")?)?,
            },
            "Parameter" => Action::Parameter {
                kind: self.str(f.get("kind")?)?,
                field: self.str(f.get("field")?)?,
                annotation: self.str(f.get("annotation")?)?,
            },
            "Alias" => Action::Alias {
                kind: self.str(f.get("kind")?)?,
                field: self.str(f.get("field")?)?,
            },
            "Expand" => Action::Expand {
                kinds: self.strs(f.get("kinds")?)?,
                field: self.str(f.get("field")?)?,
                arguments: self.str(f.get("arguments")?)?,
            },
            "Declare" => Action::Declare {
                kind: self.str(f.get("kind")?)?,
                field: self.str(f.get("field")?)?,
                annotation: match f.get("annotation")? {
                    Node::Path(p) if p == "None" => None,
                    Node::Call(p, args) if p == "Some" && args.len() == 1 => {
                        Some(self.str(&args[0])?)
                    }
                    other => return Err(format!("generated table: bad annotation {other:?}")),
                },
                value: self.str(f.get("value")?)?,
            },
            "Show" => Action::Show {
                field: self.str(f.get("field")?)?,
            },
            "Rewrite" => Action::Rewrite {
                helper: int(f.get("helper")?)?,
                fields: self.strs(f.get("fields")?)?,
                name: self.str(f.get("name")?)?,
            },
            other => return Err(format!("generated table: bad action {other}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_the_literals_debug_formatting_writes() {
        let text = "é😀\n\\\"'\u{200b}\0 x";
        for c in text.chars() {
            let source = format!("{c:?}");
            let mut reader = Reader {
                text: &source,
                at: 0,
            };
            assert!(matches!(reader.value(), Ok(Node::Char(read)) if read == c));
            assert_eq!(reader.at, source.len());
        }
        let source = format!("{text:?}");
        let mut reader = Reader {
            text: &source,
            at: 0,
        };
        assert!(matches!(reader.value(), Ok(Node::Str(read)) if read == text));
        assert_eq!(reader.at, source.len());
        for broken in ["\"abc", "\"\\", "\"\\é\""] {
            let mut reader = Reader {
                text: broken,
                at: 0,
            };
            assert!(reader.value().is_err(), "{broken}");
        }
    }
}
