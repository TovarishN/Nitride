//! C# preprocessing for the `csharpN` trivia policies: a port of CSNitrogen's
//! `ConditionalPreprocessor`, `DirectiveScanner` and the diagnostics of its
//! `DirectiveEffects`.
//!
//! CSNitrogen's parser does not see directives. It preprocesses first: every
//! directive line and every line of an inactive conditional section becomes
//! spaces, and the grammar parses that masked text. Nitride does the same for
//! a language whose trivia policy is [`TriviaPolicy::CSharp`], so directives
//! and inactive sections act as trivia, as they are in Roslyn's trees. The
//! masked text keeps every byte offset: a masked character becomes as many
//! spaces as it has UTF-8 bytes.
//!
//! Not ported: `#line` mappings and their diagnostics, `#pragma` warnings,
//! and the historical Unicode tables of the C# 1–4 profiles (identifier and
//! whitespace classes here are Unicode's current ones).
//!
//! [`TriviaPolicy::CSharp`]: crate::TriviaPolicy::CSharp
use crate::Diagnostic;

/// The category of every preprocessing diagnostic.
pub const CATEGORY: &str = "preprocessing";

/// A preprocessed source.
#[derive(Debug, Default)]
pub struct Preprocessed {
    /// The source with every directive line and inactive section replaced by
    /// spaces, byte for byte; `None` when nothing was masked.
    pub masked: Option<String>,
    pub directives: Vec<Directive>,
    /// The masked lines of inactive sections, without their line breaks.
    pub inactive: Vec<[u32; 2]>,
    /// Error diagnostics, in source order of discovery.
    pub diagnostics: Vec<Diagnostic>,
}

impl Preprocessed {
    /// The text to parse: the masked source, or `source` when unchanged.
    pub fn text<'a>(&'a self, source: &'a str) -> &'a str {
        self.masked.as_deref().unwrap_or(source)
    }
}

/// One directive: `#` up to the end of its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    /// The directive name (`if`, `region`, ...), or `:`/`!` for a file-based
    /// program directive.
    pub kind: String,
    pub span: [u32; 2],
    /// Whether it lies in an active section.
    pub active: bool,
}

/// What `trivia` preprocesses `source` to, if it preprocesses at all.
pub fn for_trivia(
    trivia: crate::TriviaPolicy,
    source: &str,
    symbols: &[&str],
) -> Option<Preprocessed> {
    match trivia {
        crate::TriviaPolicy::CSharp(major) => Some(csharp(source, major, symbols)),
        _ => None,
    }
}

/// Preprocesses `source` as C# version `major` with the conditional
/// `symbols` defined.
pub fn csharp(source: &str, major: u8, symbols: &[&str]) -> Preprocessed {
    // Every directive starts with '#'.
    if !source.contains('#') && !(major <= 6 && source.ends_with('\u{1a}')) {
        return Preprocessed::default();
    }
    Preprocessor::new(source, major, symbols).run()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Normal,
    BlockComment,
    RegularString,
    VerbatimString,
    Character,
    DelimitedString,
}

#[derive(Clone, Copy)]
struct Line {
    start: usize,
    /// The end of the line's text, before its line break.
    end: usize,
}

struct Record {
    kind: String,
    argument: std::ops::Range<usize>,
    span: [usize; 2],
    active: bool,
}

struct Branch {
    parent: bool,
    matched: bool,
    active: bool,
    else_: bool,
    start: usize,
}

struct Preprocessor<'a> {
    source: &'a str,
    major: u8,
    symbols: std::collections::HashSet<String>,
    masked: Option<Vec<u8>>,
    // DirectiveScanner state.
    state: State,
    delimited_end: usize,
    saw_token: bool,
    historical_whitespace: Vec<usize>,
    // DirectiveEffects state: open regions' conditional depth and start.
    regions: Vec<(usize, usize)>,
    out: Preprocessed,
}

fn is_newline(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Whether `byte` is a token character that starts no literal, comment or
/// directive, so a line's scan can pass it without looking further.
fn plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'_' | b'.'
                | b','
                | b';'
                | b':'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'<'
                | b'>'
                | b'='
                | b'+'
                | b'-'
                | b'*'
                | b'&'
                | b'|'
                | b'!'
                | b'?'
        )
}

