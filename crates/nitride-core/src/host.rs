//! The host handlers a catalog names with `= host h`, declared once: the
//! built-in `Core.Host` interface and its Rust binding. Catalog preparation,
//! codegen, the fixture host and the editor all read these tables.
use crate::*;

/// A catalog identifier as a component/protocol name, without WIT's keyword
/// escape marker: `ParseDate` becomes `parse-date`, and `date_2` becomes `date2`.
/// Empty underscore-separated words are discarded; numeric words join the
/// preceding word, as used by WIT code generation.
pub fn binding_name(name: &str) -> String {
    let mut snake = String::new();
    for (index, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if index > 0 {
                snake.push('_');
            }
            snake.push(c.to_ascii_lowercase());
        } else {
            snake.push(c);
        }
    }
    let words: Vec<String> =
        snake
            .split('_')
            .filter(|word| !word.is_empty())
            .fold(Vec::new(), |mut words, word| {
                match words.last_mut() {
                    Some(last) if word.starts_with(|c: char| c.is_ascii_digit()) => {
                        last.push_str(word)
                    }
                    _ => words.push(word.to_owned()),
                }
                words
            });
    words.join("-")
}

/// How an operation handler takes its inputs.
#[derive(Debug, Clone, Copy)]
pub enum Run {
    /// `arity` scalar inputs.
    Numbers {
        arity: usize,
        eval: fn(&[f64]) -> f64,
    },
    /// The exact source spelling of the operation's single `Core.Text` input.
    Text(fn(&str) -> Result<f64, String>),
}

#[derive(Debug)]
pub struct OperationHandler {
    pub name: &'static str,
    pub run: Run,
    /// What the handler computes, for hovers.
    pub description: &'static str,
}

impl OperationHandler {
    pub fn arity(&self) -> usize {
        match self.run {
            Run::Numbers { arity, .. } => arity,
            Run::Text(_) => 1,
        }
    }

    pub fn takes_text(&self) -> bool {
        matches!(self.run, Run::Text(_))
    }

    /// This handler bound to an operation of that signature.
    pub fn binding<'g>(&self, signature: Signature<'g>) -> HostBinding<'g> {
        match self.run {
            Run::Numbers { arity, eval } => HostBinding::new(signature, move |a| {
                if a.len() == arity {
                    Ok(eval(a))
                } else {
                    Err("missing argument".into())
                }
            }),
            Run::Text(run) => HostBinding::text(signature, run),
        }
    }
}

/// Where a built-in value handler reads its value.
#[derive(Debug, Clone, Copy)]
pub enum Read {
    Constant(f64),
    /// The run's day number for today, supplied by the host.
    Today,
    /// A named runtime input. Only an embedding may provide its value.
    Input,
}

#[derive(Debug)]
pub struct ValueHandler {
    pub name: &'static str,
    pub read: Read,
    pub description: &'static str,
}

#[derive(Debug)]
pub struct PredicateHandler {
    pub name: &'static str,
    pub predicate: Predicate,
    pub description: &'static str,
}

const ISO_DATE: &str =
    "the day number (days since 0001-01-01) of an ISO `yyyy-mm-dd` date as written";

fn iso_date(text: &str) -> Result<f64, String> {
    iso_date_day_number(text)
        .map(|day| day as f64)
        .ok_or_else(|| "not a calendar date".into())
}

