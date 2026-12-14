/// Whitespace and comment behavior between tokens. Token bodies are unaffected.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriviaPolicy {
    #[default]
    Nitrogen,
    Json,
    /// Nitrogen's trivia, plus C# preprocessing directives and the sections
    /// they make inactive, as the C# language version (major) preprocesses
    /// them. See [`crate::preprocess`].
    CSharp(u8),
}
/// The `csharpN` policy names, indexed by version.
const CSHARP_NAMES: [&str; 16] = [
    "", "csharp1", "csharp2", "csharp3", "csharp4", "csharp5", "csharp6", "csharp7", "csharp8",
    "csharp9", "csharp10", "csharp11", "csharp12", "csharp13", "csharp14", "csharp15",
];
impl TriviaPolicy {
    #[inline]
    pub fn whitespace(self, c: char) -> bool {
        match self {
            Self::Nitrogen | Self::CSharp(_) => c.is_whitespace(),
            Self::Json => matches!(c, ' ' | '\t' | '\r' | '\n'),
        }
    }
    #[inline]
    pub fn comments(self) -> bool {
        self != Self::Json
    }
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "nitrogen" => Some(Self::Nitrogen),
            "json" => Some(Self::Json),
            _ => CSHARP_NAMES
                .iter()
                .skip(1)
                .position(|n| *n == name)
                .map(|i| Self::CSharp(i as u8 + 1)),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Nitrogen => "nitrogen",
            Self::Json => "json",
            Self::CSharp(major) => CSHARP_NAMES
                .get(major as usize)
                .copied()
                .filter(|n| !n.is_empty())
                .unwrap_or("csharp15"),
        }
    }
    /// Every policy name, for messages.
    pub const NAMES: &'static str = "nitrogen, json or csharp1-csharp15";
}

#[derive(Debug)]
pub enum Expr<'g> {
    Literal(&'g str),
    Class(&'g [(char, char)]),
    NotClass(&'g [(char, char)]),
    Any,
    Predicate {
        positive: bool,
        inner: &'g Expr<'g>,
    },
    Ref(u16),
    Sequence(&'g [Expr<'g>]),
    Choice(&'g [Expr<'g>]),
    Label(&'g str, &'g Expr<'g>),
    Repeat {
        inner: &'g Expr<'g>,
        min: u32,
        max: u32,
    },
    /// `context(Flag)`: succeeds without consuming input when the parse
    /// context flag with this bit index is set.
    Context(u8),
    /// `scan(B)`: succeeds without consuming input where scan finder `find`
    /// (registered as `boundary`) reports an end from the cursor. Everything
    /// it reads counts as read by the enclosing rule.
    Scan {
        boundary: &'g str,
        find: crate::boundary::ScanFinder,
    },
    /// `with(Flag = value) inner`: parses `inner` with one flag replaced.
    Scope {
        flag: u8,
        value: bool,
        inner: &'g Expr<'g>,
    },
    Pratt {
        prefixes: &'g [u16],
        infixes: &'g [u16],
        /// Alternatives can begin alike, so results are memoized by position.
        memoize: bool,
    },
    /// A `lexical { … }` rule body: `inner` matches exactly at the cursor
    /// (trivia only where `Spaced` asks for it) with its own run widths, all
    /// unset on entry. Ordinary rules it calls parse as usual.
    Lexical(&'g Expr<'g>),
    /// `capture(width, 'c', minimum)`: the maximal run of `character` at the
    /// cursor, at least `minimum` long; its length binds width `slot`.
    Capture {
        slot: u8,
        character: char,
        minimum: u32,
    },
    /// `run('c', mode, width)`: a run of `character` compared, by `mode`, with
    /// the length bound to width `slot`.
    Run {
        slot: u8,
        character: char,
        mode: RunMode,
    },
    /// `text(E)`: one leaf of lexical rule `rule` over what `inner` matches;
    /// `inner` must consume input.
    Text {
        rule: u16,
        inner: &'g Expr<'g>,
    },
    /// A use of an `inline syntax` declaration: a node of rule `rule` over the
    /// children `inner` matches in place, without a memo boundary.
    Node {
        rule: u16,
        inner: &'g Expr<'g>,
    },
    /// `spaced(E)`: ordinary trivia once, then `inner` exactly.
    Spaced(&'g Expr<'g>),
    /// `bounded(B) { … }`: `inner`, ordinary syntax, over the input up to the
    /// end the named boundary finder reports, which `inner` must reach (see
    /// [`crate::boundary`]).
    Bounded {
        boundary: &'g str,
        inner: &'g Expr<'g>,
    },
}

/// The most widths one lexical block captures.
pub const WIDTH_SLOTS: usize = 4;

/// How `run` compares a run of `length` characters with a captured `width`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunMode {
    /// The run is exactly `width` long; it is consumed.
    Exact,
    /// A nonempty run shorter than `width`; it is consumed.
    Shorter,
    /// Longer than `width` and shorter than twice it: the leading excess is
    /// consumed, leaving `width` characters.
    Excess,
    /// At least `width` and shorter than twice it: the leading `width`
    /// characters are consumed, leaving any excess.
    Prefix,
}
impl RunMode {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "exact" => Self::Exact,
            "shorter" => Self::Shorter,
            "excess" => Self::Excess,
            "prefix" => Self::Prefix,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Shorter => "shorter",
            Self::Excess => "excess",
            Self::Prefix => "prefix",
        }
    }
    /// How many characters of a run of `length` this mode consumes against
    /// `width`, or `None` when the run does not qualify.
    pub fn consumed(self, length: u32, width: u32) -> Option<u32> {
        let ok = match self {
            Self::Exact => length == width,
            Self::Shorter => length != 0 && length < width,
            Self::Excess => length > width && length - width < width,
            Self::Prefix => length >= width && length - width < width,
        };
        ok.then(|| match self {
            Self::Excess => length - width,
            Self::Prefix => width,
            _ => length,
        })
    }
}