fn is_identifier_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

/// Unicode's identifier continue classes, approximated: letters, digits,
/// marks, connector punctuation and the two joiners.
fn is_identifier_part(c: char) -> bool {
    c == '_'
        || c.is_alphanumeric()
        || matches!(c, '\u{200c}' | '\u{200d}' | '\u{203f}' | '\u{2040}')
        || ('\u{300}'..='\u{36f}').contains(&c)
}

/// A conditional symbol with its `\u` escapes decoded, or `None` when `value`
/// is not one.
fn conditional_symbol(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let width = match chars.next()? {
            'u' => 4,
            'U' => 8,
            _ => return None,
        };
        let mut code = 0u32;
        for _ in 0..width {
            code = code * 16 + chars.next()?.to_digit(16)?;
        }
        out.push(char::from_u32(code)?);
    }
    let mut decoded = out.chars();
    (decoded.next().is_some_and(is_identifier_start) && decoded.all(is_identifier_part))
        .then_some(out)
}

impl<'a> Preprocessor<'a> {
    fn new(source: &'a str, major: u8, symbols: &[&str]) -> Self {
        let mut preprocessor = Self {
            source,
            major,
            symbols: Default::default(),
            masked: None,
            state: State::Normal,
            delimited_end: 0,
            saw_token: false,
            historical_whitespace: Vec::new(),
            regions: Vec::new(),
            out: Preprocessed::default(),
        };
        for symbol in symbols {
            match conditional_symbol(symbol) {
                Some(name) => {
                    preprocessor.symbols.insert(name);
                }
                None => preprocessor.error([0, 0], "Invalid supplied conditional symbol."),
            }
        }
        preprocessor
    }

    fn error(&mut self, span: [usize; 2], message: impl Into<String>) {
        self.out.diagnostics.push(Diagnostic::new(
            CATEGORY,
            [span[0] as u32, span[1] as u32],
            message,
        ));
    }

    fn char_at(&self, at: usize) -> char {
        self.source[at..].chars().next().unwrap_or('\0')
    }
    fn byte_at(&self, at: usize) -> u8 {
        self.source.as_bytes().get(at).copied().unwrap_or(0)
    }

    fn mask(&mut self, range: std::ops::Range<usize>) {
        if range.is_empty() {
            return;
        }
        let masked = self
            .masked
            .get_or_insert_with(|| self.source.as_bytes().to_vec());
        masked[range].fill(b' ');
    }

    fn directive_whitespace(&self, c: char) -> bool {
        if self.major >= 10 {
            c.is_whitespace() || matches!(c, '\u{1a}' | '\u{feff}')
        } else {
            c.is_whitespace() && !is_newline(c)
        }
    }

    fn lines(&self) -> Vec<Line> {
        let bytes = self.source.as_bytes();
        let mut lines = Vec::new();
        let mut position = 0;
        loop {
            let start = position;
            while position < bytes.len() {
                let b = bytes[position];
                // U+0085, U+2028 and U+2029 start with these lead bytes.
                if b == b'\r'
                    || b == b'\n'
                    || (matches!(b, 0xc2 | 0xe2) && is_newline(self.char_at(position)))
                {
                    break;
                }
                position += 1;
            }
            let end = position;
            if position < bytes.len() {
                let c = self.char_at(position);
                position += c.len_utf8();
                if c == '\r' && bytes.get(position) == Some(&b'\n') {
                    position += 1;
                }
            }
            lines.push(Line { start, end });
            if position == end || position > bytes.len() {
                break;
            }
        }
        lines
    }

