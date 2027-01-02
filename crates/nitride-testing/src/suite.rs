use super::frontend::tree::{self, nitride_tests as view};
use nitride_core::{Limits, view::Token};
use serde_json::{Value, json};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Parse,
    Compile,
    Run,
}
impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Compile => "compile",
            Self::Run => "run",
        }
    }
}
#[derive(Clone, Debug)]
pub enum Input {
    Inline {
        text: String,
        raw_span: Option<[usize; 2]>,
    },
    File(String),
}
#[derive(Clone, Debug)]
pub struct ExpectedDiagnostic {
    pub category: String,
    pub code: Option<Option<String>>,
    pub span: Option<[u32; 2]>,
}
#[derive(Clone, Debug)]
pub struct Expectation {
    pub phase: Phase,
    pub accepted: bool,
    pub values: Option<Value>,
    pub diagnostics: Option<Vec<ExpectedDiagnostic>>,
}
#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    pub span: [usize; 2],
    pub name_span: [usize; 2],
    pub input: Input,
    pub expect: Expectation,
}
#[derive(Clone, Debug)]
pub struct Suite {
    pub project: String,
    pub tests: Vec<Case>,
}
#[derive(Clone, Debug)]
pub struct SuiteError {
    pub span: [usize; 2],
    pub message: String,
}
impl std::fmt::Display for SuiteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}..{}]", self.message, self.span[0], self.span[1])
    }
}
impl std::error::Error for SuiteError {}
fn bytes(span: [u32; 2]) -> [usize; 2] {
    span.map(|b| b as usize)
}
fn error(span: [u32; 2], message: impl Into<String>) -> SuiteError {
    SuiteError {
        span: bytes(span),
        message: message.into(),
    }
}
fn string(token: Token<'_>) -> Result<String, SuiteError> {
    serde_json::from_str(token.text())
        .map_err(|e| error(token.span(), format!("invalid string: {e}")))
}
fn array(array: view::Array<'_>, depth: usize) -> Result<Value, SuiteError> {
    if depth > 128 {
        return Err(error(array.span(), "value nesting limit"));
    }
    (array.items())
        .map(|v| value(v, depth + 1))
        .collect::<Result<_, _>>()
        .map(Value::Array)
}
fn value(value: view::Value<'_>, depth: usize) -> Result<Value, SuiteError> {
    if depth > 128 {
        return Err(error(value.span(), "value nesting limit"));
    }
    match value {
        view::Value::Array(v) => array(v, depth),
        view::Value::StringValue(v) => Ok(string(v.value())?.into()),
        view::Value::BooleanValue(v) => Ok(Value::Bool(v.text().trim() == "true")),
        view::Value::NumberValue(v) => {
            let text = v.value().text();
            if !text.contains(['.', 'e', 'E'])
                && text.parse::<i64>().is_err()
                && text.parse::<u64>().is_err()
            {
                return Err(error(
                    v.span(),
                    "integral expected value exceeds the exact signed/unsigned64 range",
                ));
            }
            serde_json::from_str(text)
                .map_err(|e| error(v.span(), format!("invalid finite value: {e}")))
        }
    }
}
fn diagnostic(node: view::Diagnostic<'_>) -> Result<ExpectedDiagnostic, SuiteError> {
    let mut result = ExpectedDiagnostic {
        category: string(node.category())?,
        code: None,
        span: None,
    };
    for clause in node.clauses() {
        match clause {
            view::Clause::Code(code) => {
                if result.code.is_some() {
                    return Err(error(code.span(), "repeated diagnostic code"));
                }
                // `none` is a word, so it leaves no value.
                result.code = Some(code.value().map(string).transpose()?);
            }
            view::Clause::Span(span) => {
                if result.span.is_some() {
                    return Err(error(span.span(), "repeated diagnostic span"));
                }
                let integer = |token: Token<'_>| {
                    (token.text().parse::<u32>())
                        .map_err(|_| error(span.span(), "diagnostic span exceeds u32"))
                };
                let range = [integer(span.start())?, integer(span.end())?];
                if range[0] > range[1] {
                    return Err(error(span.span(), "diagnostic span is reversed"));
                }
                result.span = Some(range);
            }
        }
    }
    Ok(result)
}
fn expectation(node: view::Expectation<'_>) -> Result<Expectation, SuiteError> {
    let phase = match node.phase().text() {
        "parse" => Phase::Parse,
        "compile" => Phase::Compile,
        "run" => Phase::Run,
        _ => {
            return Err(error(
                node.phase().span(),
                "expected parse, compile or run phase",
            ));
        }
    };
    let body = node.body();
    let (accepted, values, diagnostics) = match body {
        view::ExpectationBody::Accept(_) => (true, None, None),
        view::ExpectationBody::RunValues(v) => (true, Some(array(v.value(), 0)?), None),
        view::ExpectationBody::Reject(reject) => {
            let diagnostics: Vec<_> = (reject.diagnostics())
                .map(diagnostic)
                .collect::<Result<_, _>>()?;
            let given = !diagnostics.is_empty();
            (false, None, given.then_some(diagnostics))
        }
    };
    if accepted && (phase == Phase::Run) != values.is_some() {
        return Err(error(
            body.span(),
            "successful run requires values; parse/compile require accept",
        ));
    }
    Ok(Expectation {
        phase,
        accepted,
        values,
        diagnostics,
    })
}
fn case(test: view::Test<'_>) -> Result<Case, SuiteError> {
    let name = string(test.name())?;
    if name.is_empty() {
        return Err(error(test.name().span(), "test name must not be empty"));
    }
    let (mut input, mut expect) = (None, None);
    for member in test.members() {
        let found = match member {
            view::TestMember::Expectation(e) => {
                if expect.is_some() {
                    return Err(error(e.span(), "repeated expectation"));
                }
                expect = Some(expectation(e)?);
                continue;
            }
            _ if input.is_some() => {
                return Err(error(
                    member.span(),
                    "exactly one source or file is required",
                ));
            }
            view::TestMember::File(file) => Input::File(string(file.path())?),
            view::TestMember::Source(source) => match source.body() {
                view::SourceBody::Raw(raw) => {
                    let (text, span) = (raw.text(), bytes(raw.span()));
                    Input::Inline {
                        text: text[2..text.len() - 2].into(),
                        raw_span: Some([span[0] + 2, span[1] - 2]),
                    }
                }
                view::SourceBody::String(text) => Input::Inline {
                    text: string(text)?,
                    raw_span: None,
                },
            },
        };
        input = Some(found);
    }
    let input = input.ok_or_else(|| error(test.span(), "test needs source or file"))?;
    let expect = expect.ok_or_else(|| error(test.span(), "test needs expectation"))?;
    if let Input::Inline { text, .. } = &input {
        validate_spans(text, &expect).map_err(|message| error(test.span(), message))?;
    }
    Ok(Case {
        name,
        span: bytes(test.span()),
        name_span: bytes(test.name().span()),
        input,
        expect,
    })
}
pub fn validate_spans(text: &str, expect: &Expectation) -> Result<(), String> {
    for diagnostic in expect.diagnostics.iter().flatten() {
        if let Some([start, end]) = diagnostic.span {
            if start > end
                || !text.is_char_boundary(start as usize)
                || !text.is_char_boundary(end as usize)
            {
                return Err("diagnostic span must be in bounds at UTF-8 boundaries".into());
            }
        }
    }
    Ok(())
}
pub fn parse_suite(text: &str) -> Result<Suite, SuiteError> {
    if text.len() > 8 * 1024 * 1024 {
        return Err(SuiteError {
            span: [0, 0],
            message: "suite exceeds 8 MiB".into(),
        });
    }
    let tree = tree::parse(
        text,
        Limits::default(),
        nitride_core::ParseOptions {
            strict_comments: true,
            ..Default::default()
        },
    )
    .map_err(|errors| error(errors[0].span, &errors[0].message))?;
    let root = tree.root();
    if root.version().text() != "1" {
        return Err(error(
            root.version().span(),
            "unsupported test suite version; expected 1",
        ));
    }
    let (mut project, mut tests) = (None, Vec::new());
    let mut names = std::collections::HashSet::new();
    for member in root.members() {
        match member {
            view::Member::Project(p) => {
                if project.is_some() {
                    return Err(error(p.span(), "repeated project declaration"));
                }
                let path = string(p.path())?;
                if path.is_empty() {
                    return Err(error(p.span(), "project path must not be empty"));
                }
                project = Some(path);
            }
            view::Member::Test(test) => {
                let case = case(test)?;
                if !names.insert(case.name.clone()) {
                    return Err(error(test.span(), "duplicate test name"));
                }
                tests.push(case);
            }
        }
    }
    if tests.is_empty() || tests.len() > 1000 {
        return Err(error(root.span(), "suite must contain 1..1000 tests"));
    }
    Ok(Suite {
        project: project.ok_or_else(|| error(root.span(), "suite needs one project"))?,
        tests,
    })
}
impl Case {
    pub fn metadata(&self) -> Value {
        json!({"name":self.name,"span":self.span,"name_span":self.name_span,"phase":self.expect.phase.name(),"source":match &self.input{Input::File(path)=>json!({"file":path}),Input::Inline{text,raw_span}=>json!({"text":text,"raw_span":raw_span})}})
    }
}
