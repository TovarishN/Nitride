//! Boundary finders for `bounded(B) { … }` groups.
//!
//! A grammar declares `boundary B = Qualified.Name;` and names the finder by
//! its qualified host name, as Nitrogen binds a static method. Nitride ships
//! its finders built in, so preparation accepts only the names registered
//! here. A finder reads forward from `start` and returns the absolute,
//! exclusive end of the bounded input, or `None` when there is none. It may
//! read the character at the end it returns but nothing after it; on failure
//! it may read to the end of the input.

/// `(source, start) -> end`, in UTF-8 byte offsets.
pub type Finder = fn(&str, usize) -> Option<usize>;

/// Text a scan finder reads by UTF-8 byte offset: the character starting at
/// `at`, [`INSIDE`] for an offset inside a multi-byte character, and `None`
/// past the end. A parser records every offset read for incremental reuse.
pub trait Text {
    fn get(&self, at: usize) -> Option<char>;
    /// What `find` answers for `scan` at `start`. A parser tests several
    /// alternatives at one position with the same scan, so its text may
    /// answer from an earlier run, recording the reads that run made.
    fn remember(
        &self,
        scan: Remembered,
        start: usize,
        find: &dyn Fn() -> Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        let _ = (scan, start);
        find()
    }
}
/// A scan whose answer [`Text::remember`] may keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remembered {
    LambdaArrow,
    TypeKeyword,
}

/// What [`Text::get`] reads at an offset inside a multi-byte character.
pub const INSIDE: char = '\u{1}';

impl Text for str {
    #[inline]
    fn get(&self, at: usize) -> Option<char> {
        if at >= self.len() {
            return None;
        }
        if !self.is_char_boundary(at) {
            return Some(INSIDE);
        }
        self[at..].chars().next()
    }
}

/// A contiguous source as a `&dyn Text`.
impl Text for &str {
    #[inline]
    fn get(&self, at: usize) -> Option<char> {
        Text::get(*self, at)
    }
}

/// A `scan(B)` test's finder: `(text, start) -> end`, where `end` is any
/// offset from `start` to the end of the text when the test passes, and
/// `None` when it fails. Unlike a [`Finder`] it reads through [`Text`], so
/// its reads are recorded exactly, on failure as on success.
pub type ScanFinder = fn(&dyn Text, usize) -> Option<usize>;

/// CSNitrogen's lambda arrow test: whether a lambda's `=>` can follow a head
/// starting here.
pub const CSHARP_LAMBDA_ARROW: &str = "CSNitrogen.Syntax.LambdaBoundary.FindArrow";
/// Finds a type keyword after attribute sections and modifier words.
pub const CSHARP_TYPE_KEYWORD: &str = "CSNitrogen.Syntax.DeclarationBoundary.FindTypeKeyword";
/// Finds `async` among the words after attribute sections.
pub const CSHARP_ASYNC_MODIFIER: &str = "CSNitrogen.Syntax.DeclarationBoundary.FindAsyncModifier";
/// Finds the `fixed` of a fixed-size buffer among the words after attribute
/// sections.
pub const CSHARP_FIXED_KEYWORD: &str = "CSNitrogen.Syntax.DeclarationBoundary.FindFixedKeyword";
/// Finds a local function's name, followed by `(` or `<`, after a return type.
pub const CSHARP_LOCAL_FUNCTION_NAME: &str =
    "CSNitrogen.Syntax.LocalFunctionBoundary.FindLocalFunctionName";
/// Finds `params` in a parameter list.
pub const CSHARP_PARAMS_KEYWORD: &str = "CSNitrogen.Syntax.ParameterBoundary.FindParamsKeyword";
/// The per-kind type declaration scans: each accepts only when the header's
/// first type keyword is its own.
pub const CSHARP_TYPE_KIND_SCANS: [(&str, &str, ScanFinder); 7] = [
    (
        "CSNitrogen.Syntax.DeclarationBoundary.FindClassKeyword",
        "nitride_core::boundary::csharp_class_keyword",
        csharp_class_keyword,
    ),
    (
        "CSNitrogen.Syntax.DeclarationBoundary.FindStructKeyword",
        "nitride_core::boundary::csharp_struct_keyword",
        csharp_struct_keyword,
    ),
    (
        "CSNitrogen.Syntax.DeclarationBoundary.FindInterfaceKeyword",
        "nitride_core::boundary::csharp_interface_keyword",
        csharp_interface_keyword,
    ),
    (
        "CSNitrogen.Syntax.DeclarationBoundary.FindEnumKeyword",
        "nitride_core::boundary::csharp_enum_keyword",
        csharp_enum_keyword,
    ),
    (
        "CSNitrogen.Syntax.DeclarationBoundary.FindDelegateKeyword",
        "nitride_core::boundary::csharp_delegate_keyword",
        csharp_delegate_keyword,
    ),
    (
        "CSNitrogen.Syntax.DeclarationBoundary.FindRecordKeyword",
        "nitride_core::boundary::csharp_record_keyword",
        csharp_record_keyword,
    ),
    (
        "CSNitrogen.Syntax.DeclarationBoundary.FindUnionKeyword",
        "nitride_core::boundary::csharp_union_keyword",
        csharp_union_keyword,
    ),
];
/// Accepts a switch label whose value is a plain dotted name: `case A.B:`.
pub const CSHARP_CONSTANT_CASE_LABEL: &str =
    "CSNitrogen.Syntax.CaseLabelBoundary.FindConstantNameLabel";
/// Finds an `and` or `or` at a pattern's own level.
pub const CSHARP_PATTERN_COMBINATOR: &str =
    "CSNitrogen.Syntax.PatternBoundary.FindPatternCombinator";
/// Finds a variable's name, followed by `=`, `;` or `,`, after a type.
pub const CSHARP_VARIABLE_NAME: &str = "CSNitrogen.Syntax.LocalFunctionBoundary.FindVariableName";

/// The scan finder registered under `name`.
pub fn scan_finder(name: &str) -> Option<ScanFinder> {
    match name {
        CSHARP_LAMBDA_ARROW => Some(csharp_lambda_arrow),
        CSHARP_TYPE_KEYWORD => Some(csharp_type_keyword),
        CSHARP_ASYNC_MODIFIER => Some(csharp_async_modifier),
        CSHARP_FIXED_KEYWORD => Some(csharp_fixed_keyword),
        CSHARP_LOCAL_FUNCTION_NAME => Some(csharp_local_function_name),
        CSHARP_VARIABLE_NAME => Some(csharp_variable_name),
        CSHARP_PARAMS_KEYWORD => Some(csharp_params_keyword),
        CSHARP_CONSTANT_CASE_LABEL => Some(csharp_constant_case_label),
        CSHARP_PATTERN_COMBINATOR => Some(csharp_pattern_combinator),
        _ => CSHARP_TYPE_KIND_SCANS
            .iter()
            .find(|(scan, _, _)| *scan == name)
            .map(|&(_, _, find)| find),
    }
}