/// The number of consecutive `character`s in `text` from byte `at`.
pub fn run_length(text: &str, at: usize, character: char) -> u32 {
    text.get(at..).map_or(0, |rest| {
        rest.chars().take_while(|&c| c == character).count() as u32
    })
}

#[derive(Debug)]
pub enum Action<'g> {
    None,
    Literal {
        ty: &'g str,
        field: &'g str,
    },
    Reference {
        kinds: &'g [&'g str],
        field: &'g str,
        values: &'g [BuiltinValue<'g>],
    },
    Operation {
        id: u16,
        fields: &'g [&'g str],
        /// Positions passing their field's exact source spelling as `Core.Text`.
        texts: &'g [bool],
    },
    Overload {
        candidates: &'g [u16],
        fields: &'g [&'g str],
    },
    Call {
        kinds: &'g [&'g str],
        field: &'g str,
        fields: &'g [&'g str],
        builtins: &'g [Builtin<'g>],
    },
    Template {
        kind: &'g str,
        field: &'g str,
        body: &'g str,
        parameters: &'g str,
    },
    Parameter {
        kind: &'g str,
        field: &'g str,
        annotation: &'g str,
    },
    Alias {
        kind: &'g str,
        field: &'g str,
    },
    Expand {
        kinds: &'g [&'g str],
        field: &'g str,
        arguments: &'g str,
    },
    Declare {
        kind: &'g str,
        field: &'g str,
        annotation: Option<&'g str>,
        value: &'g str,
    },
    Show {
        field: &'g str,
    },
    /// Replaces the use with its helper's template, holes filled by `fields`.
    Rewrite {
        helper: u16,
        fields: &'g [&'g str],
        name: &'g str,
    },
}

#[derive(Debug)]
pub struct Builtin<'g> {
    pub kind: &'g str,
    pub name: &'g str,
    pub candidates: &'g [u16],
}

/// A host-supplied built-in value, typed by the catalog. The handler names
/// what the value is in the host vocabulary (`pi`, `today`), as an
/// operation's handler does, so hosts need not know the language's names.
#[derive(Debug, PartialEq, Eq)]
pub struct BuiltinValue<'g> {
    pub kind: &'g str,
    pub name: &'g str,
    pub ty: &'g str,
    pub handler: &'g str,
}

/// A fixed engine predicate over a field's source spelling; never translated C#.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Predicate {
    IsoDate,
}

#[derive(Debug)]
pub struct Check<'g> {
    pub rule: u16,
    pub field: &'g str,
    pub predicate: Predicate,
    pub code: &'g str,
    pub message: &'g str,
}

/// A `$Name` template hole and the syntax category it stands for.
#[derive(Debug)]
pub struct Hole<'g> {
    pub name: &'g str,
    pub category: u16,
    /// The named pattern (an index into `Language::patterns`) the node must
    /// match; `category` is then that pattern's category.
    pub pattern: Option<u16>,
    /// `..Pattern`: the pattern is searched at or below the hole's node, and
    /// the capture binds the node found.
    pub descendant: bool,
}

/// A named pattern: ordered alternatives over one syntax category, the first
/// that matches committed. Each alternative's captures are its own.
#[derive(Debug)]
pub struct NamedPattern<'g> {
    /// Qualified, as `Xml.Secret`.
    pub name: &'g str,
    pub category: u16,
    pub alternatives: &'g [PatternAlternative<'g>],
}

#[derive(Debug)]
pub struct PatternAlternative<'g> {
    pub captures: &'g [Hole<'g>],
    pub pattern: &'g str,
}

/// A match check's `inside` (any ancestor) or `parent` clause: the quote, in
/// `category`, an ancestor of the matched node must match.
#[derive(Debug)]
pub struct MatchContext<'g> {
    pub parent_only: bool,
    pub category: u16,
    pub captures: &'g [Hole<'g>],
    pub pattern: &'g str,
}

/// An ordered match arm: captures, the pattern quote and the result quote.
#[derive(Debug)]
pub struct Arm<'g> {
    pub captures: &'g [Hole<'g>],
    pub pattern: &'g str,
    pub result: &'g str,
}

