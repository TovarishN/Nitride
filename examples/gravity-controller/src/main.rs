extern crate nitride as nitride_core;
#[allow(dead_code)]
mod language {
    include!(concat!(env!("OUT_DIR"), "/controller.rs"));
}

#[cfg(test)]
use nitride::numeric::Intrinsic;
use nitride::numeric::{InputSpec, OperationSpec, Plan};
mod constraint_demo;
mod correlation_demo;
mod joint_transitions_demo;
mod optimizer_demo;
mod partition_demo;
mod pipeline_demo;
mod proof_search_demo;
mod relation_demo;
mod synthesis_demo;
mod transitions_demo;
use nitride::{Engine, HostBinding, HostValue, Limits, Program};
use nitride_codegen::ProgramSource;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Counter;
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: Counter = Counter;

const SOURCES: &[&str] = &[
    include_str!("../language/config.control"),
    include_str!("../language/control.control"),
];
const TYPES: &[&str] = &[
    "Core.Scalar",
    "GravityController.Angle",
    "GravityController.AngularVelocity",
    "GravityController.Stiffness",
    "GravityController.Damping",
    "GravityController.Torque",
    "GravityController.Duration",
];
const INPUTS: &[InputSpec<'static>] = &[
    InputSpec {
        kind: "value",
        name: "target",
        ty: TYPES[1],
        handler: "input",
    },
    InputSpec {
        kind: "value",
        name: "position",
        ty: TYPES[1],
        handler: "input",
    },
    InputSpec {
        kind: "value",
        name: "velocity",
        ty: TYPES[2],
        handler: "input",
    },
    InputSpec {
        kind: "value",
        name: "stiffness",
        ty: TYPES[3],
        handler: "input",
    },
    InputSpec {
        kind: "value",
        name: "damping",
        ty: TYPES[4],
        handler: "input",
    },
    InputSpec {
        kind: "value",
        name: "limit",
        ty: TYPES[5],
        handler: "input",
    },
];

fn profile() -> nitride::semantic_profile::SemanticProfile<'static> {
    nitride::semantic_profile::SemanticProfile::parse(
        include_str!("../language/Gravity.nsem"),
        &language::LANGUAGE,
    )
    .unwrap()
}

fn specs() -> Vec<OperationSpec<'static>> {
    let profile = profile();
    assert_eq!(profile.numeric_types().len(), TYPES.len());
    assert!(TYPES.iter().all(|ty| profile.numeric_types().contains(ty)));
    profile.operations().to_vec()
}

fn compile(sources: &[&str]) -> (Program<'static>, ProgramSource) {
    let source = ProgramSource::join(sources).unwrap();
    let engine = Engine::new(&language::LANGUAGE);
    for part in sources {
        engine.parse(part).unwrap();
    }
    let program = engine.compile(source.text()).unwrap();
    (program, source)
}

fn interpret(program: &Program<'static>, inputs: [f64; 6]) -> f64 {
    // Independent host implementation, intentionally not Intrinsic::apply.
    let bindings: Vec<_> = program
        .language
        .operations
        .iter()
        .zip(program.language.handlers)
        .map(|(sig, handler)| {
            let handler = *handler;
            HostBinding::new(*sig, move |v| {
                Ok(match handler {
                    "identity" => v[0],
                    "neg" => -v[0],
                    "add" => v[0] + v[1],
                    "div" => v[0] / v[1],
                    "sub" => v[0] - v[1],
                    "mul" => v[0] * v[1],
                    "min" => {
                        if v[0] < v[1] {
                            v[0]
                        } else {
                            v[1]
                        }
                    }
                    "max" => {
                        if v[0] > v[1] {
                            v[0]
                        } else {
                            v[1]
                        }
                    }
                    _ => panic!("unknown handler"),
                })
            })
        })
        .collect();
    let values: Vec<_> = INPUTS
        .iter()
        .zip(inputs)
        .map(|(i, v)| HostValue::new(i.kind, i.name, i.ty, move || Ok(v)))
        .collect();
    nitride::execute_with_values(program, &bindings, &values, Limits::default())
        .unwrap()
        .values[0]
        .number()
        .unwrap()
}

fn sample(step: usize) -> [f64; 6] {
    [
        (step / 80 % 17) as f64 * 0.125,
        (step % 31) as f64 * 0.0625 - 1.0,
        (step % 11) as f64 * 0.125 - 0.5,
        16.0 + (step / 10000 % 3) as f64,
        2.0,
        8.0,
    ]
}

fn handwritten(input: [f64; 6]) -> f64 {
    let desired = input[3] * (input[0] - input[1]) - input[4] * input[2];
    let upper = if input[5] < desired {
        input[5]
    } else {
        desired
    };
    if -input[5] > upper { -input[5] } else { upper }
}

