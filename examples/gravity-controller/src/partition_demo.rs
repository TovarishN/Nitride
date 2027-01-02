//! Region-specific strategies with complete policy-certified coverage, but
//! no single strategy certified over the whole input domain.
use super::{INPUTS, compile as compile_dsl, profile, synthesis_demo::render_plan};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    semantic_optimizer::{Interval, Variant, Weights},
    semantic_pipeline::{
        CompileStatus, CoreLimits, JointOptions, PartitionOptions, PartitionRunError,
        PartitionStatus, RegionSelection, compile_joint, compile_partitioned,
    },
    synthesis::{
        Request, Synthesis,
        constrained::{Policy, PolicyRequest},
    },
};
use std::path::Path;
fn interval(min: f64, max: f64) -> Interval {
    Interval::new(min, max).unwrap()
}
fn sample(region: usize, i: usize) -> [f64; 6] {
    let target = if region == 0 {
        match i {
            0 => -0.0,
            1 => 0.0,
            2 => 0.5,
            3 => 0.5f64.next_down(),
            _ => (i % 2049) as f64 / 4096.0,
        }
    } else {
        match i {
            0 => 0.5f64.next_up(),
            1 => 1.0,
            _ => 0.5 + (i % 2048 + 1) as f64 / 4096.0,
        }
    };
    [
        target,
        if i.is_multiple_of(2) { 0.0 } else { -0.0 },
        1.0,
        4.0,
        2.0,
        4.0 + (i % 5) as f64,
    ]
}
pub(super) fn run(export: Option<&Path>) {
    let algebra = Algebra::parse(
        include_str!("../synthesis/Controller.nrel"),
        &[&super::language::LANGUAGE],
    )
    .unwrap();
    let profile = profile();
    let source = format!(
        "{}{}",
        include_str!("../synthesis/Controller.nsynth"),
        include_str!("../constraints/Approximate.nsynth")
    );
    let synthesis = Synthesis::parse(&source, &algebra, &[&profile]).unwrap();
    let policy_source = include_str!("../constraints/Strict.npolicy")
        .replace("range desiredTorque -3 3", "range desiredTorque 0 2")
        .replace(
            "within torque desiredTorque 2",
            "within torque desiredTorque 0",
        );
    let policy = Policy::parse(&policy_source, &synthesis).unwrap();
    let inputs: Vec<_> = INPUTS
        .iter()
        .map(|i| synthesis.slot_id(i.name).unwrap())
        .collect();
    let goals = [synthesis.slot_id("torque").unwrap()];
    let context = [algebra.id("ValidTorqueLimit").unwrap()];
    let request = Request {
        available: &inputs,
        goals: &goals,
        context: &context,
        budget: 200_000,
        max_states: 4096,
    };
    let domain = [
        interval(0.0, 1.0),
        interval(0.0, 0.0),
        interval(1.0, 1.0),
        interval(4.0, 4.0),
        interval(2.0, 2.0),
        interval(4.0, 8.0),
    ];
    let weights = Weights {
        operations: 10,
        checks: 1,
        scratch_slots: 1,
    };
    let limits = CoreLimits {
        operations: Some(4),
        ..CoreLimits::default()
    };
    let global = compile_joint(
        &policy,
        PolicyRequest {
            search: request,
            samples: &[],
        },
        JointOptions {
            domain: &domain,
            weights,
            limits,
        },
    )
    .unwrap();
    assert_eq!(global.status, CompileStatus::NoCertifiedPlan);
    let options = PartitionOptions {
        domain: &domain,
        axes: &[0],
        weights,
        limits,
        max_depth: 1,
        max_leaves: 2,
        work_budget: 600_000,
    };
    let result = compile_partitioned(&policy, request, options).unwrap();
    assert_eq!(result.status, PartitionStatus::Complete);
    assert_eq!(result.attempts.len(), 3);
    let plan = result.compiled.unwrap();
    let regions = plan.regions();
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].certificate().domain()[0], interval(0.0, 0.5));
    assert_eq!(
        regions[1].certificate().domain()[0],
        interval(0.5f64.next_up(), 1.0)
    );
    let outdir = export.map(|p| p.join("partition"));
    if let Some(path) = &outdir {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(path.join("NitridePartitionedPlan.cs"), plan.emit_csharp()).unwrap();
        std::fs::write(
            path.join("partition.txt"),
            format!(
                "work={}\n{:#?}\n{:#?}",
                result.work,
                plan.tree(),
                result.attempts
            ),
        )
        .unwrap();
    }
    let mut runner = plan.runner();
    for (region, compiled) in regions.iter().enumerate() {
        let cert = compiled.certificate();
        assert!(cert.all_proven());
        let raw = compiled.selected_policy();
        assert_eq!(raw.plan().cost(), if region == 0 { 6 } else { 9 });
        assert_eq!(compiled.preferred(), Variant::DomainSpecialized);
        let metrics = compiled.variants();
        assert_eq!(
            metrics[0].metrics.operations,
            if region == 0 { 5 } else { 7 }
        );
        assert_eq!(
            metrics[2].metrics.operations,
            if region == 0 { 2 } else { 4 }
        );
        let (dsl, provenance) = render_plan(raw.plan());
        let (program, _) = compile_dsl(&[&dsl]);
        let graph = Graph::compile_profile(&program, INPUTS, &profile).unwrap();
        let mut checked = graph.evaluator();
        let mut original = raw.runner();
        for i in 0..4096 {
            let input = sample(region, i);
            let (selected, out) = runner.evaluate(&input).unwrap();
            assert_eq!(
                selected,
                RegionSelection {
                    region,
                    variant: Variant::DomainSpecialized
                }
            );
            let expected = original.evaluate(&input).unwrap();
            let reference = checked.evaluate(&input).unwrap();
            let spring = input[3] * (input[0] - input[1]);
            let desired = if region == 0 {
                spring
            } else {
                spring - input[4] * input[2]
            };
            let upper = if input[5] < desired {
                input[5]
            } else {
                desired
            };
            let torque = if -input[5] > upper { -input[5] } else { upper };
            assert_eq!(out[0].to_bits(), expected[0].to_bits());
            assert_eq!(out[0].to_bits(), reference[graph.outputs()[0]].to_bits());
            assert_eq!(out[0].to_bits(), torque.to_bits());
        }
        println!(
            "partition region {region}: cost {} core {} -> {} ops, {} scratch slots, 4096 Rust/DSL/handwritten rows",
            raw.plan().cost(),
            metrics[0].metrics.operations,
            metrics[2].metrics.operations,
            metrics[2].metrics.scratch_slots
        );
        if let Some(path) = &outdir {
            std::fs::write(path.join(format!("selected-{region}.control")), dsl).unwrap();
            std::fs::write(path.join(format!("plan-{region}.tsv")), provenance).unwrap();
            std::fs::write(
                path.join(format!("certificate-{region}.txt")),
                format!("{cert:#?}\n{metrics:#?}"),
            )
            .unwrap();
        }
    }
    // The policy deliberately permits different outputs at the boundary.
    // The dispatcher must not blur or move the exact representable split.
    let mut boundary = sample(0, 2);
    assert_eq!(runner.evaluate(&boundary).unwrap().1, [2.0]);
    boundary[0] = 0.5f64.next_up();
    assert_eq!(
        runner.evaluate(&boundary).unwrap().1,
        [4.440892098500626e-16]
    );
    boundary[0] = 0.5;
    assert_eq!(runner.evaluate(&boundary).unwrap().0.region, 0);
    for (index, value) in [
        (0, -f64::from_bits(1)),
        (0, 1.0f64.next_up()),
        (2, 0.0),
        (5, 9.0),
    ] {
        let mut input = sample(0, 2);
        input[index] = value;
        assert_eq!(
            runner.evaluate(&input).unwrap_err(),
            PartitionRunError::OutsideDomain {
                slot: inputs[index]
            }
        );
    }
    let mut bad = sample(0, 2);
    bad[0] = -1.0;
    bad[4] = f64::NAN;
    assert_eq!(
        runner.evaluate(&bad).unwrap_err(),
        PartitionRunError::NonfiniteInput { slot: inputs[4] }
    );
    assert_eq!(
        runner.evaluate(&bad[..5]).unwrap_err(),
        PartitionRunError::InputCount {
            expected: 6,
            actual: 5
        }
    );
    assert_eq!(runner.evaluate(&sample(1, 0)).unwrap().0.region, 1);
    let interrupted = compile_partitioned(
        &policy,
        request,
        PartitionOptions {
            work_budget: result.work - 1,
            ..options
        },
    )
    .unwrap();
    assert_eq!(interrupted.status, PartitionStatus::BudgetExceeded);
    assert!(interrupted.compiled.is_none());
    assert!(
        interrupted
            .attempts
            .iter()
            .any(|a| a.status == CompileStatus::Compiled)
    );
    println!(
        "partition complete: {} cells, {} work units, 2 ordered certified regions; no global strategy",
        result.attempts.len(),
        result.work
    );
}
#[test]
fn partition_recovers_complete_certified_coverage() {
    run(None);
}
