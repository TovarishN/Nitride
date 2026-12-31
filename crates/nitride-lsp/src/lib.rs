//! `nitride lsp`: a Language Server Protocol server over Nitride's engine.
//!
//! JSON-RPC over stdio with std threads only. Positions are UTF-16 on the
//! wire and UTF-8 byte offsets inside; `lines` converts at the boundary.
pub mod actions;
pub mod analysis;
mod background;
mod builtin;
mod completion;
pub mod document;
mod format;
pub mod grammar_index;
pub mod index;
pub mod lines;
pub mod manifest;
pub mod navigation;
mod palette;
mod program;
mod project_actions;
mod project_assist;
pub mod registry;
pub mod roles;
mod rpc;
mod server;
mod signatures;
pub mod signed;
mod structure;
mod tokens;
pub(crate) mod uri;
mod values;

pub use builtin::{BuiltinLanguage, Builtins, OutlineRule};
pub use values::{ValueEvaluator, ValueHint};

use nitride_core::natives::Natives;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct ServeOptions {
    /// Quiet time after accepted edits and relevant language changes before
    /// background document analysis. Zero keeps synchronous analysis after
    /// every message, which preserves exact scripted sessions.
    pub debounce: Duration,
    /// The host functions and preprocessors grammars may name.
    pub natives: Natives,
    /// Languages for files no workspace language claims.
    pub builtins: Option<&'static Builtins>,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(150),
            natives: nitride_core::natives::Natives::NONE,
            builtins: None,
        }
    }
}

/// Serves one client until `exit` or the end of `input`. Pending analyses
/// finish before the `shutdown` response.
pub fn serve(
    input: impl std::io::BufRead + Send + 'static,
    output: impl std::io::Write,
    options: ServeOptions,
) -> std::io::Result<()> {
    server::run(input, output, options, None)
}

/// Serves a client with host-provided statement evaluation. Returning None
/// from the evaluator falls back to the server's standard evaluation.
pub fn serve_with_value_evaluator(
    input: impl std::io::BufRead + Send + 'static,
    output: impl std::io::Write,
    options: ServeOptions,
    evaluate: ValueEvaluator,
) -> std::io::Result<()> {
    server::run(input, output, options, Some(evaluate))
}
