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

    /// Stands for a byte inside a multi-byte character.
    const INSIDE: char = '\u{1}';

    struct Scanner<'a> {
        source: &'a str,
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

    fn is_newline(c: char) -> bool {
        matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
    }

    impl Scanner<'_> {
        fn get(&self, at: usize) -> Option<char> {
            if at >= self.source.len() {
                return None;
            }
            if !self.source.is_char_boundary(at) {
                return Some(INSIDE);
            }
            self.source[at..].chars().next()
        }
        fn read(&self, at: usize) -> char {
            self.get(at).unwrap_or('\0')
        }
        fn run_end(&self, mut at: usize, character: u8) -> usize {
            while self.source.as_bytes().get(at) == Some(&character) {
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
