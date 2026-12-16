//! Boundary finders for `bounded(B) { … }` groups.
//!
//! A grammar declares `boundary B = Qualified.Name;` and names the finder by
//! its qualified host name, as Nitrogen binds a static method. The program
//! that prepares the grammar supplies the finders in a
//! [`Natives`](crate::natives::Natives) table. A finder reads forward from `start` and returns the absolute,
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
/// Names a scan whose answer [`Text::remember`] may keep. Each slot keeps one
/// answer, so scans that share one only push each other's out; a slot from
/// [`Remembered::SLOTS`] up keeps nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    slot: u8,
    scan: &'static str,
}
impl Remembered {
    /// `scan` tells this scan from every other, such as by its qualified host
    /// name.
    pub const fn new(slot: u8, scan: &'static str) -> Self {
        Self { slot, scan }
    }
    pub(crate) fn slot(self) -> usize {
        usize::from(self.slot)
    }
    /// How many answers a parser keeps at once.
    pub const SLOTS: usize = 2;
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