/// The Rust path of the scan finder registered under `name`, for generated
/// parsers.
pub fn scan_finder_path(name: &str) -> Option<&'static str> {
    match name {
        CSHARP_LAMBDA_ARROW => Some("nitride_core::boundary::csharp_lambda_arrow"),
        CSHARP_TYPE_KEYWORD => Some("nitride_core::boundary::csharp_type_keyword"),
        CSHARP_ASYNC_MODIFIER => Some("nitride_core::boundary::csharp_async_modifier"),
        CSHARP_FIXED_KEYWORD => Some("nitride_core::boundary::csharp_fixed_keyword"),
        CSHARP_LOCAL_FUNCTION_NAME => Some("nitride_core::boundary::csharp_local_function_name"),
        CSHARP_VARIABLE_NAME => Some("nitride_core::boundary::csharp_variable_name"),
        CSHARP_PARAMS_KEYWORD => Some("nitride_core::boundary::csharp_params_keyword"),
        CSHARP_CONSTANT_CASE_LABEL => Some("nitride_core::boundary::csharp_constant_case_label"),
        CSHARP_PATTERN_COMBINATOR => Some("nitride_core::boundary::csharp_pattern_combinator"),
        _ => CSHARP_TYPE_KIND_SCANS
            .iter()
            .find(|(scan, _, _)| *scan == name)
            .map(|&(_, path, _)| path),
    }
}

/// Every registered scan finder name.
pub fn scan_names() -> &'static [&'static str] {
    &[
        CSHARP_LAMBDA_ARROW,
        CSHARP_TYPE_KEYWORD,
        CSHARP_ASYNC_MODIFIER,
        CSHARP_FIXED_KEYWORD,
        CSHARP_LOCAL_FUNCTION_NAME,
        CSHARP_VARIABLE_NAME,
        CSHARP_PARAMS_KEYWORD,
        CSHARP_CONSTANT_CASE_LABEL,
        CSHARP_PATTERN_COMBINATOR,
        CSHARP_TYPE_KIND_SCANS[0].0,
        CSHARP_TYPE_KIND_SCANS[1].0,
        CSHARP_TYPE_KIND_SCANS[2].0,
        CSHARP_TYPE_KIND_SCANS[3].0,
        CSHARP_TYPE_KIND_SCANS[4].0,
        CSHARP_TYPE_KIND_SCANS[5].0,
        CSHARP_TYPE_KIND_SCANS[6].0,
    ]
}

/// A port of CSNitrogen's `LambdaBoundary.FindArrow`: the end of the `=>`
/// a lambda head starting at `start` can reach, or `None`.
///
/// The scan is conservative: it never rejects a head a lambda grammar
/// accepts, and may accept text the grammar then rejects. It skips trivia;
/// words (identifiers, keywords, any non-ASCII character, `\\u` escapes);
/// `. : ? * @`; `< >`, with a `,` only inside them; and balanced `(…)` and
/// `[…]` groups, whose literals and comments it skips whole. After a
/// parenthesized group only `=>`, another group, or the `?`, `[` or `*` of a
/// tuple return type may follow.
pub fn csharp_lambda_arrow(text: &dyn Text, start: usize) -> Option<usize> {
    text.remember(Remembered::LambdaArrow, start, &|| {
        lambda::find_arrow(text, start).map(|end| (end, 0))
    })
    .map(|(end, _)| end)
}

/// A port of CSNitrogen's `DeclarationBoundary.FindTypeKeyword`: the end of
/// the first type keyword (`class`, `struct`, `interface`, `enum`, `delegate`,
/// `record`, `union`) in a declaration header starting at `start`, or `None`.
///
/// A header is attribute sections, then words. The scan skips trivia, balanced
/// `[…]` sections before the first word (their literals and comments whole),
/// and words, and stops at anything else. A target matches a whole run of
/// ASCII letters, digits and underscores; any other character a name may hold
/// (non-ASCII, `@`, `\`) separates runs without ending the header, since
/// whether a non-ASCII character is a space depends on the profile's Unicode
/// policy. So the scan never rejects a header the grammar accepts.
pub fn csharp_type_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    declaration::find_header_word(text, start, &TYPE_KEYWORDS)
}

/// A port of CSNitrogen's `DeclarationBoundary.FindAsyncModifier`: the end of
/// an `async` in a declaration header starting at `start`, or `None`; see
/// [`csharp_type_keyword`].
pub fn csharp_async_modifier(text: &dyn Text, start: usize) -> Option<usize> {
    declaration::find_header_word(text, start, &["async"])
}

/// A port of CSNitrogen's `DeclarationBoundary.FindFixedKeyword`: the end of
/// a `fixed` in a declaration header starting at `start`, or `None`; see
/// [`csharp_type_keyword`].
pub fn csharp_fixed_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    declaration::find_header_word(text, start, &["fixed"])
}

/// A port of CSNitrogen's `LocalFunctionBoundary.FindLocalFunctionName`: the
/// end of the `(` or `<` after a local function's name, when a statement
/// starting at `start` can be a local function, or `None`.
///
/// The scan reads words, `< > , . : ? *` and balanced `[…]` and `(…)` groups.
/// It accepts at a word followed by `(` or `<` when the token before the word
/// can end a return type: a word other than a statement keyword such as
/// `return`, or `> ? * ) ]`. It rejects at a word followed by `(` that cannot
/// be such a name, as a call `Foo(a)` or `if (x)`, unless the word is a
/// modifier that a tuple return type may follow; at a `(` that cannot open a
/// tuple type; and at any other character. A non-ASCII character, a `\`
/// escape or a `#` ends the scan with acceptance, since whether it is a space
/// or part of a name depends on the profile. So the scan never rejects a
/// header a local function grammar accepts.
pub fn csharp_local_function_name(text: &dyn Text, start: usize) -> Option<usize> {
    local_function::find(text, start, |c| matches!(c, '(' | '<'))
}

/// A port of CSNitrogen's `LocalFunctionBoundary.FindVariableName`: the end of
/// the `=`, `;` or `,` after a variable's name, when a statement starting at
/// `start` can be a variable declaration, or `None`. The scan is
/// [`csharp_local_function_name`]'s with these followers in place of `(` and
/// `<`, so a call `a.B(c);` is rejected at its first `(`.
pub fn csharp_variable_name(text: &dyn Text, start: usize) -> Option<usize> {
    local_function::find(text, start, |c| matches!(c, '=' | ';' | ','))
}

/// A port of CSNitrogen's `DeclarationBoundary.FindClassKeyword` and its
/// siblings: the end of the header's first type keyword when it is `keyword`,
/// or `None`. A header's first type keyword says its kind (`record struct` is a
/// record), so every other kind's attempt would fail at it.
fn first_type_keyword(text: &dyn Text, start: usize, keyword: &str) -> Option<usize> {
    let (end, found) = text.remember(Remembered::TypeKeyword, start, &|| {
        declaration::find_header_word_index(text, start, &TYPE_KEYWORDS)
    })?;
    (TYPE_KEYWORDS[found] == keyword).then_some(end)
}

