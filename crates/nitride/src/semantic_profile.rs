//! Versioned declarative contract for the finite numeric semantic layer.
//! The embedding author certifies that catalog host implementations agree
//! with their declared pure intrinsic; parsing cannot prove host purity.
use crate::{
    Diagnostic, Language,
    numeric::{Intrinsic, OperationSpec},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Differentiation {
    Smooth,
    Piecewise,
    Disabled,
}

#[derive(Debug)]
pub struct SemanticProfile<'g> {
    types: Vec<&'g str>,
    operations: Vec<OperationSpec<'g>>,
    differentiation: Vec<Differentiation>,
    capabilities: Vec<String>,
    tags: Vec<Vec<String>>,
}

fn intrinsic(name: &str) -> Option<Intrinsic> {
    Some(match name {
        "identity" => Intrinsic::Identity,
        "neg" => Intrinsic::Neg,
        "add" => Intrinsic::Add,
        "sub" => Intrinsic::Sub,
        "mul" => Intrinsic::Mul,
        "div" => Intrinsic::Div,
        "min" => Intrinsic::Min,
        "max" => Intrinsic::Max,
        _ => return None,
    })
}

impl<'g> SemanticProfile<'g> {
    /// Line-oriented v1 syntax, with # comments; declaration order matters.
    /// Spans refer to the profile source, not the domain program.
    pub fn parse(source: &str, language: &Language<'g>) -> Result<Self, Vec<Diagnostic>> {
        if source.len() > u32::MAX as usize {
            return Err(vec![Diagnostic::new(
                "semantic-profile",
                [0, 0],
                "profile too large",
            )]);
        }
        let mut result = Self {
            types: vec![],
            operations: vec![],
            differentiation: vec![],
            capabilities: vec![],
            tags: vec![],
        };
        let mut offset = 0;
        let mut header = false;
        for raw in source.split_inclusive('\n') {
            let line = raw.split('#').next().unwrap_or("").trim();
            let span = [
                offset as u32,
                (offset + raw.trim_end_matches(['\r', '\n']).len()) as u32,
            ];
            offset += raw.len();
            if line.is_empty() {
                continue;
            }
            let fail = |message: &str| vec![Diagnostic::new("semantic-profile", span, message)];
            let words: Vec<_> = line.split_whitespace().collect();
            if !header {
                if words != ["semantic", "1"] {
                    return Err(fail("expected semantic 1 header"));
                }
                header = true;
                continue;
            }
            match words.as_slice() {
                ["finite", ty] => {
                    let ty = language
                        .types
                        .iter()
                        .copied()
                        .find(|t| t == ty)
                        .ok_or_else(|| fail("unknown catalog type"))?;
                    if result.types.contains(&ty) {
                        return Err(fail("duplicate finite type"));
                    }
                    result.types.push(ty);
                }
                ["operation", id, rest @ ..] => {
                    let Some(index) = language.operations.iter().position(|o| o.id == *id) else {
                        return Err(fail("unknown catalog operation"));
                    };
                    let signature = language.operations[index];
                    if result.operations.iter().any(|o| o.signature.id == *id) {
                        return Err(fail("duplicate operation"));
                    }
                    // operation ID ARG ... -> RESULT = INTRINSIC DIFFERENTIATION
                    let Some(arrow) = rest.iter().position(|w| *w == "->") else {
                        return Err(fail("expected -> after argument types"));
                    };
                    let [ret, "=", operation, capability] = &rest[arrow + 1..] else {
                        return Err(fail("expected RESULT = INTRINSIC DIFFERENTIATION"));
                    };
                    if rest[..arrow] != *signature.inputs || *ret != signature.result {
                        return Err(fail("operation signature does not match catalog"));
                    }
                    let op =
                        intrinsic(operation).ok_or_else(|| fail("unknown numeric intrinsic"))?;
                    if language.handlers.get(index) != Some(&op.handler())
                        || signature.inputs.len() != op.arity()
                    {
                        return Err(fail("intrinsic does not match catalog handler or arity"));
                    }
                    if !result.types.contains(&signature.result)
                        || signature.inputs.iter().any(|t| !result.types.contains(t))
                    {
                        return Err(fail("operation uses undeclared finite type"));
                    }
                    let piecewise = matches!(op, Intrinsic::Min | Intrinsic::Max);
                    let differentiation = match *capability {
                        "disabled" => Differentiation::Disabled,
                        "smooth" if !piecewise => Differentiation::Smooth,
                        "piecewise" if piecewise => Differentiation::Piecewise,
                        _ => {
                            return Err(fail("unsupported differentiation contract for intrinsic"));
                        }
                    };
                    result.operations.push(OperationSpec {
                        signature,
                        handler: op.handler(),
                        intrinsic: op,
                    });
                    result.differentiation.push(differentiation);
                    result.tags.push(vec![]);
                }
                ["capability", name] => {
                    if !valid_name(name) || result.capabilities.iter().any(|c| c == name) {
                        return Err(fail("invalid or duplicate capability name"));
                    }
                    result.capabilities.push((*name).to_owned());
                }
                ["has", id, name] => {
                    let i = result
                        .operations
                        .iter()
                        .position(|op| op.signature.id == *id)
                        .ok_or_else(|| fail("membership requires declared operation"))?;
                    if !result.capabilities.iter().any(|c| c == name) {
                        return Err(fail("unknown capability"));
                    }
                    if result.tags[i].iter().any(|c| c == name) {
                        return Err(fail("duplicate capability membership"));
                    }
                    result.tags[i].push((*name).to_owned());
                }
                _ => return Err(fail("unknown semantic profile declaration")),
            }
        }
        if !header {
            return Err(vec![Diagnostic::new(
                "semantic-profile",
                [0, 0],
                "missing semantic 1 header",
            )]);
        }
        Ok(result)
    }

    /// Revalidate the full declared contract against the program's catalog,
    /// even for unused declarations. No trust is placed in a source hash.
    pub(crate) fn validate_language(&self, language: &Language<'_>) -> Result<(), Vec<Diagnostic>> {
        let valid = self.types.iter().all(|t| language.types.contains(t))
            && self.operations.iter().all(|op| {
                language.operations.iter().enumerate().any(|(i, s)| {
                    *s == op.signature && language.handlers.get(i) == Some(&op.handler)
                })
            });
        if !valid {
            return Err(vec![Diagnostic::new(
                "semantic-profile",
                [0, 0],
                "profile does not match program catalog",
            )]);
        }
        Ok(())
    }

    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    pub fn tags(&self, id: &str) -> Option<&[String]> {
        self.operations
            .iter()
            .position(|op| op.signature.id == id)
            .map(|i| self.tags[i].as_slice())
    }

    pub fn numeric_types(&self) -> &[&'g str] {
        &self.types
    }
    pub fn operations(&self) -> &[OperationSpec<'g>] {
        &self.operations
    }
    pub fn differentiation(&self, id: &str) -> Option<Differentiation> {
        self.operations
            .iter()
            .position(|op| op.signature.id == id)
            .map(|i| self.differentiation[i])
    }
}

// Domain capability identifiers are separate from engine-defined eligibility.
fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}