fn benchmark(plan: &Plan, program: &Program<'static>) {
    let mut runner = plan.runner();
    let mut checksum = 0.0;
    for step in 0..1024 {
        let inputs = sample(step);
        assert_eq!(
            runner.evaluate(&inputs).unwrap()[0].to_bits(),
            interpret(program, inputs).to_bits()
        );
    }
    for step in 0..1_000_000 {
        let input = sample(step);
        assert_eq!(
            runner.evaluate(&input).unwrap()[0].to_bits(),
            handwritten(input).to_bits()
        );
    }
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let start = Instant::now();
    for step in 0..1_000_000 {
        checksum += std::hint::black_box(
            runner
                .evaluate(&std::hint::black_box(sample(step)))
                .unwrap()[0],
        );
    }
    let elapsed = start.elapsed();
    let allocations = ALLOCATIONS.load(Ordering::Relaxed) - before;
    assert_eq!(allocations, 0);
    println!(
        "rust steps=1000000 checksum={checksum:.17} elapsed_ns={} allocations={allocations}",
        elapsed.as_nanos()
    );
}

fn constraint_example() -> nitride::constraints::SearchResult {
    use nitride::constraints::{Constraints, GridSearch, Relation};
    use nitride::semantic_graph::Graph;
    let (program, _) = compile(&[include_str!("../language/constraints.control")]);
    let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
    let [position, min, max, torque, limit] = graph.outputs() else {
        panic!("unexpected constraint expression count");
    };
    let mut constraints = Constraints::new(&graph);
    let lower = constraints
        .compare(*position, Relation::AtLeast, *min)
        .unwrap();
    let upper = constraints
        .compare(*position, Relation::AtMost, *max)
        .unwrap();
    let effort = constraints
        .compare(*torque, Relation::AtMost, *limit)
        .unwrap();
    let root = constraints.all(&[lower, upper, effort]).unwrap();
    constraints
        .solve_grid(GridSearch {
            root,
            objective: *torque,
            inputs: &[0.75, 0.0, 0.0, 16.0, 2.0, 8.0],
            slot: 1,
            ty: TYPES[1],
            min: -1.0,
            max: 1.0,
            samples: 81,
        })
        .unwrap()
}

fn schedule_source() -> String {
    use std::fmt::Write;
    let mut source = String::new();
    for i in 0..400 {
        writeln!(source, "let angle{i}: Angle = error(target, angle({i}));").unwrap();
    }
    source.push_str("damper(damping, velocity); angle399;");
    source
}

fn schedule_benchmark() {
    use nitride::numeric::{Schedule, Workload};
    let source = schedule_source();
    let (program, _) = compile(&[&source]);
    let plan = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
    let choice = plan.recommend_schedule(Workload::SingleInput(2));
    assert_eq!(choice.schedule, Schedule::Sparse);
    println!("schedule choice={choice:?}");
    for dense in [false, true] {
        for repeat in 0..3 {
            for schedule in if repeat % 2 == 0 {
                [Schedule::Scan, Schedule::Sparse]
            } else {
                [Schedule::Sparse, Schedule::Scan]
            } {
                let mut runner = plan.runner_with_schedule(schedule);
                let mut input = [0.5, 0.25, 0.0, 16.0, 2.0, 8.0];
                runner.evaluate(&input).unwrap();
                let before = ALLOCATIONS.load(Ordering::Relaxed);
                let start = Instant::now();
                let mut checksum = 0.0;
                for i in 0..20_000 {
                    input[2] = (i % 31) as f64 * 0.125;
                    if dense {
                        input[0] = (i % 17) as f64 * 0.125;
                    }
                    checksum += std::hint::black_box(
                        runner.evaluate(std::hint::black_box(&input)).unwrap()[0],
                    );
                }
                let elapsed = start.elapsed().as_nanos();
                let allocations = ALLOCATIONS.load(Ordering::Relaxed) - before;
                assert_eq!(allocations, 0);
                println!(
                    "schedule dense={dense} mode={schedule:?} repeat={repeat} elapsed_ns={elapsed} checksum={checksum} allocations={allocations}"
                );
            }
        }
    }
}