/// A typed quote helper; inline rewrites are synthesized helpers whose
/// parameters are the use's syntax fields. A match helper's body is its fallback.
#[derive(Debug)]
pub struct Helper<'g> {
    pub name: &'g str,
    pub parameters: &'g [Hole<'g>],
    pub result: u16,
    pub body: &'g str,
    pub selector: Option<u8>,
    pub arms: &'g [Arm<'g>],
}

/// How a rule check reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// What a rule check tests on each node of its rule.
#[derive(Debug)]
pub enum RuleTest<'g> {
    /// Holds when the two fields' source texts are equal (or differ).
    Compare {
        left: &'g str,
        right: &'g str,
        equal: bool,
    },
    /// Reports when the node matches the quote, parsed as the rule. `$name`
    /// is one node of its capture's category; `..$name` any run of siblings.
    Match {
        captures: &'g [Hole<'g>],
        pattern: &'g str,
        /// An `inside`/`parent` clause: the match also needs an ancestor that
        /// matches it, and its captures join the message's.
        context: Option<MatchContext<'g>>,
    },
}

/// A diagnostic a syntax rule declares for its own nodes: a `check` reports
/// when its comparison fails, a `match` when its pattern matches. The message
/// fills `{Field.Text}` and `{capture}` from the node.
#[derive(Debug)]
pub struct RuleCheck<'g> {
    pub rule: u16,
    pub code: &'g str,
    pub severity: Severity,
    pub test: RuleTest<'g>,
    pub message: &'g str,
    /// The field the diagnostic spans; the whole node when absent.
    pub at: Option<&'g str>,
}

#[derive(Debug)]
pub struct Rule<'g> {
    pub name: &'g str,
    pub lexical: bool,
    pub expr: Expr<'g>,
    pub except: &'g [&'g str],
    pub precedence: u32,
    pub right_associative: bool,
    /// A prefix alternative with no node of its own: its one element stands in.
    pub transparent: bool,
    /// A syntax-only rule of references and literals with no node of its own
    /// (Nitrogen's alias): its one child, if any, stands in for it.
    pub alias: bool,
    pub owner: Option<u16>,
    /// The parse context flags (bit `i` is flag `i`) the rule reads,
    /// transitively, before a scope of its own replaces them. Its result
    /// depends on the caller's context only through these bits, so memo,
    /// facts and reuse key on the rule and the context masked by them.
    pub reads: u64,
    /// An extensible alternative whose body is Nitrogen's shared context
    /// choice (arms alike but for context tests, predicates and scopes): the
    /// final element of each arm is the operand, through scopes and nested
    /// sequences. Otherwise only a direct final reference is.
    pub operand_arms: bool,
    pub action: Action<'g>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature<'g> {
    pub id: &'g str,
    pub inputs: &'g [&'g str],
    pub result: &'g str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Typed,
    SyntaxOnly,
}

#[derive(Debug)]
pub struct Language<'g> {
    pub trivia: TriviaPolicy,
    pub profile: Profile,
    pub rules: &'g [Rule<'g>],
    pub start: u16,
    pub types: &'g [&'g str],
    pub operations: &'g [Signature<'g>],
    pub handlers: &'g [&'g str],
    pub checks: &'g [Check<'g>],
    pub helpers: &'g [Helper<'g>],
    pub rule_checks: &'g [RuleCheck<'g>],
    pub patterns: &'g [NamedPattern<'g>],
    pub source_hash: &'g str,
}

impl Language<'_> {
    /// The parse context bits a call of `rule` under `context` depends on.
    #[inline]
    pub fn context_key(&self, rule: u16, context: u64) -> u64 {
        self.rules
            .get(rule as usize)
            .map_or(0, |r| r.reads & context)
    }
    /// Whether a reference to `rule` is a direct operand of `owner`'s point.
    #[inline]
    pub fn operand_of(&self, rule: u16, owner: Option<u16>) -> bool {
        owner == Some(rule)
    }
    /// Whether a node of `rule` with `child_count` children is Nitrogen's
    /// Ambiguous node: extensible alternatives that tied (same end, same
    /// precedence), kept as its children in grammar order. An extensible
    /// category otherwise builds no node of its own, except a childless
    /// template hole.
    #[inline]
    pub fn is_ambiguity(&self, rule: u16, child_count: u32) -> bool {
        child_count > 0
            && self
                .rules
                .get(rule as usize)
                .is_some_and(|r| matches!(r.expr, Expr::Pratt { .. }))
    }
}

/// The error diagnostic for an Ambiguous node spanning `span`. The parse
/// still succeeds, as Nitrogen's does (`DiagnosticCode.Ambiguous`).
pub fn ambiguity_diagnostic(
    language: &Language<'_>,
    span: [u32; 2],
    candidates: impl IntoIterator<Item = u16>,
) -> crate::Diagnostic {
    let names: Vec<&str> = candidates
        .into_iter()
        .filter_map(|rule| language.rules.get(rule as usize).map(|r| r.name))
        .collect();
    crate::Diagnostic::new(
        "ambiguity",
        span,
        format!("ambiguous parse: {}", names.join(" or ")),
    )
}
