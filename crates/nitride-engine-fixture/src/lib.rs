//! The engine's own test languages, their host functions and compiled parsers:
//! Engine (`language/`), Lexical (`lexical/`) for lexical blocks, and Views
//! (`views/`) for typed syntax views, which all three have.
// Generated code names the host functions by this crate's path.
extern crate self as nitride_engine_fixture;

pub mod natives;
pub mod programs;
pub use natives::NATIVES;

/// The compiled Engine language.
pub mod engine {
    include!(concat!(env!("OUT_DIR"), "/engine.rs"));
}

/// The compiled Lexical language.
pub mod lexical {
    include!(concat!(env!("OUT_DIR"), "/lexical.rs"));
}

/// The compiled Views language.
pub mod views {
    include!(concat!(env!("OUT_DIR"), "/views.rs"));
}

/// The text of `language/Engine.nproj`.
pub const PROJECT: &str = include_str!("../language/Engine.nproj");
/// The text of `language/Engine.ngr`.
pub const GRAMMAR: &str = include_str!("../language/Engine.ngr");
/// A program that uses every construct.
pub const SAMPLE: &str = include_str!("../language/sample.engine");