/// See [`first_type_keyword`].
pub fn csharp_class_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    first_type_keyword(text, start, "class")
}
/// See [`first_type_keyword`].
pub fn csharp_struct_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    first_type_keyword(text, start, "struct")
}
/// See [`first_type_keyword`].
pub fn csharp_interface_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    first_type_keyword(text, start, "interface")
}
/// See [`first_type_keyword`].
pub fn csharp_enum_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    first_type_keyword(text, start, "enum")
}
/// See [`first_type_keyword`].
pub fn csharp_delegate_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    first_type_keyword(text, start, "delegate")
}
/// See [`first_type_keyword`].
pub fn csharp_record_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    first_type_keyword(text, start, "record")
}
/// See [`first_type_keyword`].
pub fn csharp_union_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    first_type_keyword(text, start, "union")
}

/// A port of CSNitrogen's `ParameterBoundary.FindParamsKeyword`: the end of a
/// `params` at the level of the parameter list starting at `start`, or `None`
/// at the list's closing bracket. Every parameter array form starts, after its
/// attribute sections, with that word, so a list without it is parsed once,
/// as fixed parameters. The scan skips trivia, balanced groups and literals
/// whole, and accepts at a run of ASCII letters, digits and underscores that
/// is `params`.
pub fn csharp_params_keyword(text: &dyn Text, start: usize) -> Option<usize> {
    declaration::find_params(text, start)
}

/// Finds an `and` or `or` at the level of the pattern starting at `start`.
/// It reads past groups, literals and every token that can belong to a type,
/// constant or relational pattern, and rejects at one that ends the pattern:
/// a closing bracket, `;`, a `:` that is not `::`, `=`, `==`, `!=`, `=>`,
/// `&&`, `||` and `??`. So it never rejects a pattern whose primary a
/// combinator follows.
pub fn csharp_pattern_combinator(text: &dyn Text, start: usize) -> Option<usize> {
    declaration::find_pattern_combinator(text, start)
}

/// Words that never name a constant in a `case` label, or that a pattern can
/// start with: the reserved keywords and the contextual words patterns use.
const CASE_REJECTED_WORDS: [&str; 89] = [
    "abstract",
    "as",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "stackalloc",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
    "var",
    "not",
    "and",
    "or",
    "when",
    "_",
    "nameof",
    "dynamic",
    "nint",
    "nuint",
    "scoped",
    "global",
];

/// Accepts `case`, then ASCII names joined by `.`, then a `:` that is not
/// `::`. No pattern label parses that: a declaration pattern needs a
/// designation, a guarded constant needs `when`, a type pattern rejects a name
/// that could be a constant, and every other pattern needs a combinator or a
/// bracket before the `:`. Whatever it rejects parses as before.
pub fn csharp_constant_case_label(text: &dyn Text, start: usize) -> Option<usize> {
    use lambda::skip_trivia;
    let word_end = |mut at: usize| {
        while text
            .get(at)
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            at += 1;
        }
        at
    };
    let mut at = skip_trivia(text, start)?;
    let end = word_end(at);
    if !is_case_word(text, at, end, "case") {
        return None;
    }
    at = end;
    loop {
        at = skip_trivia(text, at)?;
        if !text
            .get(at)
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            return None;
        }
        let end = word_end(at);
        if CASE_REJECTED_WORDS
            .iter()
            .any(|word| is_case_word(text, at, end, word))
        {
            return None;
        }
        at = skip_trivia(text, end)?;
        match text.get(at)? {
            '.' => at += 1,
            ':' if text.get(at + 1) != Some(':') => return Some(at + 1),
            _ => return None,
        }
    }
}

fn is_case_word(text: &dyn Text, start: usize, end: usize, word: &str) -> bool {
    word.len() == end - start
        && word
            .bytes()
            .enumerate()
            .all(|(i, b)| text.get(start + i) == Some(b as char))
}

const TYPE_KEYWORDS: [&str; 7] = [
    "class",
    "struct",
    "interface",
    "enum",
    "delegate",
    "record",
    "union",
];

/// CSNitrogen's raw interpolation hole: the code before the hole's first
/// depth-zero `:` or `}`.
pub const CSHARP_INTERPOLATION_HOLE: &str =
    "CSNitrogen.Syntax.InterpolatedStringBoundary.FindHoleEnd";

/// The finder registered under `name`.
pub fn finder(name: &str) -> Option<Finder> {
    match name {
        CSHARP_INTERPOLATION_HOLE => Some(csharp::hole_end),
        _ => None,
    }
}

/// Every registered finder name.
pub fn names() -> &'static [&'static str] {
    &[CSHARP_INTERPOLATION_HOLE]
}

/// The end of the interpolated or raw string literal opening at `at`, whose
/// opening delimiter lies before `line_end`, and whether it is closed (an
/// unclosed one ends where scanning stopped); `None` when none opens there.
/// CSNitrogen's directive scanner skips these literals whole.
pub(crate) fn csharp_literal_end(
    source: &str,
    at: usize,
    line_end: usize,
    allow_raw: bool,
) -> Option<(usize, bool)> {
    csharp::literal_end(source, at, line_end, allow_raw)
}

/// A port of CSNitrogen's `InterpolatedStringBoundary` scanner, from UTF-16
/// to UTF-8 offsets. Every delimiter it tests is ASCII, so it may step a byte
/// at a time: a continuation byte reads as a character no test matches.
mod csharp {
    #[derive(Clone, Copy, Default)]
    struct Opening {
        length: usize,
        verbatim: bool,
        quote_width: usize,
        brace_width: usize,
    }
    impl Opening {
        fn is_raw(self) -> bool {
            self.quote_width != 0
        }
    }
    #[derive(Clone, Copy, Default, PartialEq)]
    enum Part {
        #[default]
        Text,
        Hole,
        Format,
    }
    #[derive(Clone, Copy, Default)]
    struct Frame {
        opening: Opening,
        multiline: bool,
        current: Part,
        depth: u32,
    }

    use super::{INSIDE, Text};

