//! Policy synthesis -> direct numeric lowering -> proof -> guarded optimization.
use super::{INPUTS, compile as compile_dsl, profile, synthesis_demo::render_plan};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    semantic_optimizer::{Interval, Variant, Weights},
    semantic_pipeline::{CompileOptions, CompileStatus, CompiledPolicy, ProofMode, compile},
    synthesis::{
        Request, RunError, Synthesis,
        constrained::{Policy, PolicyRequest, PolicyRunError},
    },
};
use std::{fmt::Write as _, path::Path};

const STRICT: &str = include_str!("../constraints/Strict.npolicy");
const FAST: &str = include_str!("../constraints/Fast.npolicy");
fn interval(min: f64, max: f64) -> Interval {
    Interval::new(min, max).unwrap()
}
fn sample(i: usize) -> [f64; 6] {
    [
        0.875 + (i % 9) as f64 / 64.0,
        0.0,
        0.875 + (i / 9 % 9) as f64 / 64.0,
        4.0,
        2.0,
        5.0 + (i % 4) as f64,
    ]
}
fn outside(i: usize, mut input: [f64; 6]) -> [f64; 6] {
    match i {
        0 => [-0.0, 0.0, 0.0, 4.0, 2.0, 0.0],
        1 => [0.0, -0.0, -0.0, 4.0, 2.0, -0.0],
        _ => {
            input[5] = 1.0;
            input
        }
    }
}
fn verify(compiled: &CompiledPolicy, mode: &str, export: Option<&Path>) {
    let fast = mode == "fast";
    let raw = compiled.selected_policy();
    let plan = raw.plan();
    assert_eq!(plan.outputs().len(), 1);
    assert_eq!(compiled.staged_roles().len(), 3); // torque + hidden limit and desired torque
    assert_eq!(compiled.preferred(), Variant::DomainSpecialized);
    assert_eq!(plan.cost(), if fast { 6 } else { 9 });
    let metrics = compiled.variants();
    assert_eq!(metrics[0].metrics.operations, if fast { 5 } else { 7 });
    assert_eq!(metrics[2].metrics.operations, if fast { 2 } else { 4 });
    assert_eq!(metrics[2].staged_slots, 3);
    let (source, provenance) = render_plan(plan); // independent test only; never used by pipeline compiler
    let (program, _) = compile_dsl(&[&source]);
    let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
    let mut checked = graph.evaluator();
    let mut original = raw.runner();
    let mut runner = compiled.runner();
    for i in 0..4096 {
        let input = sample(i);
        for (row, want) in [
            (input, Variant::DomainSpecialized),
            (outside(i, input), Variant::General),
        ] {
            let (variant, actual) = runner.evaluate(&row).unwrap();
            assert_eq!(variant, want);
            assert_eq!(actual.len(), 1);
            let expected = original.evaluate(&row).unwrap();
            let reference = checked.evaluate(&row).unwrap();
            assert_eq!(actual[0].to_bits(), expected[0].to_bits());
            assert_eq!(actual[0].to_bits(), reference[graph.outputs()[0]].to_bits());
            let spring = row[3] * (row[0] - row[1]);
            let desired = if fast {
                spring
            } else {
                spring - row[4] * row[2]
            };
            let upper = if row[5] < desired { row[5] } else { desired };
            let torque = if -row[5] > upper { -row[5] } else { upper };
            assert_eq!(actual[0].to_bits(), torque.to_bits());
        }
    }
    for (row, index) in [
        ([1.0, 0.0, 1.0, 4.0, 2.0, -1.0], 0),
        ([2.0, 0.0, 0.0, 4.0, 2.0, 8.0], 1),
    ] {
        let expected = PolicyRunError::Constraint {
            index,
            span: raw.constraints()[index].span,
        };
        assert_eq!(runner.evaluate(&row).unwrap_err(), expected);
        assert_eq!(original.evaluate(&row).unwrap_err(), expected);
    }
    if !fast {
        let row = [1.0, 0.0, 0.5, 4.0, 2.0, 0.0];
        let expected = PolicyRunError::Constraint {
            index: 2,
            span: raw.constraints()[2].span,
        };
        assert_eq!(runner.evaluate(&row).unwrap_err(), expected);
    }
    if mode == "wide" {
        // In the wider certified-finite domain, a numeric policy fails.
        // Optimized execution MUST still evaluate the hidden desired role.
        let row = [1.5, 0.0, 0.875, 4.0, 2.0, 5.0];
        assert!(
            row.iter()
                .zip(compiled.certificate().domain())
                .all(|(&x, &b)| b.contains(x))
        );
        let expected = PolicyRunError::Constraint {
            index: 1,
            span: raw.constraints()[1].span,
        };
        assert_eq!(runner.evaluate(&row).unwrap_err(), expected);
        assert_eq!(original.evaluate(&row).unwrap_err(), expected);
    }
    let overflow = [2.0, 0.0, 0.0, f64::MAX, 2.0, 8.0];
    let expected_error = original.evaluate(&overflow).unwrap_err();
    assert_eq!(runner.evaluate(&overflow).unwrap_err(), expected_error);
    assert_eq!(
        runner
            .evaluate(&[f64::NAN, 0.0, 0.0, 4.0, 2.0, 8.0])
            .unwrap_err(),
        PolicyRunError::Numeric(RunError::NonfiniteInput {
            slot: plan.inputs()[0]
        })
    );
    assert_eq!(
        runner.evaluate(&[]).unwrap_err(),
        PolicyRunError::Numeric(RunError::InputCount {
            expected: 6,
            actual: 0
        })
    );
    assert_eq!(
        runner.evaluate(&sample(0)).unwrap().0,
        Variant::DomainSpecialized
    );
    // Guarded calibration validates policy before measuring candidate cores.
    let rows: Vec<_> = (0..64).map(sample).collect();
    let refs: Vec<_> = rows.iter().map(|r| r.as_slice()).collect();
    let cal = compiled.calibrate(&refs, 3).unwrap();
    assert!(compiled.runner_with_variant(cal.fastest()).is_some());
    println!(
        "pipeline {mode}: cost {}, {} -> {} ops, {} public / {} staged values, proven={}, 8192 Rust/DSL/handwritten rows",
        plan.cost(),
        metrics[0].metrics.operations,
        metrics[2].metrics.operations,
        plan.outputs().len(),
        compiled.staged_roles().len(),
        compiled.certificate().all_proven()
    );
    if let Some(path) = export {
        let path = path.join("pipeline").join(mode);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("NitrideUnifiedPlan.cs"), compiled.emit_csharp()).unwrap();
        std::fs::write(path.join("selected.control"), source).unwrap();
        std::fs::write(path.join("plan.tsv"), provenance).unwrap();
        let mut report = String::new();
        for v in metrics {
            writeln!(report, "{v:?}").unwrap();
        }
        writeln!(
            report,
            "finite={} all_proven={}",
            compiled.certificate().all_finite(),
            compiled.certificate().all_proven()
        )
        .unwrap();
        for c in compiled.certificate().predicates() {
            writeln!(report, "{c:?}").unwrap();
        }
        for (term, origin) in compiled.origins().iter().enumerate() {
            writeln!(report, "term {term}: {origin:?}").unwrap();
        }
        for c in compiled.eliminations(compiled.preferred()).unwrap() {
            writeln!(report, "{c:?}").unwrap();
        }
        std::fs::write(path.join("certificate.txt"), report).unwrap();
        let PolicyRunError::Numeric(RunError::NonfiniteRule { rule, span }) = expected_error else {
            unreachable!()
        };
        std::fs::write(
            path.join("expected-failure-rule.txt"),
            format!("nonfinite rule {} at {}..{}", rule.0, span[0], span[1]),
        )
        .unwrap();
    }
}