/// Operation handlers, in the order diagnostics list them.
pub const OPERATIONS: &[OperationHandler] = &[
    OperationHandler {
        name: "zero",
        run: Run::Numbers {
            arity: 0,
            eval: |_| 0.0,
        },
        description: "zero",
    },
    OperationHandler {
        name: "identity",
        run: Run::Numbers {
            arity: 1,
            eval: |a| a[0],
        },
        description: "its input, unchanged",
    },
    OperationHandler {
        name: "neg",
        run: Run::Numbers {
            arity: 1,
            eval: |a| -a[0],
        },
        description: "its input, negated",
    },
    OperationHandler {
        name: "add",
        run: Run::Numbers {
            arity: 2,
            eval: |a| a[0] + a[1],
        },
        description: "the sum of its two inputs",
    },
    OperationHandler {
        name: "sub",
        run: Run::Numbers {
            arity: 2,
            eval: |a| a[0] - a[1],
        },
        description: "the first input minus the second",
    },
    OperationHandler {
        name: "mul",
        run: Run::Numbers {
            arity: 2,
            eval: |a| a[0] * a[1],
        },
        description: "the product of its two inputs",
    },
    OperationHandler {
        name: "div",
        run: Run::Numbers {
            arity: 2,
            eval: |a| a[0] / a[1],
        },
        description: "the first input divided by the second",
    },
    OperationHandler {
        name: "pow",
        run: Run::Numbers {
            arity: 2,
            eval: |a| a[0].powf(a[1]),
        },
        description: "the first input raised to the power of the second",
    },
    OperationHandler {
        name: "min",
        run: Run::Numbers {
            arity: 2,
            eval: |a| if a[0] < a[1] { a[0] } else { a[1] },
        },
        description: "the smaller input (second on ties)",
    },
    OperationHandler {
        name: "max",
        run: Run::Numbers {
            arity: 2,
            eval: |a| if a[0] > a[1] { a[0] } else { a[1] },
        },
        description: "the larger input (second on ties)",
    },
    OperationHandler {
        name: "iso-date",
        run: Run::Text(iso_date),
        description: ISO_DATE,
    },
];

/// Built-in value handlers, in the order diagnostics list them.
pub const VALUES: &[ValueHandler] = &[
    ValueHandler {
        name: "pi",
        read: Read::Constant(std::f64::consts::PI),
        description: "π",
    },
    ValueHandler {
        name: "e",
        read: Read::Constant(std::f64::consts::E),
        description: "Euler's number *e*",
    },
    ValueHandler {
        name: "tau",
        read: Read::Constant(std::f64::consts::TAU),
        description: "τ (2π)",
    },
    ValueHandler {
        name: "today",
        read: Read::Today,
        description: "today's date as a day number, in UTC",
    },
    ValueHandler {
        name: "input",
        read: Read::Input,
        description: "a named runtime input supplied explicitly by the embedding",
    },
];

/// Check predicates, in the order diagnostics list them.
pub const PREDICATES: &[PredicateHandler] = &[PredicateHandler {
    name: "iso-date",
    predicate: Predicate::IsoDate,
    description: ISO_DATE,
}];

pub fn operation(name: &str) -> Option<&'static OperationHandler> {
    OPERATIONS.iter().find(|h| h.name == name)
}

pub fn value(name: &str) -> Option<&'static ValueHandler> {
    VALUES.iter().find(|h| h.name == name)
}

pub fn predicate(name: &str) -> Option<&'static PredicateHandler> {
    PREDICATES.iter().find(|h| h.name == name)
}

/// What a handler of any kind computes, for hovers; `None` for an unknown name.
pub fn describe(name: &str) -> Option<&'static str> {
    operation(name)
        .map(|h| h.description)
        .or_else(|| value(name).map(|h| h.description))
        .or_else(|| predicate(name).map(|h| h.description))
}

/// This file in the source tree the binary was built from, where editors go
/// to a handler's implementation. It may be absent from an installed binary's
/// machine.
pub const SOURCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/host.rs");

/// The zero-based (line, column) of a built-in handler's entry in `SOURCE`,
/// at its quoted name; `kind` is "operation", "value" or "predicate".
pub fn source_position(kind: &str, name: &str) -> Option<(u32, u32)> {
    let text = include_str!("host.rs");
    let table = match kind {
        "operation" => "pub const OPERATIONS:",
        "value" => "pub const VALUES:",
        "predicate" => "pub const PREDICATES:",
        _ => return None,
    };
    let start = text.find(table)?;
    let end = start + text[start..].find("];")?;
    let entry = format!("name: \"{name}\",");
    let at = start + text[start..end].find(&entry)? + "name: ".len();
    let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    Some((
        text[..at].matches('\n').count() as u32,
        (at - line_start) as u32,
    ))
}

