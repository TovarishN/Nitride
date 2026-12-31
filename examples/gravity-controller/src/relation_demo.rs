//! Cross-catalog parametric design angle -> Gravity controller target proof.
use super::{INPUTS, SOURCES, compile, handwritten, profile};
use nitride::{
    Engine, HostBinding, Limits,
    relations::{Algebra, CompositionRequest, CompositionStatus, QueryKind, QueryResult},
    semantic_graph::{Graph, Term},
};

#[allow(dead_code)]
mod cad {
    include!(concat!(env!("OUT_DIR"), "/cad.rs"));
}

fn execute_cad(source: &str) -> f64 {
    let program = Engine::new(&cad::LANGUAGE).compile(source).unwrap();
    // Independently bound implementations. No relation assertion executes
    // arbitrary host code; only the checked generated source invokes bindings.
    let bindings: Vec<_> = program
        .language
        .operations
        .iter()
        .zip(program.language.handlers)
        .filter_map(|(sig, handler)| {
            let handler = *handler;
            matches!(handler, "identity" | "neg").then(|| {
                HostBinding::new(*sig, move |v| {
                    Ok(match handler {
                        "identity" => v[0],
                        "neg" => -v[0],
                        _ => unreachable!(),
                    })
                })
            })
        })
        .collect();
    let report = nitride::execute_with_values(&program, &bindings, &[], Limits::default()).unwrap();
    report.values[0].number().unwrap()
}

pub(super) fn run() {
    let a = Algebra::parse(
        include_str!("../cad/Composition.nrel"),
        &[&super::language::LANGUAGE, &cad::LANGUAGE],
    )
    .unwrap();
    let id = |name| a.id(name).unwrap();
    let compose = |available: &[nitride::relations::EntityId]| {
        a.compose(CompositionRequest {
            from: id("ParametricCad.ClockwiseRadians"),
            to: id("GravityController.Angle"),
            goal: Some(id("AngleParameter")),
            available,
            budget: 2000,
        })
        .unwrap()
    };
    let unavailable = compose(&[]);
    assert_eq!(unavailable.status, CompositionStatus::NoPath);
    assert!(!unavailable.blocked.is_empty());
    let (program, _) = compile(SOURCES);
    let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
    let spring = graph.nodes().iter().position(|node| matches!(&node.term, Term::Operation { id, .. } if id == "GravityController.Spring")).unwrap();
    let entity = a.operation_for_term(&graph, spring).unwrap().unwrap();
    let QueryResult::Proven(proof) = a
        .query(QueryKind::Implements, entity, id("ForceComputation"), 200)
        .unwrap()
    else {
        panic!("no graph capability proof");
    };
    assert_eq!(proof.steps.len(), 2);
    assert_eq!(a.entity(entity).unwrap().name, "spring-effort");
    assert_eq!(
        a.operation_id("GravityController.Angle"),
        a.id("gravity-angle-constructor")
    );
    let (angle_program, _) = compile(&["angle(1);"]);
    let angle_graph = Graph::compile_profile(&angle_program, INPUTS, &profile()).unwrap();
    assert_eq!(
        a.operation_for_term(&angle_graph, angle_graph.outputs()[0])
            .unwrap(),
        a.id("gravity-angle-constructor")
    );

    let mut runner = graph.plan().runner();
    for (available, expected_cost) in [("UnitConvention", 4), ("CalibratedBridge", 1)] {
        let result = compose(&[id(available)]);
        let plan = result.plan.unwrap();
        assert_eq!(plan.cost, expected_cost);
        assert!(plan.goal_proof.is_some());
        // This fixture owns the syntax selection for these exact declared ops.
        // The algebra returns typed identities, not arbitrary source text.
        let mut expression = "clockwise(1.5707963267948966)".to_owned();
        for step in &plan.steps {
            let nitride::relations::EntityKind::Operation {
                catalog_id: operation,
                ..
            } = &a.entity(step.operation).unwrap().kind
            else {
                unreachable!()
            };
            let surface = match operation.as_str() {
                "ParametricCad.ReverseWinding" => "reverse_winding",
                "ParametricCad.Bridge" => "bridge",
                "ParametricCad.Direct" => "direct",
                _ => panic!("unexpected conversion operation"),
            };
            expression = format!("{surface}({expression})");
        }
        expression.push(';');
        let angle = execute_cad(&expression);
        assert_eq!(angle.to_bits(), (-std::f64::consts::FRAC_PI_2).to_bits());
        let inputs = [angle, -1.5, 0.0, 16.0, 2.0, 8.0];
        let torque = runner.evaluate(&inputs).unwrap()[0];
        assert_eq!(torque.to_bits(), handwritten(inputs).to_bits());
        println!(
            "relation context={available} cost={} steps={} cad_angle_rad={angle:.9} torque={torque:.9} examined={}",
            plan.cost,
            plan.steps.len(),
            result.examined
        );
    }
    let length = a
        .compose(CompositionRequest {
            from: id("ParametricCad.Millimetres"),
            to: id("ParametricCad.LengthParameter"),
            goal: None,
            available: &[],
            budget: 100,
        })
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(length.steps.len(), 1);
    assert_eq!(execute_cad("length_dimension(millimetres(1250));"), 1250.0);
    let incompatible = a
        .compose(CompositionRequest {
            from: id("ParametricCad.Millimetres"),
            to: id("GravityController.Angle"),
            goal: None,
            available: &[id("CalibratedBridge")],
            budget: 100,
        })
        .unwrap();
    assert_eq!(incompatible.status, CompositionStatus::NoPath);
    assert!(matches!(
        a.query(
            QueryKind::Incompatible,
            id("ParametricCad.LengthParameter"),
            id("GravityController.Angle"),
            100
        )
        .unwrap(),
        QueryResult::Proven(_)
    ));
    assert!(
        Engine::new(&cad::LANGUAGE)
            .compile("bridge(millimetres(12));")
            .is_err()
    );
    println!(
        "relation length_mm=1250 angle_conversion=blocked force_proof_steps={}",
        proof.steps.len()
    );
}

#[test]
fn cross_catalog_relation_composition() {
    run();
}