pub(super) fn run(export: Option<&Path>) {
    let algebra = Algebra::parse(
        include_str!("../synthesis/Controller.nrel"),
        &[&super::language::LANGUAGE],
    )
    .unwrap();
    let profile = profile();
    let source = concat!(
        include_str!("../synthesis/Controller.nsynth"),
        include_str!("../constraints/Approximate.nsynth")
    );
    let synthesis = Synthesis::parse(source, &algebra, &[&profile]).unwrap();
    let inputs: Vec<_> = INPUTS
        .iter()
        .map(|i| synthesis.slot_id(i.name).unwrap())
        .collect();
    let goals = [synthesis.slot_id("torque").unwrap()];
    let context = [algebra.id("ValidTorqueLimit").unwrap()];
    let samples: &[&[f64]] = &[&sample(8), &sample(0)];
    let request = PolicyRequest {
        search: Request {
            available: &inputs,
            goals: &goals,
            context: &context,
            budget: 100_000,
            max_states: 4096,
        },
        samples,
    };
    let domain = [
        interval(0.875, 1.0),
        interval(0.0, 0.0),
        interval(0.875, 1.0),
        interval(4.0, 4.0),
        interval(2.0, 2.0),
        interval(4.0, 8.0),
    ];
    let options = CompileOptions {
        domain: &domain,
        weights: Weights {
            operations: 10,
            checks: 1,
            scratch_slots: 1,
        },
        proof_mode: ProofMode::RequireProven,
    };
    let strict = Policy::parse(STRICT, &synthesis).unwrap();
    let fast = Policy::parse(FAST, &synthesis).unwrap();
    for (p, mode) in [(&strict, "strict"), (&fast, "fast")] {
        let result = compile(p, request, options).unwrap();
        assert_eq!(result.status, CompileStatus::Compiled);
        let compiled = result.compiled.unwrap();
        assert!(compiled.certificate().all_proven());
        assert_eq!(
            compiled
                .selected_policy()
                .plan()
                .steps()
                .iter()
                .any(|s| s.rule.name == "spring-only"),
            mode == "fast"
        );
        verify(&compiled, mode, export);
    }
    let mut wide = domain;
    wide[0] = interval(0.875, 1.5);
    wide[5] = interval(5.0, 8.0);
    let result = compile(
        &strict,
        request,
        CompileOptions {
            domain: &wide,
            ..options
        },
    )
    .unwrap();
    assert_eq!(result.status, CompileStatus::SelectedPlanUnproven);
    assert!(result.compiled.is_none());
    assert!(result.certificate.as_ref().unwrap().all_finite());
    assert!(!result.certificate.unwrap().all_proven());
    let result = compile(
        &strict,
        request,
        CompileOptions {
            domain: &wide,
            proof_mode: ProofMode::RuntimeGuarded,
            ..options
        },
    )
    .unwrap();
    verify(&result.compiled.unwrap(), "wide", export);
    let tight = Policy::parse(
        &STRICT.replace(
            "budget work 9 scratch 56 steps 7",
            "budget work 6 scratch 40 steps 5",
        ),
        &synthesis,
    )
    .unwrap();
    assert_eq!(
        compile(&tight, request, options).unwrap().status,
        CompileStatus::NoPlan
    );
}

#[test]
fn unified_pipeline_selects_proves_optimizes_and_guards() {
    run(None);
}