    struct Scanner<'a, T: Text + ?Sized> {
        source: &'a T,
        start: usize,
    }

    pub(super) fn hole_end(source: &str, start: usize) -> Option<usize> {
        if start > source.len() || !source.is_char_boundary(start) {
            return None;
        }
        let scanner = Scanner { source, start };
        // A default opening is the caller's hole, outside any nested literal.
        let frame = Frame {
            current: Part::Hole,
            ..Frame::default()
        };
        let (end, found) = scanner.scan(start, frame, true);
        found.then_some(end)
    }

    pub(super) fn literal_end(
        source: &str,
        at: usize,
        line_end: usize,
        allow_raw: bool,
    ) -> Option<(usize, bool)> {
        let scanner = Scanner { source, start: 0 };
        if !scanner.starts_opening(at, allow_raw) {
            return None;
        }
        let line = Scanner {
            source: &source[..line_end],
            start: 0,
        };
        let opening = line.find_opening(at, allow_raw);
        if opening.length == 0 {
            return None;
        }
        let body = at + opening.length;
        Some(scanner.scan(body, scanner.create_frame(body, opening), allow_raw))
    }

    /// The interpolated, verbatim-interpolated or raw string literal opening
    /// at `at` in `source`, and whether it is closed; `None` when none opens
    /// there. CSNitrogen's `InterpolatedStringBoundary.TrackedLiteral`.
    pub(super) fn literal<T: Text + ?Sized>(source: &T, at: usize) -> Option<(usize, bool)> {
        let scanner = Scanner { source, start: 0 };
        if !scanner.starts_opening(at, true) {
            return None;
        }
        let opening = scanner.find_opening(at, true);
        if opening.length == 0 {
            return None;
        }
        let body = at + opening.length;
        Some(scanner.scan(body, scanner.create_frame(body, opening), true))
    }

    pub(super) fn is_newline(c: char) -> bool {
        matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
    }

    impl<T: Text + ?Sized> Scanner<'_, T> {
        fn get(&self, at: usize) -> Option<char> {
            self.source.get(at)
        }
        fn read(&self, at: usize) -> char {
            self.get(at).unwrap_or('\0')
        }
        fn run_end(&self, mut at: usize, character: u8) -> usize {
            while self.get(at) == Some(character as char) {
                at += 1;
            }
            at
        }

        fn scan(&self, mut position: usize, mut frame: Frame, allow_raw: bool) -> (usize, bool) {
            let mut parents: Vec<Frame> = Vec::new();
            while let Some(c) = self.get(position) {
                if frame.opening.length == 0 && frame.depth == 0 && (c == ':' || c == '}') {
                    return (position, true);
                }
                let next = self.read(position + 1);
                if frame.current != Part::Hole {
                    if frame.opening.is_raw() {
                        if frame.current == Part::Text && !frame.multiline && is_newline(c) {
                            return (position, false);
                        }
                        if c == '"' {
                            let end = self.run_end(position, b'"');
                            if end - position >= frame.opening.quote_width {
                                match parents.pop() {
                                    Some(parent) => frame = parent,
                                    None => return (end, true),
                                }
                            }
                            position = end - 1;
                        } else if frame.opening.brace_width > 0
                            && c == '{'
                            && frame.current == Part::Text
                        {
                            let end = self.run_end(position, b'{');
                            if end - position >= frame.opening.brace_width {
                                frame.current = Part::Hole;
                            }
                            position = end - 1;
                        } else if c == '}' && frame.current == Part::Format {
                            let length = self.run_end(position, b'}') - position;
                            frame.current = Part::Text;
                            position += length.min(frame.opening.brace_width).saturating_sub(1);
                        }
                        position += 1;
                        continue;
                    }
                    let verbatim = frame.opening.verbatim;
                    if !verbatim && is_newline(c) {
                        return (position, false);
                    }
                    if (!verbatim && c == '\\') || (verbatim && c == '"' && next == '"') {
                        if verbatim || !is_newline(next) {
                            position += 1;
                        }
                    } else if c == '"' {
                        match parents.pop() {
                            Some(parent) => frame = parent,
                            None => return (position + 1, true),
                        }
                    } else if c == '}' && frame.current == Part::Format {
                        frame.current = Part::Text;
                    } else if (c == '{' || c == '}') && next == c {
                        position += 1;
                    } else if c == '{' && frame.current == Part::Text {
                        frame.current = Part::Hole;
                    }
                    position += 1;
                    continue;
                }

                let nested = if self.starts_opening(position, allow_raw) {
                    self.find_opening(position, allow_raw)
                } else {
                    Opening::default()
                };
                if nested.length != 0 {
                    parents.push(frame);
                    frame = self.create_frame(position + nested.length, nested);
                    position += nested.length - 1;
                } else if c == '@' && next == '"' {
                    position = self.skip_quoted(position + 1, true) - 1;
                } else if c == '"' || c == '\'' {
                    position = self.skip_quoted(position, false) - 1;
                } else if c == '/' && next == '*' {
                    position += 2;
                    while let Some(comment) = self.get(position) {
                        if comment == '*' && self.read(position + 1) == '/' {
                            position += 1;
                            break;
                        }
                        position += 1;
                    }
                    if self.get(position).is_none() {
                        return (position, false);
                    }
                } else if c == '/' && next == '/' {
                    while self.get(position + 1).is_some_and(|c| !is_newline(c)) {
                        position += 1;
                    }
                } else if matches!(c, '(' | '[' | '{') {
                    frame.depth += 1;
                } else if frame.depth == 0 && c == '}' {
                    let raw = frame.opening.is_raw();
                    let width = if raw { frame.opening.brace_width } else { 1 };
                    let length = if raw {
                        self.run_end(position, b'}') - position
                    } else {
                        1
                    };
                    // Even a too-short run closes the scanner's hole. The grammar
                    // rejects it, but an unterminated single-line literal must still
                    // end at the next newline.
                    frame.current = Part::Text;
                    position += length.min(width).saturating_sub(1);
                } else if frame.depth > 0 && matches!(c, ')' | ']' | '}') {
                    frame.depth -= 1;
                } else if frame.depth == 0 && c == ':' {
                    frame.current = Part::Format;
                }
                position += 1;
            }
            (position, false)
        }

        fn starts_opening(&self, position: usize, allow_raw: bool) -> bool {
            match self.read(position) {
                '@' => true,
                '$' => !allow_raw || position == self.start || self.read(position - 1) != '$',
                '"' => allow_raw,
                _ => false,
            }
        }

        fn find_opening(&self, position: usize, allow_raw: bool) -> Opening {
            if allow_raw {
                let markers = self.run_end(position, b'$');
                let end = self.run_end(markers, b'"');
                if end - markers >= 3 {
                    return Opening {
                        length: end - position,
                        verbatim: false,
                        quote_width: end - markers,
                        brace_width: markers - position,
                    };
                }
            }
            let first = self.read(position);
            let second = self.read(position + 1);
            if (first == '$' && second == '@' || first == '@' && second == '$')
                && self.read(position + 2) == '"'
            {
                return Opening {
                    length: 3,
                    verbatim: true,
                    ..Opening::default()
                };
            }
            if first == '$'
                && second == '"'
                && (self.read(position + 2) != '"' || self.read(position + 3) != '"')
            {
                Opening {
                    length: 2,
                    ..Opening::default()
                }
            } else {
                Opening::default()
            }
        }

        fn create_frame(&self, start: usize, opening: Opening) -> Frame {
            let mut frame = Frame {
                opening,
                ..Frame::default()
            };
            if !opening.is_raw() {
                return frame;
            }
            let mut position = start;
            while let Some(current) = self.get(position) {
                if is_newline(current) {
                    frame.multiline = true;
                    return frame;
                }
                if current == INSIDE || !current.is_whitespace() {
                    break;
                }
                position += current.len_utf8();
            }
            frame
        }

        fn skip_quoted(&self, start: usize, verbatim: bool) -> usize {
            let quote = self.read(start);
            let mut position = start + 1;
            while let Some(c) = self.get(position) {
                if !verbatim && is_newline(c) {
                    return position;
                }
                position += 1;
                if !verbatim && c == '\\' && self.get(position).is_some_and(|e| !is_newline(e)) {
                    position += 1;
                } else if c == quote {
                    if !verbatim || self.read(position) != quote {
                        return position;
                    }
                    position += 1;
                }
            }
            position
        }
    }

    #[cfg(test)]
    mod tests {
        use super::hole_end;

        /// The end of the hole that starts after the first `{`.
        fn end(source: &str) -> Option<&str> {
            let start = source.find('{')? + 1;
            hole_end(source, start).map(|end| &source[start..end])
        }

        #[test]
        fn stops_at_the_first_top_level_colon_or_brace() {
            assert_eq!(end("{global::System.String.Empty}"), Some("global"));
            assert_eq!(
                end("{(global::System.String.Empty)}"),
                Some("(global::System.String.Empty)")
            );
            assert_eq!(end("{a[b:c]}"), Some("a[b:c]"));
            assert_eq!(end("{x,5:F2}"), Some("x,5"));
            assert_eq!(end("{new { A = 1 }}"), Some("new { A = 1 }"));
        }

        #[test]
        fn skips_strings_comments_and_nested_literals() {
            assert_eq!(end("{\"a:}\" + b}"), Some("\"a:}\" + b"));
            assert_eq!(end("{'}' }"), Some("'}' "));
            assert_eq!(end("{a /* : } */ + b}"), Some("a /* : } */ + b"));
            assert_eq!(end("{$\"{x:F}\" }"), Some("$\"{x:F}\" "));
            assert_eq!(end("{\"\"\"a:}\"\"\" }"), Some("\"\"\"a:}\"\"\" "));
            assert_eq!(end("{@\"a\"\":}\" }"), Some("@\"a\"\":}\" "));
            assert_eq!(end("{\"é😀\" + x}"), Some("\"é😀\" + x"));
        }

        #[test]
        fn reports_no_end_when_the_hole_is_open() {
            assert_eq!(end("{a + (b"), None);
            assert_eq!(end("{a /* :"), None);
        }
    }
}

