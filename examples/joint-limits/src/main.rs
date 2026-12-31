extern crate nitride as nitride_core;
#[allow(dead_code)]
mod language {
    include!(concat!(env!("OUT_DIR"), "/limits.rs"));
}

use nitride::{Datum, Diagnostic, Engine, HirKind, HostBinding, Inputs, Limits, Program};
use nitride_codegen::ProgramSource;
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Debug, PartialEq, Eq, Clone)]
enum Origin {
    File { file: usize, span: [u32; 2] },
    Rewrite { span: [u32; 2] },
}
#[derive(Debug, PartialEq)]
enum Op {
    Constant(f64),
    Reference(u32),
    Angle(u32),
    Clamp(u32, u32),
}
#[derive(Debug, PartialEq)]
struct Instruction {
    op: Op,
    ty: String,
    origins: Vec<Origin>,
}
#[derive(Debug, PartialEq)]
struct EmittedProgram {
    instructions: Vec<Instruction>,
    statements: Vec<(u32, Option<u32>)>,
}
#[derive(Debug)]
struct Failure {
    file: usize,
    span: [u32; 2],
    message: String,
    calls: usize,
}
#[derive(Debug)]
struct Outcome {
    interpreted: Vec<f64>,
    emitted: Vec<f64>,
    trace: Vec<String>,
    emitted_trace: Vec<String>,
    instructions: EmittedProgram,
}

fn failure(map: &ProgramSource, diagnostic: &Diagnostic, calls: usize) -> Failure {
    let (file, span) = map.locate(diagnostic.span).unwrap_or((0, [0, 0]));
    Failure {
        file,
        span,
        message: diagnostic.message.clone(),
        calls,
    }
}

