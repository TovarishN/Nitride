//! Boundary rejection and a deliberately admitted torque-magnitude fixture
//! with adjacent switches and atomic sequence guards. Not a signed PD robot
//! controller or a stability proof.
use super::{INPUTS, compile as compile_dsl, profile, synthesis_demo::render_plan};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    semantic_optimizer::{Interval, Variant, Weights},
    semantic_pipeline::{
        CoreLimits, OutputLimit, PartitionOptions, PartitionRunError, TransitionOptions,
        TransitionRunError, TransitionState, TransitionStatus, compile_transitioned,
    },
    synthesis::{Request, Synthesis, constrained::Policy},
};
use std::path::Path;
fn interval(a: f64, b: f64) -> Interval {
    Interval::new(a, b).unwrap()
}
fn row(target: f64) -> [f64; 6] {
    [target, 0.0, 0.0, 4.0, 2.0, 4.0]
}
fn sample(i: usize) -> [f64; 6] {
    let phase = i % 128;
    let target = if phase <= 64 {
        -0.5 + phase as f64 / 64.0
    } else {
        0.5 - (phase - 64) as f64 / 64.0
    };
    [
        target,
        if i.is_multiple_of(2) { 0.0 } else { -0.0 },
        0.0,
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
    let base = format!(
        "{}{}",
        include_str!("../synthesis/Controller.nsynth"),
        include_str!("../constraints/Approximate.nsynth")
    );
    let policy_source = include_str!("../constraints/Strict.npolicy")
        .replace("range desiredTorque -3 3", "range desiredTorque 0 2")
        .replace(
            "within torque desiredTorque 2",
            "within torque desiredTorque 0",
        );
    let weights = Weights {
        operations: 10,
        checks: 1,
        scratch_slots: 1,
    };
    let limits = CoreLimits {
        operations: Some(4),
        ..CoreLimits::default()
    };
    let options = TransitionOptions {
        boundary_limits: &[OutputLimit {
            output: 0,
            max_delta: 1e-12,
        }],
        step_limits: &[OutputLimit {
            output: 0,
            max_delta: 0.25,
        }],
        adjacent_only: true,
        min_dwell: 2,
        boundary_work_budget: 1000,
    };
    // Original adaptive fixture is intentionally discontinuous. It must not
    // be admitted by a narrow transition contract.
    let old = Synthesis::parse(&base, &algebra, &[&profile]).unwrap();
    let old_policy = Policy::parse(&policy_source, &old).unwrap();
    let inputs: Vec<_> = INPUTS
        .iter()
        .map(|i| old.slot_id(i.name).unwrap())
        .collect();
    let goals = [old.slot_id("torque").unwrap()];
    let context = [algebra.id("ValidTorqueLimit").unwrap()];
    let request = Request {
        available: &inputs,
        goals: &goals,
        context: &context,
        budget: 200_000,
        max_states: 4096,
    };
    let old_domain = [
        interval(0.0, 1.0),
        interval(0.0, 0.0),
        interval(1.0, 1.0),
        interval(4.0, 4.0),
        interval(2.0, 2.0),
        interval(4.0, 8.0),
    ];
    let partition = PartitionOptions {
        domain: &old_domain,
        axes: &[0],
        weights,
        limits,
        max_depth: 1,
        max_leaves: 2,
        work_budget: 600_000,
    };
    let rejected = compile_transitioned(&old_policy, request, partition, options).unwrap();
    assert_eq!(rejected.status, TransitionStatus::BoundaryUnproven);
    assert!(rejected.compiled.is_none() && rejected.partition.compiled.is_none());
    let rejected_boundary = rejected.boundary.unwrap();
    let rejected_difference = rejected_boundary.faces[0].outputs[0].difference.unwrap();
    assert!(rejected_difference.max() < -1.99);
    // New fixture deliberately represents a torque magnitude. Reflect the
    // spring on the negative target region via an explicit typed alternative.
    let source = format!(
        "{base}\nrule magnitude-neg GravityController.NegTorque springTorque -> desiredTorque cost 1\n"
    );
    let s = Synthesis::parse(&source, &algebra, &[&profile]).unwrap();
    let policy = Policy::parse(
        &format!("{policy_source}\nresource magnitude-neg work 1 scratch 8\n"),
        &s,
    )
    .unwrap();
    let inputs: Vec<_> = INPUTS.iter().map(|i| s.slot_id(i.name).unwrap()).collect();
    let goals = [s.slot_id("torque").unwrap()];
    let request = Request {
        available: &inputs,
        goals: &goals,
        ..request
    };
    let domain = [
        interval(-0.5, 0.5),
        interval(0.0, 0.0),
        interval(0.0, 0.0),
        interval(4.0, 4.0),
        interval(2.0, 2.0),
        interval(4.0, 8.0),
    ];
    let result = compile_transitioned(
        &policy,
        request,
        PartitionOptions {
            domain: &domain,
            ..partition
        },
        options,
    )
    .unwrap();
    assert_eq!(result.status, TransitionStatus::Compiled);
    assert_eq!(result.partition.attempts.len(), 3);
    let compiled = result.compiled.unwrap();
    let boundary = compiled.boundary();
    let difference = boundary.faces[0].outputs[0].difference.unwrap();
    assert_eq!(
        difference,
        interval(4.0 * f64::from_bits(1), 4.0 * f64::from_bits(1))
    );
    assert!(compiled.adjacent(0, 1));
    let regions = compiled.partition().regions();
    assert_eq!(regions[0].selected_policy().plan().cost(), 7);
    assert_eq!(regions[1].selected_policy().plan().cost(), 6);
    let mut graphs = vec![];
    let outdir = export.map(|p| p.join("transitions"));
    if let Some(path) = &outdir {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(
            path.join("NitrideTransitionPlan.cs"),
            compiled.emit_csharp(),
        )
        .unwrap();
        std::fs::write(path.join("boundary.txt"),format!("Rejected original:\n{rejected_boundary:#?}\nAccepted magnitude:\n{boundary:#?}\nPartition work={}\n{:#?}",result.partition.work,result.partition.attempts)).unwrap();
    }
    for (region, plan) in regions.iter().enumerate() {
        let (dsl, map) = render_plan(plan.selected_policy().plan());
        let (program, _) = compile_dsl(&[&dsl]);
        graphs.push(Graph::compile_profile(&program, INPUTS, &profile).unwrap());
        if let Some(path) = &outdir {
            std::fs::write(path.join(format!("selected-{region}.control")), dsl).unwrap();
            std::fs::write(path.join(format!("plan-{region}.tsv")), map).unwrap();
        }
    }
    let mut checked: Vec<_> = graphs.iter().map(Graph::evaluator).collect();
    let mut original: Vec<_> = regions
        .iter()
        .map(|r| r.selected_policy().runner())
        .collect();
    let mut runner = compiled.runner();
    let mut switches = 0;
    for i in 0..8192 {
        let input = sample(i);
        let region = usize::from(input[0] > 0.0);
        let before = runner.state();
        let (selected, out) = runner.evaluate(&input).unwrap();
        assert_eq!(selected.region, region);
        assert_eq!(selected.variant, Variant::DomainSpecialized);
        if before.is_some_and(|s| s.region != region) {
            switches += 1;
        }
        let expected = original[region].evaluate(&input).unwrap();
        let reference = checked[region].evaluate(&input).unwrap();
        let spring = input[3] * (input[0] - input[1]);
        let desired = if region == 0 { -spring } else { spring };
        let upper = if input[5] < desired {
            input[5]
        } else {
            desired
        };
        let torque = if -input[5] > upper { -input[5] } else { upper };
        assert_eq!(out[0].to_bits(), expected[0].to_bits());
        assert_eq!(
            out[0].to_bits(),
            reference[graphs[region].outputs()[0]].to_bits()
        );
        assert_eq!(out[0].to_bits(), torque.to_bits());
    }
    assert_eq!(switches, 128);
    runner.reset();
    runner.evaluate(&row(-0.03125)).unwrap();
    assert_eq!(
        runner.evaluate(&row(0.03125)).unwrap_err(),
        TransitionRunError::Dwell {
            from: 0,
            to: 1,
            accepted: 1,
            required: 2
        }
    );
    assert_eq!(runner.last_output().unwrap(), [0.125]);
    runner.evaluate(&row(-0.015625)).unwrap();
    runner.evaluate(&row(0.015625)).unwrap();
    let state = runner.state();
    assert_eq!(
        runner.evaluate(&row(-0.015625)).unwrap_err(),
        TransitionRunError::Dwell {
            from: 1,
            to: 0,
            accepted: 1,
            required: 2
        }
    );
    assert_eq!(
        runner.evaluate(&row(0.5)).unwrap_err(),
        TransitionRunError::StepDelta { output: 0 }
    );
    assert_eq!(
        runner.evaluate(&row(0.6)).unwrap_err(),
        TransitionRunError::Partition(PartitionRunError::OutsideDomain { slot: inputs[0] })
    );
    assert_eq!(
        runner.evaluate(&row(f64::NAN)).unwrap_err(),
        TransitionRunError::Partition(PartitionRunError::NonfiniteInput { slot: inputs[0] })
    );
    assert_eq!(runner.state(), state);
    assert_eq!(runner.last_output().unwrap(), [0.0625]);
    runner.evaluate(&row(0.03125)).unwrap();
    runner.evaluate(&row(-0.03125)).unwrap();
    assert_eq!(
        runner.state(),
        Some(TransitionState {
            region: 0,
            accepted_dwell: 1
        })
    );
    runner.reset();
    assert!(runner.last_output().is_none());
    assert_eq!(
        runner.evaluate(&row(-0.0)).unwrap().1[0].to_bits(),
        0.0f64.to_bits()
    );
    assert_eq!(
        runner.evaluate(&row(0.0)).unwrap().1[0].to_bits(),
        (-0.0f64).to_bits()
    );
    assert_eq!(
        runner.evaluate(&row(0.0f64.next_up())).unwrap().1,
        [4.0 * f64::from_bits(1)]
    );
    println!(
        "transitions: original discontinuity {rejected_difference:?} rejected; compatible boundary {difference:?}, partition work {}, boundary work {}, 8192 Rust/DSL/handwritten rows, {switches} switches, rejection rollback verified",
        result.partition.work, boundary.work
    );
}
#[test]
fn transition_contract_rejects_discontinuity_and_guards_accepted_sequence() {
    run(None);
}
