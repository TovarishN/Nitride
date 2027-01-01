//! Derive a range-specialized PD graph; preserve general fallback and errors.
use super::{INPUTS, compile, handwritten, profile};
use nitride::{
    numeric::RunError,
    semantic_graph::Graph,
    semantic_optimizer::{ExecuteError, Interval, Optimizer, Variant, Weights, prove_ranges},
};
use std::{fmt::Write as _, path::Path};

fn interval(min: f64, max: f64) -> Interval {
    Interval::new(min, max).unwrap()
}
fn sample(i: usize) -> [f64; 6] {
    match i {
        0 => [-0.0, 0.0, 0.0, 1.0, 1.0, 3.0],
        1 => [0.0, -0.0, -0.0, 1.0, 1.0, 3.0],
        _ => [
            (i % 33) as f64 / 64.0 - 0.25,
            (i / 33 % 33) as f64 / 64.0 - 0.25,
            (i % 17) as f64 / 64.0 - 0.125,
            1.0 + (i % 4) as f64,
            (i % 9) as f64 / 4.0,
            3.0 + (i % 6) as f64,
        ],
    }
}
pub(super) fn run(export: Option<&Path>) {
    let source = include_str!("../optimizer/Controller.control");
    let (program, _) = compile(&[source]);
    let graph = Graph::compile_profile(&program, INPUTS, &profile()).unwrap();
    let domain = [
        interval(-0.25, 0.25),
        interval(-0.25, 0.25),
        interval(-0.125, 0.125),
        interval(1.0, 4.0),
        interval(0.0, 2.0),
        interval(3.0, 8.0),
    ];
    let optimizer = Optimizer::derive(&graph, &domain).unwrap();
    let proof = optimizer.proof();
    assert!(proof.all_finite());
    assert!(proof.proves_output(0, interval(-2.25, 2.25)));
    assert!(proof.proves_output(1, interval(-2.25, 2.25)));
    assert!(!proof.proves_output(0, interval(-2.0, 2.0)));
    let general = optimizer.candidate(Variant::General).unwrap();
    let pruned = optimizer.candidate(Variant::DomainPruned).unwrap();
    let specialized = optimizer.candidate(Variant::DomainSpecialized).unwrap();
    assert_eq!(general.metrics().operations, 8);
    assert_eq!(pruned.metrics().operations, 7);
    assert_eq!(specialized.metrics().operations, 4);
    let preferred = optimizer.choose(Weights {
        operations: 10,
        checks: 1,
        scratch_slots: 1,
    });
    assert_eq!(preferred, Variant::DomainSpecialized);
    assert!(optimizer.pareto().contains(&Variant::General));
    assert!(optimizer.pareto().contains(&preferred));
    let mut dispatcher = optimizer.dispatcher(preferred).unwrap();
    let mut direct: Vec<_> = optimizer.candidates().iter().map(|c| c.runner()).collect();
    let mut reference = graph.evaluator();
    for i in 0..4096 {
        let input = sample(i);
        let checked = reference.evaluate(&input).unwrap();
        let (variant, actual) = dispatcher.evaluate(&input).unwrap();
        assert_eq!(variant, preferred);
        for (v, &id) in actual.iter().zip(graph.outputs()) {
            assert_eq!(v.to_bits(), checked[id].to_bits());
        }
        for r in &mut direct {
            let actual = r.evaluate(&input).unwrap();
            for (v, &id) in actual.iter().zip(graph.outputs()) {
                assert_eq!(v.to_bits(), checked[id].to_bits());
            }
        }
        assert_eq!(actual[0].to_bits(), handwritten(input).to_bits());
        let mut outside = input;
        outside[5] = if i % 2 == 0 { 0.0 } else { -0.0 };
        let checked = reference.evaluate(&outside).unwrap();
        let (variant, actual) = dispatcher.evaluate(&outside).unwrap();
        assert_eq!(variant, Variant::General);
        for (v, &id) in actual.iter().zip(graph.outputs()) {
            assert_eq!(v.to_bits(), checked[id].to_bits());
        }
        assert_eq!(actual[0].to_bits(), handwritten(outside).to_bits());
    }
    let overflow = [f64::MAX, 0.0, 0.0, 1.0, 1.0, 3.0];
    let expected_error = reference.evaluate(&overflow).unwrap_err();
    assert!(matches!(expected_error, RunError::NonfiniteNode(_)));
    assert_eq!(
        dispatcher.evaluate(&overflow).unwrap_err(),
        ExecuteError::Numeric(expected_error)
    );
    assert_eq!(
        dispatcher
            .evaluate(&[f64::NAN, 0.0, 0.0, 1.0, 1.0, 3.0])
            .unwrap_err(),
        ExecuteError::Numeric(RunError::NonfiniteInput(0))
    );
    assert_eq!(
        dispatcher.evaluate(&[]).unwrap_err(),
        ExecuteError::Numeric(RunError::InputCount)
    );
    assert_eq!(dispatcher.evaluate(&sample(0)).unwrap().0, preferred);

    let mut wide = domain;
    wide[0] = interval(-f64::MAX, f64::MAX);
    let unproven = Optimizer::derive(&graph, &wide).unwrap();
    assert!(!unproven.proof().all_finite());
    assert_eq!(unproven.candidates().len(), 1);
    assert!(!unproven.proof().proves_output(0, interval(-8.0, 8.0)));
    assert!(prove_ranges(&graph, &domain[..5]).is_err());
    let (division, _) = compile(&["let invalid : Angle = divide(target, 0); target;"]);
    let division = Graph::compile_profile(&division, INPUTS, &profile()).unwrap();
    let unknown = Optimizer::derive(&division, &domain).unwrap();
    assert_eq!(unknown.candidates().len(), 1);
    assert!(
        unknown
            .proof()
            .unknown()
            .iter()
            .any(|u| u.reason == nitride::semantic_optimizer::UnknownReason::PossibleZeroDivisor)
    );
    let error = division.evaluator().evaluate(&sample(0)).unwrap_err();
    assert_eq!(
        unknown
            .dispatcher(Variant::General)
            .unwrap()
            .evaluate(&sample(0))
            .unwrap_err(),
        ExecuteError::Numeric(error)
    );

    // Actual local timing of 256 in-domain rows. No timing threshold and no
    // portable speedup claim; direct candidate timings exclude dispatch.
    let rows: Vec<_> = (0..256).map(sample).collect();
    let refs: Vec<_> = rows.iter().map(|row| row.as_slice()).collect();
    let calibration = optimizer.calibrate(&refs, 5).unwrap();
    let mut report = String::from("variant\toperations\tchecks\tscratch_slots\tmedian_batch_ns\n");
    for measurement in calibration.measurements() {
        let m = optimizer.candidate(measurement.variant).unwrap().metrics();
        writeln!(
            report,
            "{:?}\t{}\t{}\t{}\t{}",
            measurement.variant,
            m.operations,
            m.checks,
            m.scratch_slots,
            measurement.median_batch_ns
        )
        .unwrap();
    }
    println!(
        "optimizer: 4096 domain and 4096 fallback parity rows, preferred={preferred:?}, measured={:?}\n{report}",
        calibration.fastest()
    );
    if let Some(path) = export {
        let path = path.join("optimizer");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("NitrideOptimizedPlan.cs"),
            optimizer.emit_csharp(preferred).unwrap(),
        )
        .unwrap();
        std::fs::write(path.join("metrics.tsv"), report).unwrap();
        let mut evidence = String::from("variant\tevidence\n");
        for candidate in optimizer.candidates() {
            for reason in candidate.evidence() {
                writeln!(evidence, "{:?}\t{reason:?}", candidate.variant()).unwrap();
            }
        }
        std::fs::write(path.join("evidence.tsv"), evidence).unwrap();
        let mut bounds = String::from("term\ttype\tmin\tmax\n");
        for (id, bound) in proof.bounds().iter().enumerate() {
            let bound = bound.unwrap();
            writeln!(
                bounds,
                "{id}\t{}\t{}\t{}",
                graph.nodes()[id].ty,
                bound.min(),
                bound.max()
            )
            .unwrap();
        }
        std::fs::write(path.join("bounds.tsv"), bounds).unwrap();
        let RunError::NonfiniteNode(term) = expected_error else {
            unreachable!()
        };
        std::fs::write(path.join("expected-failure-node.txt"), term.to_string()).unwrap();
    }
}

#[test]
fn optimizer_derives_certified_variants_and_preserves_fallback() {
    run(None);
}