/// The engine's record and list operations, by the handler name codegen
/// stores: `record` and `list` build one from their inputs, `field:N` reads
/// a record's Nth field, `length` counts a list and `item` indexes it.
pub fn structure(name: &str) -> Option<Box<ValuesHandler>> {
    fn index(n: f64, len: usize) -> Result<usize, String> {
        if n.fract() == 0.0 && n >= 0.0 && (n as usize) < len {
            Ok(n as usize)
        } else {
            Err(format!("index {n} is outside a list of {len}"))
        }
    }
    let shape = || "inputs do not match the signature".to_owned();
    Some(match name {
        "record" => Box::new(|a: &[Datum]| Ok(Datum::Record(a.into()))),
        "list" => Box::new(|a: &[Datum]| Ok(Datum::List(a.into()))),
        "length" => Box::new(move |a: &[Datum]| match a {
            [Datum::List(items)] => Ok(Datum::Number(items.len() as f64)),
            _ => Err(shape()),
        }),
        "item" => Box::new(move |a: &[Datum]| match a {
            [Datum::List(items), Datum::Number(n)] => Ok(items[index(*n, items.len())?].clone()),
            _ => Err(shape()),
        }),
        _ => {
            let field: usize = name.strip_prefix("field:")?.parse().ok()?;
            Box::new(move |a: &[Datum]| match a {
                [Datum::Record(fields)] => fields.get(field).cloned().ok_or_else(shape),
                _ => Err(shape()),
            })
        }
    })
}

/// A binding for every catalog operation whose handler is known.
pub fn bindings<'g>(language: &'g Language<'g>) -> Vec<HostBinding<'g>> {
    language
        .operations
        .iter()
        .zip(language.handlers)
        .filter_map(|(signature, name)| match operation(name) {
            Some(handler) => Some(handler.binding(*signature)),
            None => Some(HostBinding {
                signature: *signature,
                handler: HostHandler::Values(structure(name)?),
            }),
        })
        .collect()
}

/// Host values for every built-in value the language declares, with `today`
/// as the day number `Read::Today` reads.
pub fn host_values(language: &Language<'_>, today: f64) -> Vec<HostValue> {
    let mut values: Vec<HostValue> = Vec::new();
    let declared = language.rules.iter().flat_map(|r| match r.action {
        Action::Reference { values, .. } => values,
        _ => &[],
    });
    for declared in declared {
        if values
            .iter()
            .any(|v| v.kind == declared.kind && v.name == declared.name)
        {
            continue;
        }
        let Some(handler) = value(declared.handler) else {
            continue;
        };
        let number = match handler.read {
            Read::Constant(number) => number,
            Read::Today => today,
            Read::Input => continue,
        };
        values.push(HostValue::new(
            declared.kind.to_owned(),
            declared.name.to_owned(),
            declared.ty.to_owned(),
            move || Ok(number),
        ));
    }
    values
}

/// An expression in an interface example.
#[derive(Debug)]
pub enum ExampleExpr<'g> {
    Number(f64),
    Boolean(bool),
    /// Source spelling as the single input of a `Core.Text` operation, else
    /// a text value.
    Text(&'g str),
    Call {
        operation: &'g str,
        args: &'g [ExampleExpr<'g>],
    },
}

#[derive(Debug)]
pub enum Expected<'g> {
    Equals(ExampleExpr<'g>),
    /// The declared failure, by catalog id.
    Fails(&'g str),
}

/// A conformance case of an interface, as the catalog writes it.
#[derive(Debug)]
pub struct Example<'g> {
    pub source: &'g str,
    pub value: ExampleExpr<'g>,
    pub expected: Expected<'g>,
}

/// Whether two results agree: numbers exactly or within a relative 1e-9 (a
/// number literal may stand for an integer), anything else exactly.
fn agree(a: &Datum, b: &Datum) -> bool {
    let close = |a: f64, b: f64| a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs());
    match (a, b) {
        (Datum::Number(a), Datum::Number(b)) => close(*a, *b),
        (Datum::Number(n), Datum::Integer(i)) | (Datum::Integer(i), Datum::Number(n)) => {
            *n == *i as f64
        }
        _ => a == b,
    }
}

