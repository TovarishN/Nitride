//! UTF-8 source snapshots sharing bounded immutable buffers and balanced paths.
use super::sequence::{Measured, Sequence};
use crate::Diagnostic;
use std::{borrow::Cow, collections::HashMap, sync::Arc};

#[derive(Debug, Clone)]
pub struct TextEdit {
    pub range: [u32; 2],
    pub replacement: String,
}
#[derive(Clone)]
struct Piece {
    buffer: Arc<str>,
    start: u32,
    end: u32,
}
impl Measured for Piece {
    fn width(&self) -> u64 {
        u64::from(self.end - self.start)
    }
}
impl Piece {
    fn text(&self) -> &str {
        &self.buffer[self.start as usize..self.end as usize]
    }
}
#[derive(Clone, Default)]
pub struct SourceText {
    pieces: Sequence<Piece>,
}
const CHUNK: usize = 64 * 1024;
fn invalid() -> Diagnostic {
    Diagnostic::new("edit", [0, 0], "invalid UTF-8 byte range")
}
impl SourceText {
    pub fn new(source: &str) -> Result<Self, Diagnostic> {
        if source.len() > u32::MAX as usize {
            return Err(Diagnostic::new(
                "limit",
                [0, 0],
                "source exceeds 32-bit span capacity",
            ));
        }
        let mut pieces = Vec::new();
        let mut start = 0;
        while start < source.len() {
            let mut end = (start + CHUNK).min(source.len());
            while !source.is_char_boundary(end) {
                end -= 1;
            }
            pieces.push(Piece {
                buffer: Arc::from(&source[start..end]),
                start: 0,
                end: (end - start) as u32,
            });
            start = end;
        }
        Ok(Self {
            pieces: Sequence::from_vec(pieces),
        })
    }
    pub fn len(&self) -> u32 {
        self.pieces.width() as u32
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn boundary(&self, at: u32) -> bool {
        if at == self.len() {
            return true;
        }
        self.pieces
            .locate(u64::from(at))
            .is_some_and(|(_, p, n)| p.text().is_char_boundary(n as usize))
    }
    fn validate(&self, range: [u32; 2]) -> Result<(), Diagnostic> {
        if range[0] > range[1]
            || range[1] > self.len()
            || !self.boundary(range[0])
            || !self.boundary(range[1])
        {
            return Err(invalid());
        }
        Ok(())
    }
    pub(crate) fn valid_span(&self, span: [u32; 2]) -> bool {
        self.validate(span).is_ok()
    }
    pub fn slice(&self, range: [u32; 2]) -> Result<Cow<'_, str>, Diagnostic> {
        self.validate(range)?;
        let len = (range[1] - range[0]) as usize;
        if len == 0 {
            return Ok(Cow::Borrowed(""));
        }
        let (index, piece, offset) = self.pieces.locate(u64::from(range[0])).unwrap();
        let offset = offset as usize;
        if offset + len <= piece.text().len() {
            return Ok(Cow::Borrowed(&piece.text()[offset..offset + len]));
        }
        let mut text = String::with_capacity(len);
        let mut remaining = len;
        let mut skip = offset;
        for piece in self.pieces.iter_from(index) {
            let take = remaining.min(piece.text().len() - skip);
            text.push_str(&piece.text()[skip..skip + take]);
            remaining -= take;
            skip = 0;
            if remaining == 0 {
                break;
            }
        }
        Ok(Cow::Owned(text))
    }
    pub fn replace(&self, edit: &TextEdit) -> Result<Self, Diagnostic> {
        self.validate(edit.range)?;
        let length = u64::from(self.len()) - u64::from(edit.range[1] - edit.range[0])
            + edit.replacement.len() as u64;
        if length > u64::from(u32::MAX) {
            return Err(Diagnostic::new(
                "limit",
                edit.range,
                "source exceeds 32-bit span capacity",
            ));
        }
        let mut pieces = Vec::new();
        let start = self.pieces.locate(u64::from(edit.range[0]));
        let end = self.pieces.locate(u64::from(edit.range[1]));
        let first = start.map_or(self.pieces.len(), |(i, _, _)| i);
        if let Some((_, p, n)) = start {
            if n > 0 {
                pieces.push(Piece {
                    buffer: p.buffer.clone(),
                    start: p.start,
                    end: p.start + n as u32,
                });
            }
        }
        let inserted = Self::new(&edit.replacement)?;
        pieces.extend(inserted.pieces.iter().cloned());
        let last = match end {
            Some((i, p, n)) if n > 0 => {
                pieces.push(Piece {
                    buffer: p.buffer.clone(),
                    start: p.start + n as u32,
                    end: p.end,
                });
                i + 1
            }
            Some((i, _, _)) => i,
            None => self.pieces.len(),
        };
        Ok(Self {
            pieces: self.pieces.replace(first..last, pieces),
        })
    }
    pub fn piece_count(&self) -> usize {
        self.pieces.len()
    }
    pub(crate) fn visit_allocations(&self, visit: &mut super::memory::Visitor<'_>) {
        use super::memory::{self, Class};
        self.pieces.visit_allocations(Class::Source, visit);
        for piece in self.pieces.iter() {
            let (id, size) = memory::arc(&piece.buffer);
            visit(Class::Source, id, size);
        }
    }
    pub fn retained_buffer_bytes(&self) -> usize {
        let buffers: HashMap<_, _> = self
            .pieces
            .iter()
            .map(|p| (Arc::as_ptr(&p.buffer) as *const () as usize, p.buffer.len()))
            .collect();
        buffers.values().sum()
    }
    #[cfg(test)]
    fn shares_buffer_at(&self, other: &Self, at: u32) -> bool {
        match (
            self.pieces.locate(u64::from(at)),
            other.pieces.locate(u64::from(at)),
        ) {
            (Some((_, a, _)), Some((_, b, _))) => Arc::ptr_eq(&a.buffer, &b.buffer),
            _ => false,
        }
    }
}