/// CSNitrogen's `LambdaBoundary`, from UTF-16 to UTF-8 offsets. Every
/// delimiter it tests is ASCII; words step a whole character at a time.
mod lambda {
    use super::Text;
    use super::csharp::{is_newline, literal};

    pub(super) fn find_arrow(text: &dyn Text, start: usize) -> Option<usize> {
        let mut at = start;
        // Open `<` of a generic return type: only there may a `,` appear.
        let mut angles = 0u32;
        let mut after_parens = false;
        // The last token was a word other than a modifier: another word may
        // not follow, since a return type is followed by its parameter list.
        let mut after_name = false;
        loop {
            at = skip_trivia(text, at)?;
            let c = text.get(at)?;
            if after_parens && !matches!(c, '=' | '(' | '[' | '?' | '*') {
                return None;
            }
            match c {
                '=' => return (text.get(at + 1) == Some('>')).then_some(at + 2),
                _ if is_word(c) => {
                    if after_name {
                        return None;
                    }
                    let word = at;
                    while let Some(part) = text.get(at).filter(|&part| is_word(part)) {
                        at += part.len_utf8();
                    }
                    after_name = !is_modifier(text, word, at);
                    continue;
                }
                '(' => {
                    at = skip_group(text, at)?;
                    after_parens = true;
                }
                '[' => at = skip_group(text, at)?,
                '<' => {
                    angles += 1;
                    at += 1;
                }
                '>' if angles > 0 => {
                    angles -= 1;
                    at += 1;
                }
                ',' if angles > 0 => at += 1,
                '.' | ':' | '?' | '*' | '@' => at += 1,
                _ => return None,
            }
            after_name = false;
        }
    }

    /// Whether the word in `[start, end)` is a modifier that may precede
    /// another word in a lambda head.
    fn is_modifier(text: &dyn Text, start: usize, end: usize) -> bool {
        const MODIFIERS: [&str; 5] = ["async", "static", "ref", "readonly", "scoped"];
        MODIFIERS.iter().any(|modifier| {
            modifier.len() == end - start
                && modifier
                    .chars()
                    .enumerate()
                    .all(|(i, c)| text.get(start + i) == Some(c))
        })
    }

    /// Identifier characters; any non-ASCII character counts, so Unicode
    /// names pass.
    pub(super) fn is_word(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_' || c == '\\' || c >= '\u{80}'
    }

    /// The offset after whitespace and comments; `None` inside an unclosed
    /// comment.
    pub(super) fn skip_trivia(text: &dyn Text, mut at: usize) -> Option<usize> {
        while let Some(c) = text.get(at) {
            if matches!(c, ' ' | '\t' | '\u{b}' | '\u{c}') || is_newline(c) {
                at += c.len_utf8();
                continue;
            }
            if c != '/' {
                break;
            }
            match text.get(at + 1) {
                Some('/') => {
                    while let Some(comment) = text.get(at).filter(|&c| !is_newline(c)) {
                        at += comment.len_utf8().max(1);
                    }
                }
                Some('*') => {
                    at += 2;
                    loop {
                        let comment = text.get(at)?;
                        if comment == '*' && text.get(at + 1) == Some('/') {
                            break;
                        }
                        at += 1;
                    }
                    at += 2;
                }
                _ => break,
            }
        }
        Some(at)
    }

    /// The end of the bracketed group opening at `at`, counting `( [ {`
    /// against `) ] }`; `None` when it does not close. A lambda head's groups
    /// nest properly, so the count ends where a matching stack would.
    pub(super) fn skip_group(text: &dyn Text, mut at: usize) -> Option<usize> {
        let mut depth = 1u32;
        at += 1;
        while depth > 0 {
            at = skip_trivia(text, at)?;
            let c = text.get(at)?;
            match c {
                '(' | '[' | '{' => {
                    depth += 1;
                    at += 1;
                }
                ')' | ']' | '}' => {
                    depth -= 1;
                    at += 1;
                }
                _ => at = skip_literal_or_char(text, at, c)?,
            }
        }
        Some(at)
    }

    /// Past the string or character literal opening at `at`, whole, or past
    /// the single character `c` there when no literal opens; `None` when a
    /// literal does not close.
    pub(super) fn skip_literal_or_char(text: &dyn Text, at: usize, c: char) -> Option<usize> {
        match c {
            '@' if text.get(at + 1) == Some('"') => skip_verbatim(text, at + 2),
            '@' | '$' => skip_literal(text, at),
            '"' if is_raw_opening(text, at) => skip_literal(text, at),
            '"' | '\'' => skip_quoted(text, at, c),
            _ => Some(at + c.len_utf8()),
        }
    }

    /// Past the interpolated or raw literal opening at `at`, or past `at`
    /// when none opens there; `None` when the literal does not close.
    fn skip_literal(text: &dyn Text, at: usize) -> Option<usize> {
        match literal(text, at) {
            Some((end, true)) => Some(end),
            Some((_, false)) => None,
            None => Some(at + 1),
        }
    }

    fn is_raw_opening(text: &dyn Text, at: usize) -> bool {
        text.get(at + 1) == Some('"') && text.get(at + 2) == Some('"')
    }

    /// The end of the verbatim string whose body starts at `at`; `None` when
    /// unclosed.
    fn skip_verbatim(text: &dyn Text, mut at: usize) -> Option<usize> {
        loop {
            match text.get(at)? {
                '"' if text.get(at + 1) == Some('"') => at += 2,
                '"' => return Some(at + 1),
                _ => at += 1,
            }
        }
    }