fn evaluate(
    language: &Language<'_>,
    bindings: &[HostBinding<'_>],
    expr: &ExampleExpr<'_>,
) -> Result<Datum, CallError> {
    let plain = |message: String| CallError {
        message,
        failure: None,
    };
    enum Step<'e, 'g, 'b, 'h> {
        Read(&'e ExampleExpr<'g>),
        Call(&'b HostBinding<'h>, usize, Option<&'g str>),
    }
    let mut pending = vec![Step::Read(expr)];
    let mut values = Vec::new();
    let mut numbers = Vec::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Read(expr) => match expr {
                ExampleExpr::Number(n) => values.push(Datum::Number(*n)),
                ExampleExpr::Boolean(b) => values.push(Datum::Boolean(*b)),
                ExampleExpr::Text(text) => values.push(Datum::Text((*text).into())),
                ExampleExpr::Call { operation, args } => {
                    let index = language
                        .operations
                        .iter()
                        .position(|signature| signature.id == *operation)
                        .ok_or_else(|| plain(format!("unknown operation '{operation}'")))?;
                    let binding = bindings
                        .iter()
                        .find(|binding| binding.signature.id == *operation)
                        .ok_or_else(|| plain(format!("no binding for '{operation}'")))?;
                    let declared = language
                        .handlers
                        .get(index)
                        .filter(|handler| handler.contains('@'));
                    if let (HostHandler::Contract { contract, .. }, Some(declared)) =
                        (&binding.handler, declared)
                        && contract != declared
                    {
                        return Err(plain(format!(
                            "binding for '{operation}' implements contract {contract}, the catalog declares {declared}"
                        )));
                    }
                    match *args {
                        [ExampleExpr::Text(text)]
                            if language.operations[index].inputs == [TEXT] =>
                        {
                            pending.push(Step::Call(binding, 0, Some(text)));
                        }
                        _ => {
                            pending.push(Step::Call(binding, args.len(), None));
                            // LIFO traversal preserves the catalog's left-to-right
                            // argument evaluation and host-effect order.
                            pending.extend(args.iter().rev().map(Step::Read));
                        }
                    }
                }
            },
            Step::Call(binding, count, text) => {
                let start = values
                    .len()
                    .checked_sub(count)
                    .ok_or_else(|| plain("invalid example evaluation stack".into()))?;
                let value = binding.call(&values[start..], text, &mut numbers)?;
                if !value.number().is_none_or(f64::is_finite) {
                    return Err(plain("nonfinite result".into()));
                }
                values.truncate(start);
                values.push(value);
            }
        }
    }
    values
        .pop()
        .ok_or_else(|| plain("empty example evaluation".into()))
}

/// Replaces each binding whose operation needs an effect not in `granted`
/// with a denied one. `needs` gives an operation's effects by its id.
pub fn grant<'g>(
    bindings: Vec<HostBinding<'g>>,
    needs: &dyn Fn(&str) -> Vec<String>,
    granted: &[String],
) -> Vec<HostBinding<'g>> {
    bindings
        .into_iter()
        .map(|binding| {
            let missing: Vec<String> = needs(binding.signature.id)
                .into_iter()
                .filter(|effect| !granted.contains(effect))
                .collect();
            if missing.is_empty() {
                binding
            } else {
                HostBinding {
                    signature: binding.signature,
                    handler: HostHandler::Denied(missing),
                }
            }
        })
        .collect()
}

/// Hard ceiling for interface-example expression nesting. Catalog preparation
/// and conformance use the same ceiling so subsequent catalog lowering has
/// bounded stack use, even when a caller raises `Limits::depth`.
pub const MAX_EXAMPLE_DEPTH: u32 = 128;