    fn run(mut self) -> Preprocessed {
        // Historical profiles read a final U+001A as whitespace.
        if self.major <= 6 && self.source.ends_with('\u{1a}') {
            let at = self.source.len() - 1;
            self.mask(at..at + 1);
        }
        let mut branches: Vec<Branch> = Vec::new();
        let mut saw_if = false;
        for line in self.lines() {
            let active = branches.last().is_none_or(|b| b.active);
            let Some(d) = self.scan_line(line, active) else {
                if !active {
                    self.mask(line.start..line.end);
                    self.out.inactive.push([line.start as u32, line.end as u32]);
                }
                continue;
            };
            self.out.directives.push(Directive {
                kind: d.kind.clone(),
                span: [d.span[0] as u32, d.span[1] as u32],
                active: d.active,
            });
            if d.kind == ":" || d.kind == "!" {
                self.mask(if d.active { d.span[0] } else { line.start }..line.end);
                if d.active {
                    // Nitride parses ordinary programs, never file-based apps.
                    self.error(d.span, "This directive requires file-based app mode.");
                    if self.saw_token {
                        self.error(
                            d.span,
                            "File-based app directives must precede source tokens.",
                        );
                    }
                    if saw_if {
                        self.error(
                            d.span,
                            "File-based app directives must precede any #if directive.",
                        );
                    }
                }
                continue;
            }
            self.mask(line.start..line.end);
            let argument = without_comment(&self.source[d.argument.clone()]).to_owned();
            let depth = branches.len();
            match d.kind.as_str() {
                "if" => {
                    saw_if = true;
                    let condition = self.condition(&d);
                    branches.push(Branch {
                        parent: active,
                        matched: condition,
                        active: active && condition,
                        else_: false,
                        start: d.span[0],
                    });
                }
                "elif" => {
                    self.conditional_boundary(&d, depth);
                    let condition = self.condition(&d);
                    let Some(branch) = branches.last_mut() else {
                        self.error(d.span, "Unmatched #elif.");
                        continue;
                    };
                    let after_else = branch.else_;
                    branch.active = branch.parent && !branch.matched && condition && !branch.else_;
                    branch.matched |= condition;
                    if after_else {
                        self.error(d.span, "#elif cannot follow #else.");
                    }
                }
                "else" => {
                    self.conditional_boundary(&d, depth);
                    if !argument.is_empty() {
                        self.error(d.span, "Unexpected text after #else.");
                    }
                    let Some(branch) = branches.last_mut() else {
                        self.error(d.span, "Unmatched #else.");
                        continue;
                    };
                    let duplicate = branch.else_;
                    branch.active = branch.parent && !branch.matched && !branch.else_;
                    branch.else_ = true;
                    branch.matched = true;
                    if duplicate {
                        self.error(d.span, "Duplicate #else.");
                    }
                }
                "endif" => {
                    self.conditional_boundary(&d, depth);
                    if !argument.is_empty() {
                        self.error(d.span, "Unexpected text after #endif.");
                    }
                    if branches.pop().is_none() {
                        self.error(d.span, "Unmatched #endif.");
                    }
                }
                "define" | "undef" => match conditional_symbol(&argument) {
                    None => self.error(d.span, "Invalid conditional symbol."),
                    Some(_) if active && self.saw_token => {
                        self.error(d.span, "#define and #undef must precede source tokens.")
                    }
                    Some(name) if active => {
                        if d.kind == "define" {
                            self.symbols.insert(name);
                        } else {
                            self.symbols.remove(&name);
                        }
                    }
                    Some(_) => {}
                },
                _ => self.effect(&d, &argument, depth),
            }
        }
        for at in std::mem::take(&mut self.historical_whitespace) {
            let width = self.char_at(at).len_utf8();
            self.mask(at..at + width);
        }
        if !matches!(self.state, State::Normal | State::DelimitedString) {
            self.error(
                [self.source.len(), self.source.len()],
                "Unterminated string, character, or block comment.",
            );
        }
        for (_, start) in std::mem::take(&mut self.regions) {
            self.error([start, start], "Expected #endregion.");
        }
        for branch in branches {
            self.error([branch.start, branch.start], "Expected #endif.");
        }
        let mut out = self.out;
        out.masked = self
            .masked
            .map(|bytes| String::from_utf8(bytes).expect("masking replaces whole characters"));
        out
    }

    fn condition(&mut self, d: &Record) -> bool {
        let text = &self.source[d.argument.clone()];
        let mut parser = Condition {
            text: without_comment(text),
            symbols: &self.symbols,
            major: self.major,
            position: 0,
            depth: 0,
        };
        let result = parser.or().and_then(|value| {
            parser.skip();
            if parser.position == parser.text.len() {
                Ok(value)
            } else {
                Err("Unexpected directive expression text.")
            }
        });
        match result {
            Ok(value) => value,
            Err(message) => {
                let at = d.argument.start + parser.position;
                self.error([at, at], message);
                false
            }
        }
    }

