//! Functions a program supplies to grammars.
//!
//! A grammar or project names them; the program that prepares it passes this
//! table. Each entry carries the Rust path generated parsers call it by, so a
//! generated parser calls the function directly, and the function itself, for
//! languages loaded at run time.
use crate::TriviaPolicy;
use crate::boundary::{Finder, ScanFinder};
use crate::preprocess::Preprocessed;

/// A `scan(B)` test's function.
#[derive(Debug)]
pub struct NativeScan {
    /// The qualified host name a grammar's `boundary` declaration gives.
    pub name: &'static str,
    /// Its Rust path, for generated parsers.
    pub path: &'static str,
    pub find: ScanFinder,
}

/// A `bounded(B) { … }` group's function.
#[derive(Debug)]
pub struct NativeBoundary {
    /// The qualified host name a grammar's `boundary` declaration gives.
    pub name: &'static str,
    /// Its Rust path, for generated parsers.
    pub path: &'static str,
    pub find: Finder,
}

/// A trivia policy's preprocessor; its language otherwise has Nitrogen's
/// trivia. Two with one name are the same policy.
#[derive(Debug)]
pub struct Preprocessor {
    /// The name a project's `trivia` gives.
    pub name: &'static str,
    /// The Rust path of the static that holds it, for generated parsers.
    pub path: &'static str,
    /// `(source, conditional symbols)` to the text the grammar parses.
    pub run: fn(&str, &[&str]) -> Preprocessed,
}
impl PartialEq for Preprocessor {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Eq for Preprocessor {}
impl std::hash::Hash for Preprocessor {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

/// The functions available to the grammars a program prepares.
#[derive(Clone, Copy, Debug)]
pub struct Natives {
    pub scans: &'static [NativeScan],
    pub boundaries: &'static [NativeBoundary],
    pub trivia: &'static [&'static Preprocessor],
}
impl Default for Natives {
    fn default() -> Self {
        Self::NONE
    }
}
impl Natives {
    /// No functions: grammars that need none.
    pub const NONE: Self = Self {
        scans: &[],
        boundaries: &[],
        trivia: &[],
    };
    pub fn scan(&self, name: &str) -> Option<&'static NativeScan> {
        self.scans.iter().find(|s| s.name == name)
    }
    pub fn boundary(&self, name: &str) -> Option<&'static NativeBoundary> {
        self.boundaries.iter().find(|b| b.name == name)
    }
    /// The policy a project's `trivia` names: `nitrogen`, `json` or one of
    /// the table's preprocessors.
    pub fn trivia(&self, name: &str) -> Option<TriviaPolicy> {
        match name {
            "nitrogen" => Some(TriviaPolicy::Nitrogen),
            "json" => Some(TriviaPolicy::Json),
            _ => self
                .trivia
                .iter()
                .find(|p| p.name == name)
                .map(|p| TriviaPolicy::Preprocessed(p)),
        }
    }
    /// Every policy name, for messages.
    pub fn trivia_names(&self) -> String {
        ["nitrogen", "json"]
            .into_iter()
            .chain(self.trivia.iter().map(|p| p.name))
            .collect::<Vec<_>>()
            .join(", ")
    }
    /// Every scan name, for messages: `none` when there are none.
    pub fn scan_names(&self) -> String {
        listed(self.scans.iter().map(|s| s.name))
    }
    /// Every boundary name, for messages: `none` when there are none.
    pub fn boundary_names(&self) -> String {
        listed(self.boundaries.iter().map(|b| b.name))
    }
}

fn listed(names: impl Iterator<Item = &'static str>) -> String {
    let names: Vec<_> = names.collect();
    match names.is_empty() {
        true => "none".into(),
        false => names.join(", "),
    }
}