fn rewrite_fixture(path: Option<&std::path::Path>) {
    use nitride::semantic_graph::Graph;
    use std::fmt::Write;
    let (program, _) = compile(&[include_str!("../language/rewrite.control")]);
    let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
    let baseline = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
    let optimized = graph.plan();
    let count = |p: &Plan| p.nodes().iter().filter(|n| n.is_computation()).count();
    assert_eq!(graph.rewrites().len(), 7);
    let mut a = baseline.runner();
    let mut b = optimized.runner();
    let mut c = graph.evaluator();
    let mut seed = 0xa723b51c9f8d6432u64;
    let mut finite = || {
        loop {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let value = f64::from_bits(seed);
            if value.is_finite() {
                return value;
            }
        }
    };
    for i in 0..4096 {
        let v = match i {
            0 => 0.0,
            1 => -0.0,
            2 => f64::MAX,
            3 => -f64::MAX,
            4 => f64::from_bits(1),
            _ => finite(),
        };
        let input = [v, finite(), finite(), 0.0, 0.0, v];
        let x = a.evaluate(&input).unwrap();
        let y = b.evaluate(&input).unwrap();
        let z = c.evaluate(&input).unwrap();
        assert!(
            x.iter()
                .zip(y)
                .zip(graph.outputs())
                .all(|((x, y), &id)| x.to_bits() == y.to_bits() && x.to_bits() == z[id].to_bits())
        );
        let (av, af) = a.trace().unwrap();
        let (bv, bf) = b.trace().unwrap();
        assert_eq!(af, bf);
        assert!(av.iter().zip(bv).all(|(x, y)| x.to_bits() == y.to_bits()));
    }
    let input = [2.0, 0.0, 2.0, f64::MAX, f64::MAX, 8.0];
    assert_eq!(
        a.evaluate(&input).unwrap_err(),
        b.evaluate(&input).unwrap_err()
    );
    if let Some(path) = path {
        let path = path.join("rewrites");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("NitrideNumericPlan.cs"), optimized.emit_csharp()).unwrap();
        std::fs::write(
            path.join("BaselineNumericPlan.cs"),
            baseline
                .emit_csharp()
                .replace("NitrideNumericPlan", "BaselineNumericPlan"),
        )
        .unwrap();
        let mut report = String::from(
            "rule\tprofile-start\tprofile-end\tterm\tprogram-start\tprogram-end\treplacement\n",
        );
        for r in graph.rewrites() {
            writeln!(
                report,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                r.rule,
                r.rule_span[0],
                r.rule_span[1],
                r.term,
                r.program_span[0],
                r.program_span[1],
                r.replacement
            )
            .unwrap();
        }
        std::fs::write(path.join("rewrite-evidence.tsv"), report).unwrap();
    }
    println!(
        "guarded rewrites={} computations_before={} computations_after={} differential_cases=4096",
        graph.rewrites().len(),
        count(&baseline),
        count(optimized)
    );
}