/// A reader as a scan finder's [`crate::boundary::Text`]: every offset the
/// finder reads is observed, so a node is not reused after an edit there.
pub(crate) struct Tracked<'r, 'a> {
    reader: std::cell::RefCell<&'r mut Reader<'a>>,
    /// The reader's contiguous text, or nothing when it has none.
    bytes: &'a [u8],
    /// The end of the furthest ASCII read, given to the reader on drop.
    observed: std::cell::Cell<usize>,
}
impl<'r, 'a> Tracked<'r, 'a> {
    pub(crate) fn new(reader: &'r mut Reader<'a>) -> Self {
        Self {
            bytes: reader.contiguous.unwrap_or_default().as_bytes(),
            reader: std::cell::RefCell::new(reader),
            observed: std::cell::Cell::new(0),
        }
    }
    #[cold]
    fn get_slow(&self, at: usize) -> Option<char> {
        let mut reader = self.reader.borrow_mut();
        let length = reader.len();
        match reader.character(at) {
            None if at < length => Some(crate::boundary::INSIDE),
            found => found,
        }
    }
}
impl crate::boundary::Text for Tracked<'_, '_> {
    #[inline]
    fn get(&self, at: usize) -> Option<char> {
        match self.bytes.get(at) {
            Some(&byte) if byte.is_ascii() => {
                self.observed.set(self.observed.get().max(at + 1));
                Some(byte as char)
            }
            _ => self.get_slow(at),
        }
    }
    fn remember(
        &self,
        scan: crate::boundary::Remembered,
        start: usize,
        find: &dyn Fn() -> Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        let slot = scan.slot();
        if slot >= crate::boundary::Remembered::SLOTS {
            return find();
        }
        let known = self.reader.borrow().scans[slot];
        let known = match known.filter(|known| known.start == start && known.scan == scan) {
            Some(known) => known,
            None => {
                // Measure this run's reads alone, to record them again later.
                let ascii = self.observed.replace(0);
                let other = self.reader.borrow_mut().replace_observed(0);
                let found = find();
                let observed = self
                    .reader
                    .borrow_mut()
                    .replace_observed(other)
                    .max(self.observed.replace(ascii) as u64);
                let known = Scanned {
                    scan,
                    start,
                    found,
                    observed,
                };
                self.reader.borrow_mut().scans[slot] = Some(known);
                known
            }
        };
        self.reader.borrow_mut().observe(known.observed);
        known.found
    }
}
impl Drop for Tracked<'_, '_> {
    fn drop(&mut self) {
        self.reader.get_mut().observe(self.observed.get() as u64);
    }
}