    /// The end of the regular string or character literal opening at `at`;
    /// `None` when unclosed.
    fn skip_quoted(text: &dyn Text, mut at: usize, quote: char) -> Option<usize> {
        at += 1;
        loop {
            match text.get(at)? {
                '\\' => at += 2,
                c if is_newline(c) => return None,
                c if c == quote => return Some(at + 1),
                _ => at += 1,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        fn arrow(source: &str) -> Option<&str> {
            super::find_arrow(&source, 0).map(|end| &source[..end])
        }

        #[test]
        fn finds_the_arrow_after_every_head_form() {
            for head in [
                "x =>",
                "() =>",
                "(x, y) =>",
                "(int x, string y) =>",
                "@class =>",
                "名前 =>",
                "\\u0078 =>",
                "x /* ) */ =>",
                "(x // )\n) =>",
                "(string s = \")=>(\") =>",
                "(string s = @\"\"\")\") =>",
                "(string s = @\")\" + \"\"\"\n)\n\"\"\") =>",
                "(string s = $@\"{(1)})\") =>",
                "(string s = \"\"\" ) \"\"\") =>",
                "(string s = $\"{(1)}\") =>",
                "(char c = ')') =>",
                "(char c = '\\'') =>",
                "([A(\")\")] int a) =>",
                "[return: A(\"]\")] int () =>",
                "int[,]? () =>",
                "System.Collections.Generic.Dictionary<int, string> () =>",
                "global::System.Int32 () =>",
                "(int, int)? () =>",
                "(int, int)[] () =>",
                "ref readonly int () =>",
                "async static x =>",
                "static async x =>",
                "async () =>",
                "(scoped ref int x) =>",
            ] {
                assert_eq!(arrow(&format!("{head} body")), Some(head), "{head}");
            }
        }

        #[test]
        fn rejects_heads_no_arrow_follows() {
            for source in [
                "F(a, b);",
                "(a) + b",
                "a < b, c",
                "a > b",
                "x[0];",
                "F(\"=>\")",
                "F(/* => */ a)",
                "(a) == b",
                "A.B or C.D or E =>",
                "int x =>",
                "x y =>",
                "(\"unclosed) => x",
                "(a /* unclosed",
                "x",
                "",
            ] {
                assert_eq!(arrow(source), None, "{source}");
            }
        }

        #[test]
        fn reads_through_text_without_a_contiguous_source() {
            // A text that records the furthest offset read.
            struct Recorded<'a>(&'a str, std::cell::Cell<usize>);
            impl super::Text for Recorded<'_> {
                fn get(&self, at: usize) -> Option<char> {
                    self.1.set(self.1.get().max(at + 1));
                    super::Text::get(self.0, at)
                }
            }
            let text = Recorded("F(a, b); x => x", std::cell::Cell::new(0));
            assert_eq!(super::find_arrow(&text, 0), None);
            // It stopped at the `;` after the group, not at the later arrow.
            assert_eq!(text.1.get(), "F(a, b);".len());
        }
    }
}

mod declaration {
    use super::Text;
    use super::lambda::{is_word, skip_group, skip_literal_or_char, skip_trivia};

    pub(super) fn find_header_word(
        text: &dyn Text,
        start: usize,
        targets: &[&str],
    ) -> Option<usize> {
        find_header_word_index(text, start, targets).map(|(end, _)| end)
    }

    /// The end of the first target among the header's words, and which one.
    pub(super) fn find_header_word_index(
        text: &dyn Text,
        start: usize,
        targets: &[&str],
    ) -> Option<(usize, usize)> {
        let mut at = start;
        let mut words = false;
        loop {
            at = skip_trivia(text, at)?;
            let c = text.get(at)?;
            if c == '[' && !words {
                at = skip_group(text, at)?;
                continue;
            }
            if !is_word(c) && c != '@' {
                return None;
            }
            words = true;
            if !is_ascii_word(c) {
                at += c.len_utf8();
                continue;
            }
            let word = at;
            while text.get(at).is_some_and(is_ascii_word) {
                at += 1;
            }
            if let Some(found) = targets
                .iter()
                .position(|target| is_text(text, word, at, target))
            {
                return Some((at, found));
            }
        }
    }

    pub(super) fn find_pattern_combinator(text: &dyn Text, start: usize) -> Option<usize> {
        let mut at = start;
        loop {
            at = skip_trivia(text, at)?;
            let c = text.get(at)?;
            let next = text.get(at + 1);
            match c {
                '(' | '[' | '{' => at = skip_group(text, at)?,
                ')' | ']' | '}' | ';' | '=' => return None,
                ':' if next == Some(':') => at += 2,
                ':' => return None,
                '!' if next == Some('=') => return None,
                '<' | '>' if next == Some('=') => at += 2,
                '!' | '<' | '>' => at += 1,
                '&' | '|' | '?' if next == Some(c) => return None,
                '&' | '|' | '?' => at += 1,
                _ if is_ascii_word(c) => {
                    let word = at;
                    while text.get(at).is_some_and(is_ascii_word) {
                        at += 1;
                    }
                    if is_text(text, word, at, "and") || is_text(text, word, at, "or") {
                        return Some(at);
                    }
                }
                _ => at = skip_literal_or_char(text, at, c)?,
            }
        }
    }

    pub(super) fn find_params(text: &dyn Text, start: usize) -> Option<usize> {
        let mut at = start;
        loop {
            at = skip_trivia(text, at)?;
            let c = text.get(at)?;
            match c {
                '(' | '[' | '{' => at = skip_group(text, at)?,
                ')' | ']' | '}' => return None,
                _ if is_ascii_word(c) => {
                    let word = at;
                    while text.get(at).is_some_and(is_ascii_word) {
                        at += 1;
                    }
                    if is_text(text, word, at, "params") {
                        return Some(at);
                    }
                }
                _ => at = skip_literal_or_char(text, at, c)?,
            }
        }
    }

    fn is_ascii_word(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_'
    }

    fn is_text(text: &dyn Text, start: usize, end: usize, word: &str) -> bool {
        word.len() == end - start
            && word
                .bytes()
                .enumerate()
                .all(|(i, b)| text.get(start + i) == Some(b as char))
    }

    #[cfg(test)]
    mod tests {
        use super::super::{
            csharp_async_modifier, csharp_class_keyword, csharp_constant_case_label,
            csharp_enum_keyword, csharp_params_keyword, csharp_pattern_combinator,
            csharp_record_keyword, csharp_struct_keyword, csharp_type_keyword,
        };

        #[test]
        fn each_kind_accepts_only_its_own_first_keyword() {
            let class = "[A(\"struct\")] public sealed class D { }";
            assert_eq!(ends(csharp_class_keyword, class), Some(class.len() - 6));
            assert_eq!(ends(csharp_struct_keyword, class), None);
            let record = "public readonly record struct P(int X);";
            assert_eq!(ends(csharp_record_keyword, record), Some(22));
            assert_eq!(ends(csharp_struct_keyword, record), None);
            assert_eq!(ends(csharp_enum_keyword, "enum E { }"), Some(4));
            assert_eq!(ends(csharp_class_keyword, "enum E { }"), None);
            assert_eq!(ends(csharp_class_keyword, "public int X;"), None);
        }