fn main() {
    let (program, source) = compile(SOURCES);
    let graph =
        nitride::semantic_graph::Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
    let plan = graph.plan();
    if let Some(path) = std::env::args_os().nth(1) {
        let path = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("NitrideNumericPlan.cs"), plan.emit_csharp()).unwrap();
        std::fs::write(path.join("semantic-graph.dot"), graph.dot()).unwrap();
        let mut map = String::from("node\ttype\tdependencies\torigin\tstart\tend\n");
        use std::fmt::Write;
        for (i, node) in plan.nodes().iter().enumerate() {
            for &(span, rewrite) in &node.origins {
                let (file, local) = if rewrite {
                    ("rewrite".to_owned(), span)
                } else {
                    let (file, local) = source.locate(span).unwrap();
                    (
                        ["config.control", "control.control"][file].to_owned(),
                        local,
                    )
                };
                writeln!(
                    map,
                    "{i}\t{}\t{:016x}\t{file}\t{}\t{}",
                    node.ty, node.dependencies, local[0], local[1]
                )
                .unwrap();
            }
        }
        std::fs::write(path.join("provenance.tsv"), map).unwrap();
        rewrite_fixture(Some(&path));
        synthesis_demo::run(Some(&path));
        constraint_demo::run(Some(&path));
        optimizer_demo::run(Some(&path));
        pipeline_demo::run(Some(&path));
        proof_search_demo::run(Some(&path));
        correlation_demo::run(Some(&path));
        partition_demo::run(Some(&path));
        transitions_demo::run(Some(&path));
        joint_transitions_demo::run(Some(&path));
    }
    benchmark(plan, &program);
    if std::env::var_os("NITRIDE_SCHEDULE_BENCH").is_some() {
        schedule_benchmark();
    }
    if std::env::args_os().nth(1).is_none() {
        rewrite_fixture(None);
        synthesis_demo::run(None);
        constraint_demo::run(None);
        optimizer_demo::run(None);
        pipeline_demo::run(None);
        proof_search_demo::run(None);
        correlation_demo::run(None);
        partition_demo::run(None);
        transitions_demo::run(None);
        joint_transitions_demo::run(None);
    }
    relation_demo::run();
    let result = constraint_example();
    println!(
        "constraints status={:?} best={:?} feasible={}/{}",
        result.status, result.best, result.feasible_samples, result.samples
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitride::numeric::RunError;

    #[test]
    fn declarative_profile_checks_exact_catalog_contract() {
        use nitride::semantic_profile::{Differentiation, SemanticProfile};
        let source = include_str!("../language/Gravity.nsem");
        let p = profile();
        assert_eq!(p.operations().len(), language::LANGUAGE.operations.len());
        assert_eq!(
            p.differentiation("GravityController.Upper"),
            Some(Differentiation::Piecewise)
        );
        for (from, to) in [
            ("semantic 1", "semantic 2"),
            ("finite Core.Scalar", "finite Bogus"),
            (
                "GravityController.Angle Core.Scalar",
                "GravityController.Bogus Core.Scalar",
            ),
            ("Angle Core.Scalar ->", "Angle GravityController.Angle ->"),
            ("identity smooth", "neg smooth"),
            ("min piecewise", "min smooth"),
            (
                "finite GravityController.Duration",
                "finite GravityController.Angle",
            ),
        ] {
            let invalid = source.replacen(from, to, 1);
            let d = SemanticProfile::parse(&invalid, &language::LANGUAGE).unwrap_err();
            assert_eq!(d[0].category, "semantic-profile");
            let [start, end] = d[0].span;
            assert!(start < end && end as usize <= invalid.len());
            assert!(
                invalid.is_char_boundary(start as usize) && invalid.is_char_boundary(end as usize)
            );
        }
        let mut handlers = language::LANGUAGE.handlers.to_vec();
        let unused = language::LANGUAGE
            .operations
            .iter()
            .position(|op| op.id == "GravityController.Duration")
            .unwrap();
        handlers[unused] = "changed";
        let stale_catalog = nitride::Language {
            handlers: &handlers,
            ..language::LANGUAGE
        };
        let program = Engine::new(&stale_catalog).compile("target;").unwrap();
        let stale =
            nitride::semantic_graph::Graph::compile_profile(&program, INPUTS, &p).unwrap_err();
        assert_eq!(stale[0].category, "semantic-profile");
        let disabled = source.replace("min piecewise", "min disabled");
        let p = SemanticProfile::parse(&disabled, &language::LANGUAGE).unwrap();
        assert_eq!(
            p.differentiation("GravityController.Upper"),
            Some(Differentiation::Disabled)
        );
    }

    #[test]
    fn declarative_capabilities_query_and_enforce_derivative_policy() {
        use nitride::{
            autodiff::{Differentiator, Error, TiePolicy},
            semantic_graph::Graph,
            semantic_profile::{Differentiation, SemanticProfile},
        };
        let (program, _) = compile(SOURCES);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let forces: Vec<_> = graph.with_tag("actuator-effort").collect();
        assert_eq!(forces.len(), 2);
        assert!(forces.iter().all(|&id| graph.nodes()[id].ty == TYPES[5]));
        assert_eq!(graph.with_tag("nonexistent").count(), 0);
        let source = include_str!("../language/Gravity.nsem");
        for bad in [
            "has GravityController.Spring unknown",
            "capability actuator-effort",
            "has GravityController.Spring actuator-effort",
            "has GravityController.Unknown actuator-effort",
        ] {
            assert!(
                SemanticProfile::parse(&format!("{source}\n{bad}"), &language::LANGUAGE).is_err()
            );
        }
        let source = source.replace("mul smooth", "mul disabled");
        let p = SemanticProfile::parse(&source, &language::LANGUAGE).unwrap();
        let graph = Graph::compile_profile(&program, INPUTS, &p).unwrap();
        assert!(
            graph
                .with_tag("actuator-effort")
                .all(|id| graph.nodes()[id].differentiation == Differentiation::Disabled)
        );
        let out = graph.outputs()[0];
        let mut diff = Differentiator::new(&graph);
        let input = [0.5, 0.25, 0.0, 16.0, 2.0, 8.0];
        assert!(matches!(
            diff.partial(out, 0, &input, TiePolicy::Reject),
            Err(Error::Disabled { .. })
        ));
        // A disabled term does not prevent independent or inactive derivatives.
        let saturated = [2.0, 0.0, 0.0, 16.0, 2.0, 8.0];
        assert_eq!(
            diff.partial(out, 0, &saturated, TiePolicy::Reject)
                .unwrap()
                .slope,
            0.0
        );
        assert_eq!(
            diff.partial(out, 5, &input, TiePolicy::Reject)
                .unwrap()
                .slope,
            0.0
        );
    }

    #[test]
    fn all_guarded_templates_differential() {
        rewrite_fixture(None);
        synthesis_demo::run(None);
    }

    #[test]
    fn guarded_rewrites_preserve_bits_failure_order_and_provenance() {
        use nitride::semantic_graph::{Graph, Term};
        use nitride::semantic_profile::SemanticProfile;
        let source = include_str!("../language/Gravity.nsem");
        for bad in [
            "rewrite unsafe GravityController.AddAngle add-zero",
            "rewrite unsafe GravityController.Angle identity",
            "rewrite unsafe GravityController.Spring multiply-one",
            "rewrite unsafe GravityController.Upper max-self",
            "rewrite redundant-upper GravityController.Lower max-self",
        ] {
            assert!(
                SemanticProfile::parse(&format!("{source}\n{bad}"), &language::LANGUAGE).is_err(),
                "{bad}"
            );
        }
        let (program, _) = compile(&[
            "negate(negate(limit)); upper(limit, limit); lower(limit, limit); divide(target, 1); divide(target, 2);",
        ]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let baseline = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
        let optimized = graph.plan();
        assert_eq!(graph.rewrites().len(), 4);
        assert_eq!(
            baseline
                .nodes()
                .iter()
                .filter(|n| n.is_computation())
                .count()
                - optimized
                    .nodes()
                    .iter()
                    .filter(|n| n.is_computation())
                    .count(),
            4
        );
        for r in graph.rewrites() {
            assert!(matches!(graph.nodes()[r.term].term, Term::Operation { .. }));
            assert_eq!(r.program_span, graph.nodes()[r.term].span);
            assert!(source[r.rule_span[0] as usize..r.rule_span[1] as usize].contains(&r.rule));
            assert_eq!(graph.nodes()[r.term].ty, graph.nodes()[r.replacement].ty);
        }
        let mut old = baseline.runner();
        let mut new = optimized.runner();
        let mut reference = graph.evaluator();
        for v in [
            0.0,
            -0.0,
            f64::MAX,
            -f64::MAX,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            -17.25,
        ] {
            let input = [v, 0.0, 0.0, 16.0, 2.0, v];
            let a = old.evaluate(&input).unwrap();
            let b = new.evaluate(&input).unwrap();
            let c = reference.evaluate(&input).unwrap();
            assert!(
                a.iter()
                    .zip(b)
                    .zip(graph.outputs())
                    .all(|((a, b), &id)| a.to_bits() == b.to_bits()
                        && a.to_bits() == c[id].to_bits())
            );
            assert_eq!(old.trace().unwrap().1, new.trace().unwrap().1);
        }
        // A rewrite must not erase a failing original operand.
        let (program, _) =
            compile(&["divide(divide(target, 0), 1); negate(negate(spring(stiffness, target)));"]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let baseline = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
        let input = [2.0, 0.0, 0.0, f64::MAX, 2.0, 8.0];
        let expected = baseline.runner().evaluate(&input).unwrap_err();
        assert_eq!(
            graph.plan().runner().evaluate(&input).unwrap_err(),
            expected
        );
        assert_eq!(graph.evaluator().evaluate(&input).unwrap_err(), expected);
        assert_eq!(graph.rewrites().len(), 2);
    }

    #[test]
    fn sparse_schedule_preserves_trace_and_failure_order() {
        use nitride::numeric::{Schedule, Workload};
        use nitride::semantic_graph::Graph;
        let source = schedule_source();
        let (program, _) = compile(&[&source]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let plan = graph.plan();
        assert_eq!(
            plan.recommend_schedule(Workload::SingleInput(2)).schedule,
            Schedule::Sparse
        );
        assert_eq!(
            plan.recommend_schedule(Workload::SingleInput(0)).schedule,
            Schedule::Scan
        );
        assert_eq!(
            plan.recommend_schedule(Workload::MixedOrDense).schedule,
            Schedule::Scan
        );
        let mut scan = plan.runner();
        let mut sparse = plan.runner_with_schedule(Schedule::Sparse);
        let mut reference = graph.evaluator();
        let mut input = [0.5, 0.25, 0.0, 16.0, 2.0, 8.0];
        for i in 0..128 {
            input[2] = if i % 13 == 0 { -0.0 } else { i as f64 };
            if i % 7 == 0 {
                input[0] += 1.0;
            }
            if i == 64 {
                input[2] = f64::MAX;
            }
            if i == 80 {
                input[2] = f64::NAN;
            }
            let a = scan.evaluate(&input);
            let b = sparse.evaluate(&input);
            let c = reference.evaluate(&input);
            match (a, b, c) {
                (Ok(a), Ok(b), Ok(c)) => {
                    for ((x, y), &id) in a.iter().zip(b).zip(plan.outputs()) {
                        assert_eq!(x.to_bits(), y.to_bits());
                        assert_eq!(x.to_bits(), c[id].to_bits());
                    }
                    let (a, af) = scan.trace().unwrap();
                    let (b, bf) = sparse.trace().unwrap();
                    assert_eq!(af, bf);
                    assert!(a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()));
                }
                (Err(a), Err(b), Err(c)) => {
                    assert_eq!(a, b);
                    assert_eq!(a, c);
                    assert!(sparse.trace().is_none());
                }
                _ => panic!("schedule parity failure"),
            }
        }
    }

    #[test]
    fn autodiff_slopes_and_kinks() {
        use nitride::autodiff::{Differentiator, Error, TiePolicy};
        use nitride::semantic_graph::Graph;
        let (program, _) = compile(SOURCES);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let out = graph.outputs()[0];
        let mut diff = Differentiator::new(&graph);
        let mut reference = graph.evaluator();
        let input = [0.5, 0.25, 0.0, 16.0, 2.0, 8.0];
        for (slot, expected) in [16.0, -16.0, -2.0, 0.25, 0.0, 0.0].into_iter().enumerate() {
            let p = diff.partial(out, slot, &input, TiePolicy::Reject).unwrap();
            assert_eq!(p.slope, expected);
            let mut plus = input;
            let mut minus = input;
            plus[slot] += 1e-5;
            minus[slot] -= 1e-5;
            let a = reference.evaluate(&plus).unwrap()[out];
            let b = reference.evaluate(&minus).unwrap()[out];
            assert!((p.slope - (a - b) / 2e-5).abs() < 1e-8);
        }
        let sat = [2.0, 0.0, 0.0, 16.0, 2.0, 8.0];
        assert_eq!(
            diff.partial(out, 0, &sat, TiePolicy::Reject).unwrap().slope,
            0.0
        );
        assert_eq!(
            diff.partial(out, 5, &sat, TiePolicy::Reject).unwrap().slope,
            1.0
        );
        let tie = [0.5, 0.0, 0.0, 16.0, 2.0, 8.0];
        assert!(matches!(
            diff.partial(out, 0, &tie, TiePolicy::Reject),
            Err(Error::Nonsmooth { .. })
        ));
        let selected = diff
            .partial(out, 0, &tie, TiePolicy::SelectedBranch)
            .unwrap();
        assert_eq!(selected.slope, 16.0);
        assert!(selected.selected_tie);
        assert_eq!(
            diff.partial(out, 6, &tie, TiePolicy::Reject),
            Err(Error::UnknownInput(6))
        );
        assert_eq!(
            diff.partial(usize::MAX, 0, &tie, TiePolicy::Reject),
            Err(Error::UnknownTerm(usize::MAX))
        );
        let (program, _) = compile(&[
            "divide(add(target, position), 2); upper(limit, lower(negate(limit), spring(stiffness, target)));",
        ]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let mut diff = Differentiator::new(&graph);
        assert_eq!(
            diff.partial(graph.outputs()[0], 0, &tie, TiePolicy::Reject)
                .unwrap()
                .slope,
            0.5
        );
        let (program, _) =
            compile(&["upper(negate(limit), lower(limit, spring(stiffness, target)));"]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        assert_eq!(
            Differentiator::new(&graph)
                .partial(graph.outputs()[0], 0, &tie, TiePolicy::Reject)
                .unwrap()
                .slope,
            0.0
        );
        let (program, _) =
            compile(&["subtract(spring(stiffness, target), negate(spring(stiffness, target)));"]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let zero = [0.0, 0.0, 0.0, f64::MAX, 2.0, 8.0];
        assert!(matches!(
            Differentiator::new(&graph).partial(graph.outputs()[0], 0, &zero, TiePolicy::Reject),
            Err(Error::Nonfinite { .. })
        ));
        let (program, _) = compile(&["divide(target, 0);"]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        assert!(matches!(
            Differentiator::new(&graph).partial(graph.outputs()[0], 0, &tie, TiePolicy::Reject),
            Err(Error::Evaluation(_))
        ));
    }

    #[test]
    fn constraints_grid_and_diagnostics() {
        use nitride::constraints::{Constraints, Error, GridSearch, Relation, SearchStatus};
        use nitride::semantic_graph::Graph;
        let result = constraint_example();
        assert_eq!(result.status, SearchStatus::SampledOptimum);
        let best = result.best.unwrap();
        assert!((best.input - 0.75).abs() < 1e-12);
        assert!(best.objective < 1e-12);
        assert_eq!(result.invalid_samples, 0);
        assert!(result.evidence.unwrap().holds);
        let (program, _) = compile(&[include_str!("../language/constraints.control")]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        let [position, min, max, torque, limit] = graph.outputs() else {
            panic!()
        };
        let mut c = Constraints::new(&graph);
        assert!(matches!(
            c.compare(*position, Relation::AtMost, *torque),
            Err(Error::TypeMismatch { .. })
        ));
        assert_eq!(
            c.compare(*position, Relation::Within(f64::NAN), *min),
            Err(Error::InvalidTolerance)
        );
        assert_eq!(c.not(999), Err(Error::UnknownPredicate(999)));
        assert_eq!(c.all(&[]), Err(Error::EmptyGroup));
        let lower = c.compare(*position, Relation::AtLeast, *min).unwrap();
        let upper = c.compare(*position, Relation::AtMost, *max).unwrap();
        let effort = c.compare(*torque, Relation::AtMost, *limit).unwrap();
        let within = c.compare(*position, Relation::Within(0.25), *max).unwrap();
        let root = c.all(&[lower, upper, effort, within]).unwrap();
        let not_lower = c.not(lower).unwrap();
        let tautology = c.any(&[lower, not_lower]).unwrap();
        let fixed = [0.75, 0.0, 0.0, 16.0, 2.0, 8.0];
        assert!(c.evaluate(tautology, &fixed).unwrap().holds);
        let failed = c.evaluate(root, &fixed).unwrap();
        assert!(!failed.holds);
        assert!(
            failed
                .comparisons
                .iter()
                .any(|a| !a.holds && a.lhs_span == graph.nodes()[a.lhs].span)
        );
        let search = |inputs, ty| GridSearch {
            root,
            objective: *torque,
            inputs,
            slot: 1,
            ty,
            min: -1.0,
            max: -0.5,
            samples: 5,
        };
        let absent = c.solve_grid(search(&fixed, TYPES[1])).unwrap();
        assert_eq!(absent.status, SearchStatus::NoFeasibleSample);
        assert!(absent.best.is_none());
        assert_eq!(absent.invalid_samples, 0);
        assert!(matches!(
            c.solve_grid(search(&fixed, TYPES[5])),
            Err(Error::InputTypeMismatch { .. })
        ));
        let overflow = [0.75, 0.0, 0.0, f64::MAX, 2.0, 8.0];
        let invalid = c.solve_grid(search(&overflow, TYPES[1])).unwrap();
        assert_eq!(invalid.invalid_samples, 5);
        assert!(invalid.first_failed.is_some());
        assert!(invalid.evidence.is_none());
    }

    #[test]
    fn typed_units_and_cross_file_source() {
        let engine = Engine::new(&language::LANGUAGE);
        for invalid in [
            "error(duration(1), position);",
            "spring(damping, target);",
            "upper(position, limit);",
        ] {
            assert!(engine.compile(invalid).is_err(), "{invalid}");
        }
        let (program, map) = compile(SOURCES);
        let plan = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
        assert_eq!(
            map.locate(plan.nodes()[plan.outputs()[0]].span).unwrap().0,
            1
        );
        assert!(plan.nodes().iter().all(|n| !n.origins.is_empty()));
        assert!(plan.nodes().iter().any(|n| n.dependencies == 1 << 5));
    }

    #[test]
    fn runtime_parity_cache_and_failures() {
        let (program, _) = compile(SOURCES);
        let plan = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
        let mut runner = plan.runner();
        for step in 0..1024 {
            let input = sample(step);
            assert_eq!(
                runner.evaluate(&input).unwrap()[0].to_bits(),
                interpret(&program, input).to_bits()
            );
            let _ = runner.evaluate(&input).unwrap();
            assert!(runner.trace().unwrap().1.iter().all(|v| !v));
        }
        let mut input = [0.5, 0.25, 0.0, 16.0, 2.0, 8.0];
        assert_eq!(runner.evaluate(&input).unwrap(), &[4.0]);
        input[1] = -1.0;
        assert_eq!(runner.evaluate(&input).unwrap(), &[8.0]);
        let (_, flags) = runner.trace().unwrap();
        assert!(
            flags
                .iter()
                .zip(plan.nodes())
                .all(|(flag, node)| *flag == (node.dependencies & 2 != 0))
        );
        input[1] = f64::NAN;
        assert_eq!(runner.evaluate(&input), Err(RunError::NonfiniteInput(1)));
        assert!(runner.trace().is_none());
        input[1] = -1.0;
        assert_eq!(runner.evaluate(&input).unwrap(), &[8.0]);
        assert!(runner.trace().unwrap().1.iter().all(|flag| *flag));
        input[3] = f64::MAX;
        assert!(matches!(
            runner.evaluate(&input),
            Err(RunError::NonfiniteNode(_))
        ));
        input[3] = 16.0;
        assert_eq!(runner.evaluate(&input).unwrap(), &[8.0]);
    }

    #[test]
    fn semantic_graph_has_original_operations_and_dependency_queries() {
        use nitride::semantic_graph::{Capability, Graph, Term};
        let (program, map) = compile(SOURCES);
        let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        assert_eq!(graph.inputs()[0].name, "target");
        assert_eq!(graph.nodes().len(), program.nodes.len());
        let output = graph.outputs()[0];
        assert_eq!(graph.nodes()[output].ty, TYPES[5]);
        assert_eq!(graph.nodes()[output].dependencies, 0b111111);
        assert_eq!(
            graph.nodes()[output].term.capability(),
            Capability::Piecewise
        );
        assert_eq!(map.locate(graph.nodes()[output].span).unwrap().0, 1);
        for (i, node) in graph.nodes().iter().enumerate() {
            for operand in node.term.operands() {
                assert!(*operand < i);
                assert!(graph.users(*operand).unwrap().contains(&i));
            }
        }
        let affected: Vec<_> = graph.affected(5).collect();
        assert!(affected.contains(&output));
        assert!(
            affected
                .iter()
                .any(|&id| matches!(graph.nodes()[id].term, Term::Input(5)))
        );
        assert_eq!(graph.affected(64).count(), 0);
        let graph2 = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
        assert_eq!(graph.dot(), graph2.dot());
        assert!(graph.dot().contains("GravityController.Spring"));
        let mut reference = graph.evaluator();
        let mut optimized = graph.plan().runner();
        for step in 0..1024 {
            let input = sample(step);
            let values = reference.evaluate(&input).unwrap();
            assert_eq!(
                values[output].to_bits(),
                optimized.evaluate(&input).unwrap()[0].to_bits()
            );
        }
        let (constant_program, _) = compile(&["angle(1); angle(1);"]);
        let constant = Graph::compile_profile(&constant_program, INPUTS, &profile()).unwrap();
        assert_eq!(
            constant
                .nodes()
                .iter()
                .filter(|n| matches!(&n.term, Term::Operation { .. }))
                .count(),
            2
        );
        assert_eq!(
            constant
                .plan()
                .nodes()
                .iter()
                .filter(|n| n.is_computation())
                .count(),
            0
        );
        assert!(Graph::compile(&program, INPUTS, &[], TYPES).is_err());
    }

    #[test]
    fn input_contract_and_signed_zero() {
        let (mut program, _) = compile(&["target;"]);
        let default_values = nitride::host::host_values(program.language, 0.0);
        assert!(
            default_values.is_empty(),
            "fixture must never fabricate runtime inputs"
        );
        assert!(nitride::preflight(&program, &[]).is_err());
        let plan = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
        let mut runner = plan.runner();
        let mut input = [0.0; 6];
        assert_eq!(
            runner.evaluate(&input).unwrap()[0].to_bits(),
            0.0f64.to_bits()
        );
        input[0] = -0.0;
        assert_eq!(
            runner.evaluate(&input).unwrap()[0].to_bits(),
            (-0.0f64).to_bits()
        );
        assert!(runner.trace().unwrap().1[0]);
        assert_eq!(runner.evaluate(&[]), Err(RunError::InputCount));
        assert!(runner.trace().is_none());
        program.statements[0].value = u32::MAX;
        assert!(Plan::compile(&program, INPUTS, &specs(), TYPES).is_err());
    }

    #[test]
    fn fold_and_cse_and_closed_contract() {
        let (program, _) =
            compile(&["angle(1); angle(1); error(target, position); error(target, position);"]);
        let plan = Plan::compile(&program, INPUTS, &specs(), TYPES).unwrap();
        assert_eq!(
            plan.nodes().iter().filter(|n| n.is_computation()).count(),
            1
        );
        assert_eq!(plan.nodes().iter().filter(|n| n.is_constant()).count(), 2);
        let input = sample(0);
        let mut runner = plan.runner();
        assert_eq!(runner.evaluate(&input).unwrap(), &[1.0, 1.0, 1.0, 1.0]);
        let mut wrong = specs();
        wrong
            .iter_mut()
            .find(|op| op.signature.id.ends_with(".AngleError"))
            .unwrap()
            .handler = "other";
        assert!(Plan::compile(&program, INPUTS, &wrong, TYPES).is_err());
        let mut wrong_intrinsic = specs();
        wrong_intrinsic
            .iter_mut()
            .find(|op| op.signature.id.ends_with(".AngleError"))
            .unwrap()
            .intrinsic = Intrinsic::Add;
        assert!(Plan::compile(&program, INPUTS, &wrong_intrinsic, TYPES).is_err());
        assert!(Plan::compile(&program, INPUTS, &[], TYPES).is_err());
        let mut wrong_inputs = INPUTS.to_vec();
        wrong_inputs[0].handler = "other";
        assert!(Plan::compile(&program, &wrong_inputs, &specs(), TYPES).is_err());
    }
}