    fn conditional_boundary(&mut self, d: &Record, depth: usize) {
        if self
            .regions
            .last()
            .is_some_and(|(region, _)| *region >= depth)
        {
            self.error(d.span, "A region cannot cross conditional sections.");
        }
    }

    /// The diagnostics of `DirectiveEffects.Apply`.
    fn effect(&mut self, d: &Record, argument: &str, depth: usize) {
        let later = |this: &mut Self, minimum: u8| {
            if this.major < minimum {
                this.error(d.span, format!("Directive requires C# {minimum}."));
            }
        };
        match d.kind.as_str() {
            "region" => self.regions.push((depth, d.span[0])),
            "endregion" => {
                if self
                    .regions
                    .last()
                    .is_some_and(|(region, _)| *region == depth)
                {
                    self.regions.pop();
                } else {
                    self.error(d.span, "Unmatched or overlapping #endregion.");
                }
            }
            "error" => {
                if d.active {
                    let message = self.source[d.argument.clone()].trim().to_owned();
                    self.error(d.span, message);
                }
            }
            "warning" | "line" => {}
            "nullable" => {
                if self.major < 8 {
                    if d.active || self.major <= 6 {
                        later(self, 8);
                    }
                } else if d.active {
                    let (action, target) = argument
                        .split_once(char::is_whitespace)
                        .map_or((argument, ""), |(a, t)| (a, t.trim()));
                    if !matches!(action, "enable" | "disable" | "restore")
                        || !matches!(target, "" | "annotations" | "warnings")
                    {
                        self.error(
                            d.span,
                            "Expected enable, disable or restore, optionally followed by annotations or warnings.",
                        );
                    }
                }
            }
            "pragma" => {
                if self.major < 2 && (d.active || self.major <= 6) {
                    later(self, 2);
                }
            }
            "" if self.major < 14 && self.source[d.argument.clone()].starts_with(':') => {
                if d.active || self.major <= 6 {
                    later(self, 14);
                }
            }
            _ => self.error(d.span, "Unknown preprocessing directive."),
        }
    }

