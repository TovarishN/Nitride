//! Sample-feasible approximation is rejected by proof-guided search; joint
//! ranking can prefer a higher declared cost with a smaller certified core.
use super::{INPUTS, compile as compile_dsl, profile, synthesis_demo::render_plan};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    semantic_optimizer::{Interval, Variant, Weights},
    semantic_pipeline::{
        CompileOptions, CompileStatus, CompiledPolicy, CoreLimits, JointOptions, ProofMode,
        compile, compile_joint,
    },
    synthesis::{
        Request, RunError, Synthesis,
        constrained::{Policy, PolicyRequest, PolicyRunError},
    },
};
use std::path::Path;

const STRICT: &str = include_str!("../constraints/Strict.npolicy");
const FAST: &str = include_str!("../constraints/Fast.npolicy");
const APPROX: &str = include_str!("../constraints/Approximate.nsynth");
fn interval(min: f64, max: f64) -> Interval {
    Interval::new(min, max).unwrap()
}
fn sample(i: usize) -> [f64; 6] {
    [
        0.625 + (i % 25) as f64 / 64.0,
        0.0,
        0.75 + (i / 25 % 17) as f64 / 64.0,
        4.0,
        2.0,
        4.0 + (i % 5) as f64,
    ]
}
fn outside(i: usize, mut row: [f64; 6]) -> [f64; 6] {
    match i {
        0 => [-0.0, 0.0, 0.0, 4.0, 2.0, 0.0],
        1 => [0.0, -0.0, -0.0, 4.0, 2.0, -0.0],
        _ => {
            row[5] = 1.0;
            row
        }
    }
}
fn verify(compiled: &CompiledPolicy, joint: bool, export: Option<&Path>) {
    let raw = compiled.selected_policy();
    let plan = raw.plan();
    assert!(compiled.certificate().all_proven());
    assert_eq!(compiled.preferred(), Variant::DomainSpecialized);
    assert_eq!(compiled.staged_roles().len(), 3);
    assert_eq!(plan.outputs().len(), 1);
    let metrics = compiled.variants();
    assert_eq!(metrics[0].metrics.operations, if joint { 5 } else { 7 });
    assert_eq!(metrics[2].metrics.operations, if joint { 2 } else { 4 });
    if joint {
        assert!(!compiled.preference_allowed(Variant::General));
        assert!(compiled.runner_with_variant(Variant::General).is_none());
        assert!(
            compiled
                .emit_csharp_with_variant(Variant::General)
                .is_none()
        );
        assert_eq!(
            compiled.choose(Weights {
                operations: 0,
                checks: 10,
                scratch_slots: 0
            }),
            Variant::DomainSpecialized
        );
        let cal = compiled.calibrate(&[&sample(0), &sample(24)], 3).unwrap();
        assert_eq!(cal.fastest(), Variant::DomainSpecialized);
    }
    let (source, provenance) = render_plan(plan); // independent checked DSL test only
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
            let expected = original.evaluate(&row).unwrap();
            let reference = checked.evaluate(&row).unwrap();
            assert_eq!(actual[0].to_bits(), expected[0].to_bits());
            assert_eq!(actual[0].to_bits(), reference[graph.outputs()[0]].to_bits());
            let spring = row[3] * (row[0] - row[1]);
            let desired = if joint {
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
    if !joint {
        let row = [1.0, 0.0, 0.5, 4.0, 2.0, 0.0];
        assert_eq!(
            runner.evaluate(&row).unwrap_err(),
            PolicyRunError::Constraint {
                index: 2,
                span: raw.constraints()[2].span
            }
        );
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
        runner.evaluate(&sample(0)).unwrap().0,
        Variant::DomainSpecialized
    );
    let mode = if joint { "joint" } else { "certified" };
    println!(
        "proof search {mode}: declared cost {}, {} -> {} ops, {} scratch slots, 8192 Rust/DSL/handwritten rows",
        plan.cost(),
        metrics[0].metrics.operations,
        metrics[2].metrics.operations,
        metrics[2].metrics.scratch_slots
    );
    if let Some(path) = export {
        let path = path.join("proof-search").join(mode);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("NitrideUnifiedPlan.cs"), compiled.emit_csharp()).unwrap();
        std::fs::write(path.join("selected.control"), source).unwrap();
        std::fs::write(path.join("plan.tsv"), provenance).unwrap();
        std::fs::write(
            path.join("certificate.txt"),
            format!("{:#?}\n{:#?}", compiled.certificate(), metrics),
        )
        .unwrap();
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
    let base = include_str!("../synthesis/Controller.nsynth");
    let source = format!("{base}{APPROX}");
    let synthesis = Synthesis::parse(&source, &algebra, &[&profile]).unwrap();
    let inputs: Vec<_> = INPUTS
        .iter()
        .map(|i| synthesis.slot_id(i.name).unwrap())
        .collect();
    let goals = [synthesis.slot_id("torque").unwrap()];
    let context = [algebra.id("ValidTorqueLimit").unwrap()];
    let training0 = sample(0);
    let training1 = sample(8);
    let samples: &[&[f64]] = &[&training0, &training1];
    let search = Request {
        available: &inputs,
        goals: &goals,
        context: &context,
        budget: 200_000,
        max_states: 4096,
    };
    let request = PolicyRequest { search, samples };
    let domain = [
        interval(0.625, 1.0),
        interval(0.0, 0.0),
        interval(0.75, 1.0),
        interval(4.0, 4.0),
        interval(2.0, 2.0),
        interval(4.0, 8.0),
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
    let strict = Policy::parse(STRICT, &synthesis).unwrap();
    let old = compile(
        &strict,
        request,
        CompileOptions {
            proof_mode: ProofMode::RequireProven,
            ..options
        },
    )
    .unwrap();
    assert_eq!(old.status, CompileStatus::SelectedPlanUnproven);
    assert_eq!(old.search.plan.unwrap().plan().cost(), 6);
    let result = compile(&strict, request, options).unwrap();
    assert_eq!(result.status, CompileStatus::Compiled);
    assert!(result.proof_rejections.as_ref().unwrap().predicate > 0);
    let certified = result.compiled.unwrap();
    assert_eq!(certified.selected_policy().plan().cost(), 9);
    assert_eq!(
        compile(
            &strict,
            PolicyRequest {
                samples: &[],
                ..request
            },
            options
        )
        .unwrap()
        .compiled
        .unwrap()
        .selected_policy()
        .plan()
        .cost(),
        9
    );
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
        CompileStatus::NoCertifiedPlan
    );
    verify(&certified, false, export);

    // Reprice the explicit spring-only rule (still the same approximate
    // semantics), and relax resource budget so both strategies are admissible.
    let expensive = format!("{base}{}", APPROX.replace("cost 2", "cost 8"));
    let synthesis = Synthesis::parse(&expensive, &algebra, &[&profile]).unwrap();
    let relaxed_source = FAST.replace(
        "budget work 6 scratch 40 steps 5",
        "budget work 9 scratch 56 steps 7",
    );
    let relaxed = Policy::parse(&relaxed_source, &synthesis).unwrap();
    let inputs: Vec<_> = INPUTS
        .iter()
        .map(|i| synthesis.slot_id(i.name).unwrap())
        .collect();
    let goals = [synthesis.slot_id("torque").unwrap()];
    let search = Request {
        available: &inputs,
        goals: &goals,
        ..search
    };
    let request = PolicyRequest { search, samples };
    let declared = compile(&relaxed, request, options)
        .unwrap()
        .compiled
        .unwrap();
    assert_eq!(declared.selected_policy().plan().cost(), 9);
    let limits = CoreLimits {
        operations: Some(2),
        scratch_slots: Some(1),
        checks: None,
    };
    let joint_options = JointOptions {
        domain: &domain,
        weights,
        limits,
    };
    let result = compile_joint(&relaxed, request, joint_options).unwrap();
    assert_eq!(result.status, CompileStatus::Compiled);
    let stats = result.ranking.unwrap();
    assert!(stats.certified_goals > stats.rejected_goals && stats.rejected_goals > 0);
    let joint = result.compiled.unwrap();
    assert_eq!(joint.selected_policy().plan().cost(), 12);
    assert_eq!(joint.selected_policy().resources().work, 6);
    let unrestricted = compile_joint(
        &relaxed,
        request,
        JointOptions {
            limits: CoreLimits::default(),
            ..joint_options
        },
    )
    .unwrap();
    assert_eq!(
        unrestricted
            .compiled
            .unwrap()
            .selected_policy()
            .plan()
            .cost(),
        12
    );
    assert_eq!(unrestricted.ranking.unwrap().best_score, stats.best_score);
    let impossible = compile_joint(
        &relaxed,
        request,
        JointOptions {
            limits: CoreLimits {
                operations: Some(1),
                ..limits
            },
            ..joint_options
        },
    )
    .unwrap();
    assert_eq!(impossible.status, CompileStatus::NoOptimizedPlan);
    assert!(impossible.ranking.unwrap().certified_goals > 0);
    let interrupted = compile_joint(
        &relaxed,
        PolicyRequest {
            search: Request {
                budget: result.search.examined - 1,
                ..search
            },
            ..request
        },
        joint_options,
    )
    .unwrap();
    assert_eq!(interrupted.status, CompileStatus::BudgetExceeded);
    assert!(
        interrupted.ranking.unwrap().certified_goals > 0
            && interrupted.ranking.unwrap().best_score.is_none()
    );
    assert!(interrupted.compiled.is_none() && interrupted.search.plan.is_none());
    println!(
        "joint ranking: {} complete certified ordered prefixes, {} rejected by core limits, winning score {:?}, work={} states={}",
        stats.certified_goals,
        stats.rejected_goals,
        stats.best_score,
        result.search.examined,
        result.search.states
    );
    verify(&joint, true, export);
    if let Some(path) = export {
        std::fs::write(
            path.join("proof-search/joint/ranking.txt"),
            format!(
                "{stats:#?}\nwork={} states={}",
                result.search.examined, result.search.states
            ),
        )
        .unwrap();
    }
}

#[test]
fn proof_search_and_joint_ranking_select_different_criteria() {
    run(None);
}