        #[test]
        fn finds_params_at_the_level_of_the_list() {
            for source in [
                "params int[] xs)",
                "int a, [B(\")\")] params int[] xs)",
                "string s = \")\", params object[] xs)",
                "char c = ')', params object[] xs)",
                "string s = @\")\"\"\", params object[] xs)",
                "string s = $\"{(1)})\", params object[] xs)",
                "int a /* ) */, params int[] xs)",
                "int i, params int[] rest]",
            ] {
                let end = source.find("params").unwrap() + 6;
                assert_eq!(ends(csharp_params_keyword, source), Some(end), "{source}");
            }
            for source in [
                ")",
                "int a, int b)",
                "int b, string s = \"params\")",
                "[Params] int a)",
                "int paramsCount)",
                "Func<int> f = () => { params; })",
                "int a",
            ] {
                assert_eq!(ends(csharp_params_keyword, source), None, "{source}");
            }
        }

        #[test]
        fn finds_a_combinator_at_the_level_of_the_pattern() {
            for source in [
                "A or B",
                "System.Collections.Generic.Dictionary<int, string> or null",
                ">= 1 and <= 9",
                "> 1 >> 2 and < 3",
                "{ P: 1 } or null",
                "global::A.B or C",
                "A.B(1) and C",
                "\")\" or \";\"",
                "':' or '='",
                "A /* ; */ or B",
                "!true or false",
                "when or B",
            ] {
                let end = source
                    .rfind(" or")
                    .or_else(|| source.rfind(" and"))
                    .unwrap();
                let end = end
                    + 1
                    + if source[end + 1..].starts_with("or") {
                        2
                    } else {
                        3
                    };
                assert_eq!(
                    ends(csharp_pattern_combinator, source),
                    Some(end),
                    "{source}"
                );
            }
            for source in [
                "A;",
                "A a ? a : null;",
                "A && b",
                "A == b",
                "A != b",
                "A ?? b or c",
                "A => b or c",
                "A = b or c",
                "A) or B",
                "A",
            ] {
                assert_eq!(ends(csharp_pattern_combinator, source), None, "{source}");
            }
        }

        #[test]
        fn accepts_only_case_labels_that_are_plain_dotted_names() {
            // The scan ends just after the label's own colon.
            for (source, label) in [
                ("case A: break;", "case A:"),
                ("case A.B.C: break;", "case A.B.C:"),
                (
                    "case A /* : */ . B // x\n : break;",
                    "case A /* : */ . B // x\n :",
                ),
                ("case _A1.B_2: case C:", "case _A1.B_2:"),
            ] {
                assert_eq!(
                    ends(csharp_constant_case_label, source),
                    Some(label.len()),
                    "{source}"
                );
            }
            for source in [
                "case int:",
                "case string:",
                "case A.B x:",
                "case var x:",
                "case A when b:",
                "case A or B:",
                "case not null:",
                "case > 5:",
                "case A.B { }:",
                "case A.B():",
                "case (1, 2):",
                "case [1, ..]:",
                "case @int:",
                "case 1:",
                "case global::A:",
                "case A::B:",
                "case A<int>.B:",
                "case A.int:",
                "case _:",
                "caseA:",
                "default:",
                "case A",
            ] {
                assert_eq!(ends(csharp_constant_case_label, source), None, "{source}");
            }
        }

        fn ends(find: fn(&dyn super::Text, usize) -> Option<usize>, source: &str) -> Option<usize> {
            find(&source, 0)
        }

        #[test]
        fn finds_the_type_keyword_after_every_header_form() {
            for (source, keyword) in [
                ("class D { }", "class"),
                ("[A] public class D { }", "class"),
                (
                    "[A(\"]\")] [B(typeof(int[]))] internal sealed partial class D<T> { }",
                    "class",
                ),
                (
                    "[A(\"int x;\")] /* struct */ new public static class D { }",
                    "class",
                ),
                ("[A] // [\n public class D { }", "class"),
                ("[A('[')] public class D { }", "class"),
                ("[A(@\"]\"\"\")] public class D { }", "class"),
                ("[A(\"\"\" ] \"\"\")] public class D { }", "class"),
                ("public\u{2000}sealed\u{3000}class\u{2000}D { }", "class"),
                ("class\u{200b}C { }", "class"),
                ("@partial class C { }", "class"),
                ("public readonly ref partial struct S { }", "struct"),
                ("public interface I { }", "interface"),
                ("[Flags] internal enum E : byte { A }", "enum"),
                ("public delegate void D(int x);", "delegate"),
                ("public sealed record R(int X);", "record"),
                ("public union U(int, string);", "union"),
            ] {
                let end = source.find(keyword).unwrap() + keyword.len();
                assert_eq!(ends(csharp_type_keyword, source), Some(end), "{source}");
            }
        }

        #[test]
        fn rejects_headers_without_a_type_keyword() {
            for source in [
                "public int X;",
                "public Class Value;",
                "int classCount;",
                "int[] values;",
                "[A(\"class\")] public int X;",
                "[A] public static void M() { }",
                "public C() { }",
                "~C() { }",
                "public int this[int i] => i;",
                "System.Collections.Generic.List<int> items;",
                "public \\u0063lass D { }",
                "[A(\"]\") public class D { }",
                "/* class",
            ] {
                assert_eq!(ends(csharp_type_keyword, source), None, "{source}");
            }
        }

        #[test]
        fn finds_async_only_among_header_words() {
            assert_eq!(
                ends(csharp_async_modifier, "public async Task M() { }"),
                Some(12)
            );
            assert_eq!(
                ends(csharp_async_modifier, "[A] static async void M() { }"),
                Some(16)
            );
            assert_eq!(
                ends(csharp_async_modifier, "[A(\"async\")] public void M() { }"),
                None
            );
            assert_eq!(
                ends(csharp_async_modifier, "public Task M(async x) { }"),
                None
            );
            assert_eq!(
                ends(csharp_async_modifier, "public Task asyncM() { }"),
                None
            );
        }
    }
}

mod local_function {
    use super::Text;
    use super::lambda::{skip_group, skip_trivia};

    #[derive(Clone, Copy, PartialEq)]
    enum Last {
        Start,
        Modifier,
        TypeEnd,
        Other,
    }

    const MODIFIERS: [&str; 6] = ["static", "async", "unsafe", "extern", "ref", "readonly"];
    /// Reserved words a statement may put before a call but that cannot end a
    /// type.
    const STATEMENT_WORDS: [&str; 10] = [
        "return", "throw", "new", "case", "goto", "else", "is", "as", "in", "out",
    ];