    /// `DirectiveScanner.ScanLine`: the directive the line holds, tracking
    /// the lexical state that carries across lines.
    fn scan_line(&mut self, line: Line, active: bool) -> Option<Record> {
        let mut prefix = true;
        if !active {
            self.state = State::Normal;
        }
        let mut i = line.start;
        while i < line.end {
            let c = self.char_at(i);
            let width = c.len_utf8();
            if !active {
                if self.directive_whitespace(c) || (i == 0 && c == '\u{feff}') {
                    i += width;
                    continue;
                }
                return (c == '#').then(|| self.read_directive(i, line, false));
            }
            match self.state {
                State::BlockComment => {
                    prefix = false;
                    if c == '*' && i + 1 < line.end && self.byte_at(i + 1) == b'/' {
                        self.state = State::Normal;
                        i += 2;
                    } else {
                        i += width;
                    }
                    continue;
                }
                State::DelimitedString => {
                    prefix = false;
                    if self.delimited_end > line.end {
                        return None;
                    }
                    i = self.delimited_end;
                    self.state = State::Normal;
                    continue;
                }
                State::VerbatimString => {
                    prefix = false;
                    if c == '"' {
                        if i + 1 < line.end && self.byte_at(i + 1) == b'"' {
                            i += 1;
                        } else {
                            self.state = State::Normal;
                        }
                    }
                    i += width;
                    continue;
                }
                State::RegularString | State::Character => {
                    prefix = false;
                    if c == '\\' {
                        i += 1;
                        if i < line.end {
                            i += self.char_at(i).len_utf8();
                        }
                        continue;
                    }
                    let quote = if self.state == State::RegularString {
                        '"'
                    } else {
                        '\''
                    };
                    if c == quote {
                        self.state = State::Normal;
                    }
                    i += width;
                    continue;
                }
                State::Normal => {
                    let run = self.source.as_bytes()[i..line.end]
                        .iter()
                        .take_while(|&&byte| plain(byte))
                        .count();
                    if run != 0 {
                        prefix = false;
                        self.saw_token = true;
                        i += run;
                        continue;
                    }
                }
            }
            if self.directive_whitespace(c) || (i == 0 && c == '\u{feff}') {
                if self.major <= 3 && !c.is_whitespace() && c != '\u{feff}' {
                    self.historical_whitespace.push(i);
                }
                i += width;
                continue;
            }
            if c == '#' {
                if !prefix {
                    self.error(
                        [i, i + 1],
                        "A directive must be the first non-whitespace item on its line.",
                    );
                }
                return Some(self.read_directive(i, line, true));
            }
            prefix = false;
            if c == '/' && i + 1 < line.end {
                match self.byte_at(i + 1) {
                    b'/' => return None,
                    b'*' => {
                        self.state = State::BlockComment;
                        i += 2;
                        continue;
                    }
                    _ => {}
                }
            }
            self.saw_token = true;
            if self.major >= 8
                && let Some((end, _)) =
                    crate::boundary::csharp_literal_end(self.source, i, line.end, self.major >= 11)
            {
                if end > line.end {
                    self.delimited_end = end;
                    self.state = State::DelimitedString;
                    return None;
                }
                i = end;
                continue;
            }
            if c == '@' && i + 1 < line.end && self.byte_at(i + 1) == b'"' {
                self.state = State::VerbatimString;
                i += 2;
                continue;
            }
            if c == '"' {
                self.state = State::RegularString;
            } else if c == '\'' {
                self.state = State::Character;
            }
            i += width;
        }
        // The grammar reports an unterminated string or character itself.
        if matches!(self.state, State::RegularString | State::Character) {
            self.state = State::Normal;
        }
        None
    }

    fn read_directive(&mut self, hash: usize, line: Line, active: bool) -> Record {
        let mut i = hash + 1;
        let file_directives = self.major >= 14;
        if file_directives && i < line.end && matches!(self.byte_at(i), b':' | b'!') {
            return Record {
                kind: (self.byte_at(i) as char).to_string(),
                argument: i + 1..line.end,
                span: [hash, line.end],
                active,
            };
        }
        while i < line.end && self.directive_whitespace(self.char_at(i)) {
            i += self.char_at(i).len_utf8();
        }
        let start = i;
        while i < line.end {
            let c = self.char_at(i);
            // Outside C# 7, a UTF-16 surrogate pair ends the name.
            if (c as u32 > 0xffff && self.major != 7) || !(c == '\\' || is_identifier_part(c)) {
                break;
            }
            i += c.len_utf8();
        }
        let kind = self.source[start..i].to_owned();
        let separated = i < line.end && self.directive_whitespace(self.char_at(i));
        if self.major <= 6 || kind == "pragma" && self.major >= 2 {
            let requires = matches!(kind.as_str(), "if" | "elif" | "define" | "undef" | "line")
                || kind == "pragma" && i < line.end;
            let message = matches!(kind.as_str(), "error" | "warning" | "region" | "endregion");
            if !separated && (requires || (message && i < line.end)) {
                self.error(
                    [i, i],
                    "Whitespace is required before this directive argument.",
                );
            }
        }
        while i < line.end && self.directive_whitespace(self.char_at(i)) {
            i += self.char_at(i).len_utf8();
        }
        Record {
            kind,
            argument: i..line.end,
            span: [hash, line.end],
            active,
        }
    }
}

/// A directive argument without its `//` comment, trimmed.
fn without_comment(value: &str) -> &str {
    let bytes = value.as_bytes();
    let mut quoted = false;
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'"' {
            quoted = !quoted;
        }
        if !quoted && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            return value[..i].trim();
        }
    }
    value.trim()
}

/// `ConditionalExpression`: `||`, `&&`, `==`/`!=`, `!`, parentheses,
/// symbols and boolean literals.
struct Condition<'t> {
    text: &'t str,
    symbols: &'t std::collections::HashSet<String>,
    major: u8,
    position: usize,
    depth: u32,
}