/// A remembered scan: its name, start, answer and the end of its furthest read.
#[derive(Clone, Copy)]
struct Scanned {
    scan: crate::boundary::Remembered,
    start: usize,
    found: Option<(usize, usize)>,
    observed: u64,
}

/// Cached contiguous piece access keeps ordinary scanning independent of piece count.
pub(crate) struct Reader<'a> {
    source: &'a SourceText,
    cached: Option<(usize, &'a str)>,
    observed: u64,
    length: usize,
    contiguous: Option<&'a str>,
    /// The last answer remembered in each slot. The text never changes.
    scans: [Option<Scanned>; crate::boundary::Remembered::SLOTS],
}
impl<'a> Reader<'a> {
    pub(crate) fn new(source: &'a SourceText) -> Self {
        Self {
            source,
            cached: None,
            observed: 0,
            length: source.len() as usize,
            contiguous: None,
            scans: [None; crate::boundary::Remembered::SLOTS],
        }
    }
    pub(crate) fn contiguous(source: &'a SourceText, text: &'a str) -> Self {
        let mut reader = Self::new(source);
        debug_assert_eq!(reader.length, text.len());
        reader.contiguous = Some(text);
        reader
    }
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.length
    }
    pub(crate) fn contiguous_text(&self) -> Option<&'a str> {
        self.contiguous
    }
    /// The text being read.
    pub(crate) fn source(&self) -> &'a SourceText {
        self.source
    }
    pub(crate) fn observed(&self) -> u64 {
        self.observed
    }
    pub(crate) fn replace_observed(&mut self, value: u64) -> u64 {
        std::mem::replace(&mut self.observed, value)
    }
    pub(crate) fn observe(&mut self, end: u64) {
        if end > self.observed {
            self.observed = end;
        }
    }
    #[inline]
    fn window(&mut self, at: usize) -> Option<&'a str> {
        if let Some(text) = self.contiguous {
            return text.get(at..);
        }
        if let Some((start, text)) = self.cached {
            if at >= start && at < start + text.len() {
                return text.get(at - start..);
            }
        }
        let (_, piece, offset) = self.source.pieces.locate(at as u64)?;
        let start = at - offset as usize;
        let text = piece.text();
        self.cached = Some((start, text));
        text.get(offset as usize..)
    }
    /// The byte at `at` of a contiguous source, without observing it.
    #[inline]
    pub(crate) fn byte(&self, at: usize) -> Option<u8> {
        self.contiguous?.as_bytes().get(at).copied()
    }
    #[inline]
    pub(crate) fn character(&mut self, at: usize) -> Option<char> {
        let value = self.window(at).and_then(|s| s.chars().next());
        self.observe(
            (at.saturating_add(value.map_or(1, char::len_utf8))).min(self.len() + 1) as u64,
        );
        value
    }
    /// The end of the run of ASCII whitespace (as `char::is_whitespace`
    /// classifies it) from `at`, stopping by `limit`.
    pub(crate) fn ascii_whitespace_end(&mut self, at: usize, limit: usize) -> usize {
        let mut end = at;
        while end < limit {
            let Some(window) = self.window(end) else {
                break;
            };
            let run = window.as_bytes()[..window.len().min(limit - end)]
                .iter()
                .take_while(|&&b| matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r'))
                .count();
            end += run;
            if run == 0 || end < limit && run < window.len() {
                break;
            }
        }
        self.observe((end + 1).min(self.len() + 1) as u64);
        end
    }
    pub(crate) fn matches(&mut self, at: usize, text: &str) -> bool {
        self.observe(at.saturating_add(text.len()).min(self.len() + 1) as u64);
        if at > self.len() || text.len() > self.len() - at {
            return false;
        }
        if text.is_empty() {
            return true;
        }
        if let Some(rest) = self.window(at) {
            if rest.len() >= text.len() {
                return rest.starts_with(text);
            }
        }
        self.source
            .slice([at as u32, (at + text.len()) as u32])
            .is_ok_and(|s| s == text)
    }
    pub(crate) fn find(&mut self, at: usize, needle: &str) -> Option<usize> {
        debug_assert!(needle == "\n" || needle == "*/");
        if let Some(text) = self.contiguous {
            let result = text.get(at..).and_then(|s| s.find(needle)).map(|n| at + n);
            self.observe(result.map_or(self.length + 1, |n| n + needle.len()) as u64);
            return result;
        }
        let Some((index, _, offset)) = self.source.pieces.locate(at as u64) else {
            self.observe(self.len() as u64 + 1);
            return None;
        };
        let mut skip = offset as usize;
        let mut position = at;
        let mut previous_star = false;
        for piece in self.source.pieces.iter_from(index) {
            let text = &piece.text()[skip..];
            skip = 0;
            if needle == "*/" && previous_star && text.starts_with('/') {
                self.observe(position as u64 + 1);
                return Some(position - 1);
            }
            if let Some(found) = text.find(needle) {
                self.observe((position + found + needle.len()) as u64);
                return Some(position + found);
            }
            previous_star = text.ends_with('*');
            position += text.len();
        }
        self.observe(self.len() as u64 + 1);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembered_scans_repeat_their_answer_and_reads() {
        use crate::boundary::{Remembered, Text};
        /// The first `class` or `struct`, whichever it is, and which.
        fn first_keyword(text: &dyn Text, start: usize) -> Option<(usize, usize)> {
            text.remember(Remembered::new(1, "second"), start, &|| {
                let mut word = String::new();
                let mut at = start;
                loop {
                    let next = text
                        .get(at)
                        .filter(|c| c.is_ascii_alphabetic() || *c == ' ');
                    match (word.as_str(), next) {
                        ("class", Some(' ')) => return Some((at, 0)),
                        ("struct", Some(' ')) => return Some((at, 1)),
                        (_, Some(' ')) => word.clear(),
                        (_, Some(letter)) => word.push(letter),
                        (_, None) => return None,
                    }
                    at += 1;
                }
            })
        }
        fn class_keyword(text: &dyn Text, start: usize) -> Option<usize> {
            let found = first_keyword(text, start).filter(|(_, kind)| *kind == 0);
            found.map(|(end, _)| end)
        }
        fn struct_keyword(text: &dyn Text, start: usize) -> Option<usize> {
            let found = first_keyword(text, start).filter(|(_, kind)| *kind == 1);
            found.map(|(end, _)| end)
        }
        /// The `>` after the first `=`.
        fn lambda_arrow(text: &dyn Text, start: usize) -> Option<usize> {
            text.remember(Remembered::new(0, "first"), start, &|| {
                let mut at = start;
                while text.get(at)? != '=' {
                    at += 1;
                }
                (text.get(at + 1)? == '>').then_some((at + 2, 0))
            })
            .map(|(end, _)| end)
        }
        let text = "public sealed struct É { } (a, é) => a; (b)";
        let source = SourceText::new(text).unwrap();
        for contiguous in [false, true] {
            let reader = || match contiguous {
                true => Reader::contiguous(&source, text),
                false => Reader::new(&source),
            };
            let mut shared = reader();
            let arrow = text.find('(').unwrap();
            // Every scan after the first of its kind at a start is answered
            // from memory; a fresh reader runs it.
            for (find, start) in [
                (class_keyword as crate::boundary::ScanFinder, 0),
                (struct_keyword, 0),
                (lambda_arrow, arrow),
                (lambda_arrow, arrow),
                (struct_keyword, 0),
                (struct_keyword, 7),
                (lambda_arrow, text.rfind('(').unwrap()),
                (class_keyword, 0),
            ] {
                let mut fresh = reader();
                let expected = find(&Tracked::new(&mut fresh), start);
                let before = shared.replace_observed(0);
                assert_eq!(find(&Tracked::new(&mut shared), start), expected);
                assert_eq!(shared.observed(), fresh.observed(), "at {start}");
                // Earlier reads outlast a scan that read less.
                shared.observe(before);
                assert!(shared.observed() >= before);
            }
        }
    }
    #[test]
    fn tracked_reads_and_observes_like_the_reader() {
        use crate::boundary::{INSIDE, Text};
        let text = "a é😀\n";
        let source = SourceText::new(text).unwrap();
        for contiguous in [false, true] {
            for at in 0..text.len() + 3 {
                let reader = || match contiguous {
                    true => Reader::contiguous(&source, text),
                    false => Reader::new(&source),
                };
                let (mut plain, mut tracked) = (reader(), reader());
                let expected = match plain.character(at) {
                    None if at < text.len() => Some(INSIDE),
                    found => found,
                };
                assert_eq!(Tracked::new(&mut tracked).get(at), expected, "at {at}");
                assert_eq!(tracked.observed(), plain.observed(), "at {at}");
            }
            // The furthest read counts, whatever order the reads come in.
            let mut reader = match contiguous {
                true => Reader::contiguous(&source, text),
                false => Reader::new(&source),
            };
            let tracked = Tracked::new(&mut reader);
            tracked.get(1);
            tracked.get(0);
            drop(tracked);
            assert_eq!(reader.observed(), 2);
        }
    }
    #[test]
    fn edit_utf8_and_cross_piece_tokens() {
        let source = SourceText::new("a😀bc").unwrap();
        assert!(
            source
                .replace(&TextEdit {
                    range: [2, 3],
                    replacement: "x".into()
                })
                .is_err()
        );
        let edited = source
            .replace(&TextEdit {
                range: [5, 5],
                replacement: "XYZ".into(),
            })
            .unwrap();
        assert_eq!(edited.slice([0, 10]).unwrap(), "a😀XYZbc");
        assert_eq!(edited.slice([1, 8]).unwrap(), "😀XYZ");
        assert_eq!(source.slice([0, 7]).unwrap(), "a😀bc");
        assert!(edited.slice([2, 4]).is_err());
        assert!(
            source
                .replace(&TextEdit {
                    range: [7, 2],
                    replacement: String::new()
                })
                .is_err()
        );
    }
    #[test]
    fn early_edit_copies_bounded_payload() {
        for size in [256 * 1024, 4 * 1024 * 1024, 16 * 1024 * 1024] {
            let source = SourceText::new(&"a".repeat(size)).unwrap();
            let edited = source
                .replace(&TextEdit {
                    range: [1, 2],
                    replacement: "b".into(),
                })
                .unwrap();
            assert_eq!(edited.len(), size as u32);
            assert_eq!(edited.slice([0, 3]).unwrap(), "aba");
            assert_eq!(source.slice([0, 3]).unwrap(), "aaa");
            assert!(edited.shares_buffer_at(&source, size as u32 - 1));
        }
    }
    #[test]
    fn repeated_edits_do_not_pin_removed_buffers() {
        let mut source = SourceText::new("abc").unwrap();
        for _ in 0..10_000 {
            source = source
                .replace(&TextEdit {
                    range: [1, 2],
                    replacement: "x".into(),
                })
                .unwrap();
        }
        assert_eq!(source.slice([0, 3]).unwrap(), "axc");
        assert!(source.piece_count() <= 3);
        assert_eq!(source.retained_buffer_bytes(), 4);
    }
}
