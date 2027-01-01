//! Correlated torque difference and redundant relative clamp, while retaining
//! the original guarded strategy outside the certificate.
use super::{INPUTS, compile as compile_dsl, profile, synthesis_demo::render_plan};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    semantic_optimizer::{Elimination, Interval, Variant, Weights},
    semantic_pipeline::{
        CompileOptions, CompileStatus, CoreLimits, JointOptions, ProofMode, compile, compile_joint,
    },
    synthesis::{
        Request, RunError, Synthesis,
        constrained::{Policy, PolicyRequest, PolicyRunError},
    },
};
use std::path::Path;
const POLICY: &str = "policy 1
budget work 10 scratch 64 steps 8
resource error work 1 scratch 8
resource spring work 2 scratch 8
resource damper work 2 scratch 8
resource desired work 1 scratch 8
resource negate work 1 scratch 8
resource relative work 1 scratch 8
resource upper work 1 scratch 8
resource lower work 1 scratch 8
range limit 0 8
range desiredTorque -5 4
within desiredTorque springTorque 1.00000000001
within torque desiredTorque 1.00000000001
";
fn interval(min: f64, max: f64) -> Interval {
    Interval::new(min, max).unwrap()
}
fn sample(i: usize) -> [f64; 6] {
    [
        -1.0 + (i % 129) as f64 / 64.0,
        0.0,
        0.25 + (i / 129 % 17) as f64 / 64.0,
        4.0,
        2.0,
        5.0 + (i % 4) as f64,
    ]
}
fn outside(i: usize) -> [f64; 6] {
    match i {
        0 => [-0.0, 0.0, 0.0, 4.0, 2.0, 0.0],
        1 => [0.0, -0.0, -0.0, 4.0, 2.0, -0.0],
        _ => [-0.75 + (i % 97) as f64 / 64.0, 0.0, -0.25, 4.0, 2.0, 6.0],
    }
}
pub(super) fn run(export: Option<&Path>) {
    let algebra = Algebra::parse(
        include_str!("../synthesis/Controller.nrel"),
        &[&super::language::LANGUAGE],
    )
    .unwrap();
    // A conservative relative upper bound is redundant for positive damping
    // but matters in the fallback for negative velocity. Keep standard clamp.
    let source = include_str!("../synthesis/Controller.nsynth")
        .replace("rule error", "slot relativeTorque GravityController.Torque\nrule error")
        .replace("rule upper GravityController.Upper limit desiredTorque", "rule relative GravityController.Upper springTorque desiredTorque -> relativeTorque cost 1\nrule upper GravityController.Upper limit relativeTorque");
    let profile = profile();
    let synthesis = Synthesis::parse(&source, &algebra, &[&profile]).unwrap();
    let policy = Policy::parse(POLICY, &synthesis).unwrap();
    let inputs: Vec<_> = INPUTS
        .iter()
        .map(|i| synthesis.slot_id(i.name).unwrap())
        .collect();
    let goals = [synthesis.slot_id("torque").unwrap()];
    let context = [algebra.id("ValidTorqueLimit").unwrap()];
    let request = PolicyRequest {
        search: Request {
            available: &inputs,
            goals: &goals,
            context: &context,
            budget: 200_000,
            max_states: 4096,
        },
        samples: &[],
    };
    let domain = [
        interval(-1.0, 1.0),
        interval(0.0, 0.0),
        interval(0.25, 0.5),
        interval(4.0, 4.0),
        interval(2.0, 2.0),
        interval(5.0, 8.0),
    ];
    let weights = Weights {
        operations: 10,
        checks: 1,
        scratch_slots: 1,
    };
    let options = CompileOptions {
        domain: &domain,
        weights,
        proof_mode: ProofMode::SearchProven,
    };
    let result = compile(&policy, request, options).unwrap();
    assert_eq!(result.status, CompileStatus::Compiled);
    let selected = result.compiled.unwrap();
    let result = compile_joint(
        &policy,
        request,
        JointOptions {
            domain: &domain,
            weights,
            limits: CoreLimits {
                operations: Some(4),
                ..CoreLimits::default()
            },
        },
    )
    .unwrap();
    assert_eq!(result.status, CompileStatus::Compiled);
    let compiled = result.compiled.unwrap();
    let certificate = compiled.certificate();
    assert!(certificate.all_proven());
    let difference = certificate.predicates()[2].bound.unwrap();
    let clamp_difference = certificate.predicates()[3].bound.unwrap();
    // Independent spring [-4,4] and desired [-5,3.5] give [-9,7.5]:
    // the prior rectangular proof cannot certify the tolerance of ~1.
    assert!(interval(-1.00000000001, -0.49999999999).encloses(difference));
    assert_eq!(clamp_difference, interval(0.0, 0.0));
    assert_eq!(
        selected.certificate().predicates()[2].bound,
        Some(difference)
    );
    let metrics = compiled.variants();
    assert_eq!(metrics[0].metrics.operations, 8);
    assert_eq!(metrics[2].metrics.operations, 4);
    assert_eq!(compiled.preferred(), Variant::DomainSpecialized);
    assert!(
        compiled
            .eliminations(Variant::DomainSpecialized)
            .unwrap()
            .iter()
            .any(|e| matches!(e, Elimination::CorrelatedBranch { .. }))
    );
    let too_tight = Policy::parse(
        &POLICY.replace(
            "within desiredTorque springTorque 1.00000000001",
            "within desiredTorque springTorque 0.49",
        ),
        &synthesis,
    )
    .unwrap();
    assert_eq!(
        compile(&too_tight, request, options).unwrap().status,
        CompileStatus::NoCertifiedPlan
    );
    let raw = compiled.selected_policy();
    let plan = raw.plan();
    let (dsl, provenance) = render_plan(plan);
    let (program, _) = compile_dsl(&[&dsl]);
    let graph = Graph::compile_profile(&program, INPUTS, &profile).unwrap();
    let mut checked = graph.evaluator();
    let mut original = raw.runner();
    let mut runner = compiled.runner();
    for i in 0..4096 {
        for (row, want) in [
            (sample(i), Variant::DomainSpecialized),
            (outside(i), Variant::General),
        ] {
            let (variant, out) = runner.evaluate(&row).unwrap();
            assert_eq!(variant, want);
            let expected = original.evaluate(&row).unwrap();
            let reference = checked.evaluate(&row).unwrap();
            let spring = row[3] * (row[0] - row[1]);
            let desired = spring - row[4] * row[2];
            let relative = if spring < desired { spring } else { desired };
            let upper = if row[5] < relative { row[5] } else { relative };
            let torque = if -row[5] > upper { -row[5] } else { upper };
            assert_eq!(out[0].to_bits(), expected[0].to_bits());
            assert_eq!(out[0].to_bits(), reference[graph.outputs()[0]].to_bits());
            assert_eq!(out[0].to_bits(), torque.to_bits());
        }
    }
    for (row, index) in [
        ([0.0, 0.0, 0.25, 4.0, 2.0, -1.0], 0),
        ([2.0, 0.0, 0.25, 4.0, 2.0, 8.0], 1),
        ([0.0, 0.0, 1.0, 4.0, 2.0, 8.0], 2),
        ([1.0, 0.0, 0.25, 4.0, 2.0, 0.0], 3),
    ] {
        let expected = PolicyRunError::Constraint {
            index,
            span: raw.constraints()[index].span,
        };
        assert_eq!(runner.evaluate(&row).unwrap_err(), expected);
        assert_eq!(original.evaluate(&row).unwrap_err(), expected);
    }
    let overflow = [2.0, 0.0, 0.0, f64::MAX, 2.0, 8.0];
    let failure = original.evaluate(&overflow).unwrap_err();
    assert_eq!(runner.evaluate(&overflow).unwrap_err(), failure);
    assert_eq!(
        runner
            .evaluate(&[f64::NAN, 0.0, 0.0, 4.0, 2.0, 8.0])
            .unwrap_err(),
        PolicyRunError::Numeric(RunError::NonfiniteInput {
            slot: plan.inputs()[0]
        })
    );
    assert_eq!(
        runner.evaluate(&sample(0)).unwrap().0,
        Variant::DomainSpecialized
    );
    println!(
        "correlation: desired-spring {difference:?}, torque-desired {clamp_difference:?}; core 8 -> 4 ops, {} scratch slots, 8192 Rust/DSL/handwritten rows",
        metrics[2].metrics.scratch_slots
    );
    if let Some(path) = export {
        let path = path.join("correlation");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("NitrideUnifiedPlan.cs"), compiled.emit_csharp()).unwrap();
        std::fs::write(path.join("selected.control"), dsl).unwrap();
        std::fs::write(path.join("plan.tsv"), provenance).unwrap();
        std::fs::write(
            path.join("certificate.txt"),
            format!(
                "{certificate:#?}\n{metrics:#?}\n{:#?}",
                compiled.eliminations(Variant::DomainSpecialized)
            ),
        )
        .unwrap();
        let PolicyRunError::Numeric(RunError::NonfiniteRule { rule, span }) = failure else {
            unreachable!()
        };
        std::fs::write(
            path.join("expected-failure-rule.txt"),
            format!("nonfinite rule {} at {}..{}", rule.0, span[0], span[1]),
        )
        .unwrap();
    }
}
#[test]
fn correlation_certifies_relative_clamp_and_policy() {
    run(None);
}
