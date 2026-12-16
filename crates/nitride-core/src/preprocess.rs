//! What a preprocessing trivia policy produces.
//!
//! A grammar does not see directives. The policy's preprocessor runs first:
//! what it handles (directive lines, inactive sections) becomes spaces, and
//! the grammar parses that masked text. The masked text keeps every byte
//! offset: a masked character becomes as many spaces as it has UTF-8 bytes.
//! The preprocessors themselves come from the program, in its
//! [`Natives`](crate::natives::Natives) table.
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
        crate::TriviaPolicy::Preprocessed(preprocessor) => {
            Some((preprocessor.run)(source, symbols))
        }
        _ => None,
    }
}