/// Inspect without recursion or host effects. Keep one iterator per nesting
/// level, rather than scheduling an entire wide argument list at once.
fn inspect_example(
    bindings: &[HostBinding<'_>],
    expr: &ExampleExpr<'_>,
    limits: Limits,
    work: &mut u64,
) -> Result<bool, String> {
    let mut pending = vec![(std::slice::from_ref(expr).iter(), 0_u32)];
    let mut denied = false;
    while let Some((siblings, depth)) = pending.last_mut() {
        let Some(expr) = siblings.next() else {
            pending.pop();
            continue;
        };
        let depth = *depth;
        if depth > limits.depth.min(MAX_EXAMPLE_DEPTH) || *work >= limits.work {
            return Err("interface example depth/work limit exceeded".into());
        }
        *work += 1;
        if let ExampleExpr::Call { operation, args } = expr {
            denied |= bindings.iter().any(|binding| {
                binding.signature.id == *operation
                    && matches!(binding.handler, HostHandler::Denied(_))
            });
            if !args.is_empty() {
                pending.push((args.iter(), depth + 1));
            }
        }
    }
    Ok(denied)
}

/// The outcome of running an interface's examples.
#[derive(Debug, Default, PartialEq)]
pub struct Conformance<'e> {
    /// `(example, why)` for each example the bindings fail.
    pub failed: Vec<(&'e str, String)>,
    /// Examples not run: they need effects the host did not grant.
    pub skipped: Vec<&'e str>,
}

/// Runs interface examples through `bindings`: `(example, why)` for each one
/// they fail. Empty when the bindings conform. Examples that need ungranted
/// effects are skipped.
pub fn conform<'e>(
    language: &Language<'_>,
    bindings: &[HostBinding<'_>],
    examples: &'e [Example<'e>],
) -> Vec<(&'e str, String)> {
    conformance(language, bindings, examples).failed
}

/// Runs interface examples through `bindings`, as `conform`, and also says
/// which were skipped.
pub fn conformance<'e>(
    language: &Language<'_>,
    bindings: &[HostBinding<'_>],
    examples: &'e [Example<'e>],
) -> Conformance<'e> {
    conformance_with_limits(language, bindings, examples, Limits::default())
}

/// As [`conformance`], with a per-example expression work budget and nesting
/// limit. Both value and expected expressions are inspected before any host
/// call. Nesting is capped at [`MAX_EXAMPLE_DEPTH`] even if `limits.depth` is
/// larger. Limited examples are failures, never expected interface failures.
/// Host implementations themselves remain responsible for their own limits.
pub fn conformance_with_limits<'e>(
    language: &Language<'_>,
    bindings: &[HostBinding<'_>],
    examples: &'e [Example<'e>],
    limits: Limits,
) -> Conformance<'e> {
    let mut failed = Vec::new();
    let mut skipped = Vec::new();
    for example in examples {
        let expected = match &example.expected {
            Expected::Equals(expected) => Some(expected),
            Expected::Fails(_) => None,
        };
        let mut work = 0;
        let inspected =
            inspect_example(bindings, &example.value, limits, &mut work).and_then(|denied| {
                expected.map_or(Ok(denied), |expected| {
                    inspect_example(bindings, expected, limits, &mut work)
                        .map(|other| denied || other)
                })
            });
        match inspected {
            Err(error) => {
                failed.push((example.source, error));
                continue;
            }
            Ok(true) => {
                skipped.push(example.source);
                continue;
            }
            Ok(false) => {}
        }
        let value = evaluate(language, bindings, &example.value);
        let why = match (&example.expected, value) {
            (Expected::Equals(expected), Ok(value)) => {
                match evaluate(language, bindings, expected) {
                    Ok(expected) if agree(&value, &expected) => None,
                    Ok(expected) => Some(format!("got {value}, expected {expected}")),
                    Err(e) => Some(format!("expected side failed: {}", e.message)),
                }
            }
            (Expected::Fails(id), Err(e)) if e.failure.as_deref() == Some(*id) => None,
            (Expected::Fails(id), Ok(value)) => Some(format!("got {value}, expected {id}")),
            (_, Err(e)) => Some(match e.failure {
                Some(failure) => format!("failed with {failure} ({})", e.message),
                None => e.message,
            }),
        };
        if let Some(why) = why {
            failed.push((example.source, why));
        }
    }
    Conformance { failed, skipped }
}

/// Today as a day number (days since 0001-01-01), in UTC.
pub fn utc_today() -> f64 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    (719_162 + seconds / 86_400) as f64
}
