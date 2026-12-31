//! Strict PD versus an explicitly admitted spring-only approximation.
use super::{INPUTS, compile, profile, synthesis_demo::render_plan};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    synthesis::{
        Request, SearchStatus, Synthesis,
        constrained::{Policy, PolicyPlan, PolicyRequest, PolicyRunError, Resources},
    },
};
use std::{fmt::Write, path::Path};

const STRICT: &str = include_str!("../constraints/Strict.npolicy");
const FAST: &str = include_str!("../constraints/Fast.npolicy");

fn verify(plan: &PolicyPlan, fast: bool, export: Option<&Path>) {
    let (source, provenance) = render_plan(plan.plan());
    let (program, _) = compile(&[&source]);
    let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
    let mut reference = graph.evaluator();
    let mut runner = plan.runner();
    for i in 0..4096 {
        let v = match i {
            0 => -0.0,
            1 => 0.0,
            _ => (i % 129) as f64 / 64.0 - 1.0,
        };
        let input = [v, 0.0, v, 4.0, 2.0, 1.0 + (i % 8) as f64];
        let spring = input[3] * (input[0] - input[1]);
        let desired = if fast {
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
        let output = runner.evaluate(&input).unwrap();
        let checked = reference.evaluate(&input).unwrap();
        for (v, &id) in output.iter().zip(graph.outputs()) {
            assert_eq!(v.to_bits(), checked[id].to_bits());
        }
        assert_eq!(output[0].to_bits(), torque.to_bits());
        assert_eq!(output[1].to_bits(), desired.to_bits());
    }
    for (input, index) in [
        ([1.0, 0.0, 1.0, 4.0, 2.0, -1.0], 0),
        ([2.0, 0.0, 0.0, 4.0, 2.0, 8.0], 1),
    ] {
        assert_eq!(
            runner.evaluate(&input).unwrap_err(),
            PolicyRunError::Constraint {
                index,
                span: plan.constraints()[index].span
            }
        );
    }
    // Clamp deviation alone violates strict policy, while desired stays in range.
    if !fast {
        assert!(matches!(
            runner.evaluate(&[1.0, 0.0, 0.5, 4.0, 2.0, 0.0]),
            Err(PolicyRunError::Constraint { index: 2, .. })
        ));
    }
    assert!(matches!(
        runner.evaluate(&[2.0, 0.0, 0.0, f64::MAX, 2.0, 8.0]),
        Err(PolicyRunError::Numeric(_))
    ));
    assert!(runner.evaluate(&[0.0, 0.0, 0.0, 4.0, 2.0, 8.0]).is_ok());
    if let Some(path) = export {
        let path = path
            .join("constraints")
            .join(if fast { "fast" } else { "strict" });
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("NitrideConstrainedPlan.cs"), plan.emit_csharp()).unwrap();
        std::fs::write(path.join("synthesized.control"), source).unwrap();
        std::fs::write(path.join("plan.tsv"), provenance).unwrap();
        let mut policy_map = String::from("constraint\tstart\tend\n");
        for (i, c) in plan.constraints().iter().enumerate() {
            writeln!(policy_map, "{i}\t{}\t{}", c.span[0], c.span[1]).unwrap();
        }
        std::fs::write(path.join("policy.tsv"), policy_map).unwrap();
    }
}

pub(super) fn run(export: Option<&Path>) {
    let a = Algebra::parse(
        include_str!("../synthesis/Controller.nrel"),
        &[&super::language::LANGUAGE],
    )
    .unwrap();
    let p = profile();
    let source = concat!(
        include_str!("../synthesis/Controller.nsynth"),
        include_str!("../constraints/Approximate.nsynth")
    );
    let s = Synthesis::parse(source, &a, &[&p]).unwrap();
    let inputs: Vec<_> = INPUTS.iter().map(|i| s.slot_id(i.name).unwrap()).collect();
    let goals = [
        s.slot_id("torque").unwrap(),
        s.slot_id("desiredTorque").unwrap(),
    ];
    let context = [a.id("ValidTorqueLimit").unwrap()];
    let samples: &[&[f64]] = &[
        &[1.0, 0.0, 1.0, 4.0, 2.0, 1.0],
        &[-1.0, 0.0, -1.0, 4.0, 2.0, 1.0],
    ];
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
    let strict = Policy::parse(STRICT, &s).unwrap();
    let fast = Policy::parse(FAST, &s).unwrap();
    let tight = Policy::parse(
        &STRICT.replace(
            "budget work 9 scratch 56 steps 7",
            "budget work 6 scratch 40 steps 5",
        ),
        &s,
    )
    .unwrap();
    let impossible = tight.plan(request).unwrap();
    assert_eq!(impossible.status, SearchStatus::NoPlan);
    assert!(impossible.rejections.resource > 0 && impossible.rejections.constraint > 0);
    let no_context = fast
        .plan(PolicyRequest {
            search: Request {
                context: &[],
                ..request.search
            },
            ..request
        })
        .unwrap();
    assert_eq!(no_context.status, SearchStatus::NoPlan);
    assert_eq!(no_context.blocked[0].missing, context[0]);
    for (policy, is_fast, cost, steps, resources) in [
        (
            &strict,
            false,
            9,
            7,
            Resources {
                work: 9,
                scratch: 56,
            },
        ),
        (
            &fast,
            true,
            6,
            5,
            Resources {
                work: 6,
                scratch: 40,
            },
        ),
    ] {
        let result = policy.plan(request).unwrap();
        let plan = result.plan.unwrap();
        assert_eq!(plan.plan().cost(), cost);
        assert_eq!(plan.plan().steps().len(), steps);
        assert_eq!(plan.resources(), resources);
        assert_eq!(
            plan.plan()
                .steps()
                .iter()
                .any(|s| s.rule.name == "spring-only"),
            is_fast
        );
        verify(&plan, is_fast, export);
        println!(
            "policy {}: cost={cost}, steps={steps}, work={}, scratch={}, states={}, 4096 Rust/DSL/handwritten cases",
            if is_fast { "fast" } else { "strict" },
            resources.work,
            resources.scratch,
            result.states
        );
    }
    println!("policy strict plus fast resource budget: no feasible plan across supplied samples");
}

#[test]
fn policy_selects_strategies_and_guards_unseen_values() {
    run(None);
}
