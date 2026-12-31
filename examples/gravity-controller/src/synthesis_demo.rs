//! Role-based program synthesis; fixture owns the DSL spelling for catalog IDs.
use super::{INPUTS, compile, handwritten, profile, sample};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    synthesis::{Request, SearchStatus, Synthesis},
};
use std::{fmt::Write, path::Path};

pub(super) fn render_plan(plan: &nitride::synthesis::SynthesizedPlan) -> (String, String) {
    let mut source = String::new();
    let mut provenance = String::from("rule\tcatalog\tinputs\toutput\tcost\tstart\tend\n");
    for step in plan.steps() {
        let rule = &step.rule;
        let function = match rule.catalog_id.as_str() {
            "GravityController.AngleError" => "error",
            "GravityController.Spring" => "spring",
            "GravityController.Damper" => "damper",
            "GravityController.SubTorque" => "subtract",
            "GravityController.NegTorque" => "negate",
            "GravityController.Upper" => "upper",
            "GravityController.Lower" => "lower",
            _ => panic!("missing fixture spelling"),
        };
        let out = &plan.slots()[rule.output.0];
        let args = rule
            .inputs
            .iter()
            .map(|id| plan.slots()[id.0].name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            source,
            "let {} : {} = {function}({args});",
            out.name,
            out.type_name.rsplit('.').next().unwrap()
        )
        .unwrap();
        writeln!(
            provenance,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            rule.name, rule.catalog_id, args, out.name, rule.cost, rule.span[0], rule.span[1]
        )
        .unwrap();
    }
    for id in plan.outputs() {
        writeln!(source, "{};", plan.slots()[id.0].name).unwrap();
    }
    (source, provenance)
}

pub(super) fn run(export: Option<&Path>) {
    let a = Algebra::parse(
        include_str!("../synthesis/Controller.nrel"),
        &[&super::language::LANGUAGE],
    )
    .unwrap();
    let p = profile();
    let s = Synthesis::parse(include_str!("../synthesis/Controller.nsynth"), &a, &[&p]).unwrap();
    let inputs: Vec<_> = INPUTS.iter().map(|i| s.slot_id(i.name).unwrap()).collect();
    let goals = [
        s.slot_id("torque").unwrap(),
        s.slot_id("desiredTorque").unwrap(),
    ];
    let context = [a.id("ValidTorqueLimit").unwrap()];
    let request = Request {
        available: &inputs,
        goals: &goals,
        context: &context,
        budget: 10_000,
        max_states: 1000,
    };
    let blocked = s
        .plan(Request {
            context: &[],
            ..request
        })
        .unwrap();
    assert_eq!(blocked.status, SearchStatus::NoPlan);
    assert_eq!(blocked.blocked[0].missing, context[0]);
    let result = s.plan(request).unwrap();
    let plan = result.plan.unwrap();
    assert_eq!(plan.cost(), 9);
    assert_eq!(plan.steps().len(), 7);

    let (source, provenance) = render_plan(&plan);
    let (program, _) = compile(&[&source]);
    let graph = Graph::compile_profile(&program, INPUTS, &p).unwrap();
    assert_eq!(graph.outputs().len(), 2);
    let mut reference = graph.evaluator();
    let mut runner = plan.runner();
    for i in 0..4096 {
        let input = match i {
            0 => [-0.0, 0.0, 0.0, 1.0, 1.0, 0.0],
            1 => [0.0, -0.0, -0.0, 1.0, 1.0, 0.0],
            _ => sample(i),
        };
        assert!(input[5] >= 0.0); // caller owns the static capability evidence
        let actual = runner.evaluate(&input).unwrap();
        let checked = reference.evaluate(&input).unwrap();
        for (v, &id) in actual.iter().zip(graph.outputs()) {
            assert_eq!(v.to_bits(), checked[id].to_bits());
        }
        let desired = input[3] * (input[0] - input[1]) - input[4] * input[2];
        assert_eq!(actual[0].to_bits(), handwritten(input).to_bits());
        assert_eq!(actual[1].to_bits(), desired.to_bits());
    }
    assert!(
        runner
            .evaluate(&[2.0, 0.0, 0.0, f64::MAX, 1.0, 8.0])
            .is_err()
    );
    if let Some(path) = export {
        let path = path.join("synthesis");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("NitrideSynthesizedPlan.cs"), plan.emit_csharp()).unwrap();
        std::fs::write(path.join("synthesized.control"), source).unwrap();
        std::fs::write(path.join("plan.tsv"), provenance).unwrap();
    }
    println!(
        "synthesis: {} steps, cost {}, {} states, 4096 checked DSL/handwritten parity cases",
        plan.steps().len(),
        plan.cost(),
        result.states
    );
}

#[test]
fn synthesized_controller_matches_checked_graph() {
    run(None);
}