type Evaluated = Result<bool, &'static str>;

impl Condition<'_> {
    fn skip(&mut self) {
        while let Some(c) = self.text[self.position..].chars().next() {
            if !c.is_whitespace() {
                break;
            }
            self.position += c.len_utf8();
        }
    }
    fn matches(&mut self, token: &str) -> bool {
        self.skip();
        if self.text[self.position..].starts_with(token) {
            self.position += token.len();
            true
        } else {
            false
        }
    }
    fn or(&mut self) -> Evaluated {
        let mut value = self.and()?;
        while self.matches("||") {
            value |= self.and()?;
        }
        Ok(value)
    }
    fn and(&mut self) -> Evaluated {
        let mut value = self.equality()?;
        while self.matches("&&") {
            value &= self.equality()?;
        }
        Ok(value)
    }
    fn equality(&mut self) -> Evaluated {
        let mut value = self.unary()?;
        loop {
            if self.matches("==") {
                value = value == self.unary()?;
            } else if self.matches("!=") {
                value = value != self.unary()?;
            } else {
                return Ok(value);
            }
        }
    }
    fn unary(&mut self) -> Evaluated {
        self.depth += 1;
        let result = self.unary_inner();
        self.depth -= 1;
        result
    }
    fn unary_inner(&mut self) -> Evaluated {
        if self.depth > 256 {
            return Err("Directive expression nesting exceeds 256.");
        }
        if self.matches("!") {
            return Ok(!self.unary()?);
        }
        if self.matches("(") {
            let value = self.or()?;
            if !self.matches(")") {
                return Err("Expected ')'.");
            }
            return Ok(value);
        }
        self.skip();
        let start = self.position;
        while let Some(c) = self.text[self.position..].chars().next() {
            if c.is_whitespace() || "!&|=()".contains(c) {
                break;
            }
            self.position += c.len_utf8();
        }
        let token = &self.text[start..self.position];
        match token {
            "true" => return Ok(true),
            "false" => return Ok(false),
            _ => {}
        }
        let Some(name) = conditional_symbol(token) else {
            self.position = start;
            return Err("Expected a conditional symbol or boolean literal.");
        };
        // Current compilers read escaped boolean spellings as literals.
        if self.major > 5 {
            match name.as_str() {
                "true" => return Ok(true),
                "false" => return Ok(false),
                _ => {}
            }
        }
        Ok(self.symbols.contains(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::csharp;

    fn masked(source: &str) -> String {
        let result = csharp(source, 15, &[]);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        result.text(source).to_owned()
    }

    #[test]
    fn masks_directives_and_inactive_sections_keeping_offsets() {
        let source = "#region R\nclass A {}\n#if DEBUG\nclass B { é }\n#else\nclass C {}\n#endif\n#endregion\n";
        let expected: String = source
            .split_inclusive('\n')
            .map(|line| {
                if line.starts_with("class A") || line.starts_with("class C") {
                    line.to_owned()
                } else {
                    " ".repeat(line.len() - 1) + "\n"
                }
            })
            .collect();
        assert_eq!(masked(source), expected);
    }

    #[test]
    fn evaluates_conditions_with_defines() {
        let source = "#define X\n#if X && !(Y || false)\nA\n#elif true\nB\n#endif\n";
        let text = masked(source);
        assert!(text.contains('A') && !text.contains('B'));
    }

    #[test]
    fn ignores_hashes_inside_strings_and_comments() {
        let source = "var s = @\"\n#if X\n\";\n/*\n#endif\n*/\nvar r = \"\"\"\n#if\n\"\"\";\n";
        assert_eq!(masked(source), source);
    }

    #[test]
    fn reports_structural_errors() {
        let result = csharp("#if A\nclass C {}\n", 15, &[]);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].message, "Expected #endif.");
        let result = csharp("#endif\n#region\n", 15, &[]);
        let messages: Vec<_> = result
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(messages, ["Unmatched #endif.", "Expected #endregion."]);
    }

    #[test]
    fn skips_nothing_without_a_hash() {
        let result = csharp("class C {}", 15, &[]);
        assert!(result.masked.is_none() && result.directives.is_empty());
    }
}