fn emit(program: &Program, map: &ProgramSource) -> Result<EmittedProgram, Failure> {
    let mut instructions = Vec::new();
    for (id, node) in program.nodes.iter().enumerate() {
        let unsupported = || {
            failure(
                map,
                &Diagnostic::new("emit", node.span, "unsupported joint-limit instruction"),
                0,
            )
        };
        let op = match &node.kind {
            HirKind::Constant(value) => Op::Constant(*value),
            HirKind::Reference(symbol) => Op::Reference(*symbol),
            HirKind::Operation { operation, args } => {
                let operands = &program.args[args.start as usize..args.end as usize];
                match (
                    program.language.operations[*operation as usize].id,
                    operands,
                ) {
                    ("JointLimits.Angle", [value]) => Op::Angle(*value),
                    ("JointLimits.Clamp", [target, upper]) => Op::Clamp(*target, *upper),
                    _ => return Err(unsupported()),
                }
            }
            _ => return Err(unsupported()),
        };
        let rewrite = program.origin_in_rewrite(id as u32);
        let origins = program
            .origins(id as u32)
            .iter()
            .enumerate()
            .map(|(i, &span)| {
                if rewrite.get(i).copied().unwrap_or(false) {
                    Ok(Origin::Rewrite { span })
                } else {
                    let (file, span) = map.locate(span).ok_or_else(unsupported)?;
                    Ok(Origin::File { file, span })
                }
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        instructions.push(Instruction {
            op,
            ty: node.ty.to_string(),
            origins,
        });
    }
    Ok(EmittedProgram {
        instructions,
        statements: program
            .statements
            .iter()
            .map(|s| (s.value, s.symbol))
            .collect(),
    })
}

fn evaluate(program: &EmittedProgram) -> (Vec<f64>, Vec<String>) {
    let mut values: Vec<f64> = vec![];
    let mut symbols = BTreeMap::new();
    let mut output = vec![];
    let mut trace = vec![];
    for &(root, symbol) in &program.statements {
        while values.len() <= root as usize {
            let instruction = &program.instructions[values.len()];
            let value = match instruction.op {
                Op::Constant(value) => value,
                Op::Reference(symbol) => symbols[&symbol],
                Op::Angle(input) => {
                    trace.push("JointLimits.Angle".to_owned());
                    values[input as usize]
                }
                Op::Clamp(target, upper) => {
                    trace.push("JointLimits.Clamp".to_owned());
                    values[target as usize].min(values[upper as usize])
                }
            };
            values.push(value);
        }
        let value = values[root as usize];
        if let Some(symbol) = symbol {
            symbols.insert(symbol, value);
        } else {
            output.push(value);
        }
    }
    (output, trace)
}

fn run(parts: &[&str]) -> Result<Outcome, Failure> {
    let engine = Engine::new(&language::LANGUAGE);
    let source = ProgramSource::join(parts).map_err(|message| Failure {
        file: 0,
        span: [0, 0],
        message,
        calls: 0,
    })?;
    for (file, part) in parts.iter().enumerate() {
        if let Err(error) = engine.parse(part) {
            let d = &error.diagnostics()[0];
            return Err(Failure {
                file,
                span: d.span,
                message: d.message.clone(),
                calls: 0,
            });
        }
    }
    let program = engine
        .compile(source.text())
        .map_err(|error| failure(&source, &error.diagnostics()[0], 0))?;
    let emitted = emit(&program, &source)?;
    let (values, emitted_trace) = evaluate(&emitted);

    let calls = Arc::new(AtomicUsize::new(0));
    let bindings: Vec<_> = language::LANGUAGE
        .operations
        .iter()
        .enumerate()
        .map(|(id, signature)| {
            let call = calls.clone();
            if signature.id == "JointLimits.Clamp" {
                HostBinding::contract(*signature, language::LANGUAGE.handlers[id], move |inputs| {
                    call.fetch_add(1, Ordering::Relaxed);
                    let Inputs::Values([Datum::Number(target), Datum::Number(upper)]) = inputs
                    else {
                        unreachable!("typed preflight")
                    };
                    Ok(Datum::Number(target.min(*upper)))
                })
            } else {
                HostBinding::new(*signature, move |args| {
                    call.fetch_add(1, Ordering::Relaxed);
                    Ok(args[0])
                })
            }
        })
        .collect();
    let interpreted = nitride::execute(&program, &bindings, Limits::default())
        .map_err(|error| failure(&source, &error.diagnostic, calls.load(Ordering::Relaxed)))?;
    Ok(Outcome {
        interpreted: interpreted
            .values
            .iter()
            .map(|d| d.number().unwrap())
            .collect(),
        emitted: values,
        trace: interpreted.trace.iter().map(|s| s.to_string()).collect(),
        emitted_trace,
        instructions: emitted,
    })
}

fn main() {
    let limits = include_str!("../language/limits.joint");
    let pose = include_str!("../language/pose.joint");
    match run(&[limits, pose]) {
        Ok(result) => {
            println!("Typed instructions: {:#?}", result.instructions);
            println!(
                "Interpreted: {:?}, trace {:?}",
                result.interpreted, result.trace
            );
            println!(
                "Emitted: {:?}, trace {:?}",
                result.emitted, result.emitted_trace
            );
        }
        Err(error) => {
            eprintln!(
                "File {}, bytes {:?}: {} ({} host calls)",
                error.file, error.span, error.message, error.calls
            );
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_emission_matches_interpreter_and_source_errors() {
        let limits = include_str!("../language/limits.joint");
        let pose = include_str!("../language/pose.joint");
        let outcome = run(&[limits, pose]).unwrap();
        assert_eq!(outcome.interpreted, vec![90.0]);
        assert_eq!(outcome.emitted, outcome.interpreted);
        assert_eq!(outcome.trace, outcome.emitted_trace);
        let outcome = run(&["let hip : Angle = angle(80);", pose]).unwrap();
        assert_eq!(outcome.emitted, vec![80.0]);
        for invalid in ["clamp(duration(120), hip);", "clamp(angle(120), missing);"] {
            let failure = run(&[limits, invalid]).unwrap_err();
            assert_eq!(failure.file, 1);
            assert_eq!(failure.calls, 0);
        }
    }
}