    /// The end of the follower after a name preceded by a type, or `None`;
    /// `follows` says which characters may follow the name.
    pub(super) fn find(text: &dyn Text, start: usize, follows: fn(char) -> bool) -> Option<usize> {
        let mut at = start;
        let mut last = Last::Start;
        loop {
            at = skip_trivia(text, at)?;
            let c = text.get(at)?;
            if c >= '\u{80}' || c == '\\' || c == '#' {
                return Some(at + c.len_utf8());
            }
            if is_ascii_word(c) || c == '@' {
                let verbatim = c == '@';
                let word = if verbatim { at + 1 } else { at };
                at += 1;
                while text.get(at).is_some_and(is_ascii_word) {
                    at += 1;
                }
                if let Some(joined) = text.get(at).filter(|&j| j >= '\u{80}' || j == '\\') {
                    return Some(at + joined.len_utf8());
                }
                let next = skip_trivia(text, at)?;
                let after = text.get(next)?;
                if follows(after) && matches!(last, Last::TypeEnd | Last::Modifier) {
                    return Some(next + 1);
                }
                let modifier = !verbatim && is_one_of(text, word, at, &MODIFIERS);
                if after == '(' && !modifier {
                    return None;
                }
                last = if modifier {
                    Last::Modifier
                } else if !verbatim && is_one_of(text, word, at, &STATEMENT_WORDS) {
                    Last::Other
                } else {
                    Last::TypeEnd
                };
                at = next;
                continue;
            }
            match c {
                '(' if last == Last::TypeEnd => return None,
                '(' | '[' => {
                    at = skip_group(text, at)?;
                    last = Last::TypeEnd;
                }
                '>' | '?' | '*' => {
                    last = Last::TypeEnd;
                    at += 1;
                }
                '<' | ',' | '.' | ':' => {
                    last = Last::Other;
                    at += 1;
                }
                _ => return None,
            }
        }
    }

    fn is_ascii_word(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_'
    }

    fn is_one_of(text: &dyn Text, start: usize, end: usize, words: &[&str]) -> bool {
        words.iter().any(|word| {
            word.len() == end - start
                && word
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| text.get(start + i) == Some(b as char))
        })
    }

    #[cfg(test)]
    mod tests {
        use super::super::{
            csharp_fixed_keyword, csharp_local_function_name, csharp_variable_name,
        };

        #[test]
        fn accepts_every_variable_declaration_after_its_name() {
            for (source, name) in [
                ("int x;", "x;"),
                ("int x = 1, y;", "x ="),
                ("var x = G();", "x ="),
                ("List<int> items = new();", "items ="),
                ("Dictionary<int, (string a, int b)> map = null;", "map ="),
                ("(int, int) pair = (1, 2);", "pair ="),
                ("(int a, string b)? pair = null;", "pair ="),
                ("int[,][] grid = null;", "grid ="),
                ("int* p = null;", "p ="),
                ("delegate*<int, void> f = null;", "f ="),
                ("global::System.Int32 n = 0;", "n ="),
                ("@return value = null;", "value ="),
                ("A<B>.C value = null;", "value ="),
                ("int /* c */ x /* d */ = 1;", "="),
            ] {
                let end = csharp_variable_name(&source, 0).expect(source);
                assert_eq!(end, source.find(name).unwrap() + name.len(), "{source}");
            }
            for source in ["int\u{2000}x = 1;", "in\\u0074 x = 1;"] {
                assert!(csharp_variable_name(&source, 0).is_some(), "{source}");
            }
        }

        #[test]
        fn rejects_statements_without_a_declared_name() {
            for source in [
                "G();",
                "a.B(c);",
                "x = 1;",
                "a.b = c;",
                "a[0] = G();",
                "x++;",
                "return;",
                "return x;",
                "throw e;",
                "var (a, b) = (1, 2);",
                "(a, b) = (1, 2);",
                "if (a) G();",
                "break;",
            ] {
                assert_eq!(csharp_variable_name(&source, 0), None, "{source}");
            }
        }

        #[test]
        fn accepts_every_local_function_header_at_its_name() {
            for (source, name) in [
                ("int F() => 1;", "F("),
                ("void F<T>() where T : new() { }", "F<"),
                ("static int F(int x) => x;", "F("),
                ("static (int, int) F() => (1, 2);", "F("),
                ("(int a, string b) F() => default;", "F("),
                ("(int, int)? F() => null;", "F("),
                ("async Task F() { await G(); }", "F("),
                ("static async Task<(int, int)> F() => default;", "F("),
                ("ref int F(ref int x) => ref x;", "F("),
                ("ref readonly int F(in int x) => ref x;", "F("),
                ("static ref (int, int) F(ref (int, int) x) => ref x;", "F("),
                ("List<Func<int>> F() => null;", "F("),
                ("Dictionary<int, (string a, int b)> F() => null;", "F("),
                ("int[] F() => null;", "F("),
                ("int[,][] F() => null;", "F("),
                ("int? F() => null;", "F("),
                ("unsafe int* F() => null;", "F("),
                ("unsafe delegate*<int, void> F() => null;", "F("),
                ("global::System.Int32 F() => 0;", "F("),
                ("@return F() => null;", "F("),
                ("static extern int F();", "F("),
                ("A<B>.C F() => null;", "F("),
                ("int /* c */ F /* d */ () => 1;", "("),
            ] {
                // A modifier before a word and '(' or '<' accepts there already, as
                // at `Task<` after `async`.
                let end = csharp_local_function_name(&source, 0).expect(source);
                assert!(end <= source.find(name).unwrap() + name.len(), "{source}");
            }
            // Non-ASCII and escapes end the scan with acceptance.
            for source in [
                "int\u{2000}F() => 1;",
                "in\\u0074 F() => 1;",
                "#if X\nint F() => 1;",
            ] {
                assert!(csharp_local_function_name(&source, 0).is_some(), "{source}");
            }
        }

        #[test]
        fn rejects_statements_that_are_not_local_functions() {
            for source in [
                "G();",
                "a.B(c);",
                "a.B<int>(c => { return c; });",
                "var x = G();",
                "int x = 1, y;",
                "var (a, b) = (1, 2);",
                "return;",
                "return G(x);",
                "throw new Exception();",
                "yield return G(x);",
                "if (a) G();",
                "x++;",
                "(a as B).C();",
                "a?.B();",
                "a[0] = G();",
                "using (var d = G()) { }",
                "List<int> items = new();",
                "\"a\".G();",
                "",
            ] {
                assert_eq!(csharp_local_function_name(&source, 0), None, "{source}");
            }
        }

        #[test]
        fn rejects_a_call_before_reading_its_arguments() {
            // The scan stops at the '(' after a name that cannot follow a type.
            let source = "a.B(\"unclosed";
            assert_eq!(csharp_local_function_name(&source, 0), None);
        }

        #[test]
        fn finds_fixed_only_among_header_words() {
            assert_eq!(csharp_fixed_keyword(&"public fixed int B[4];", 0), Some(12));
            assert_eq!(
                csharp_fixed_keyword(&"[A(\"]\")] unsafe fixed char B[8];", 0),
                Some(21)
            );
            assert_eq!(csharp_fixed_keyword(&"public int fixedCount;", 0), None);
            assert_eq!(
                csharp_fixed_keyword(&"[A(\"fixed\")] public int X;", 0),
                None
            );
        }
    }
}
