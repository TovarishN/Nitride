//! Joint strategy compatibility avoids the cheaper discontinuous PD switch.
//! The deliberately admitted reflected spring is an illustrative envelope
//! strategy, not equivalent to PD and not a real robot controller.
use super::{INPUTS, compile as compile_dsl, profile, synthesis_demo::render_plan};
use nitride::{
    relations::Algebra,
    semantic_graph::Graph,
    semantic_optimizer::{Interval, IntrinsicCosts, TargetCosts, Variant, Weights},
    semantic_pipeline::{
        CoreLimits, ExecutionMode, JointTransitionOptions, JointTransitionStatus, JointWorkload,
        OutputLimit, PartitionOptions, ScheduleCosts, ScheduleError, ScheduleOptions,
        ScheduleStatus, TransitionOptions, TransitionRunError, TransitionState, TransitionStatus,
        WorkloadCost, WorkloadEdge, WorkloadPoint, compile_joint_transitions,
        compile_target_transitions, compile_transitioned, compile_workload_transitions,
    },
    synthesis::{Request, Synthesis, constrained::Policy},
};
use std::path::Path;
fn interval(a: f64, b: f64) -> Interval {
    Interval::new(a, b).unwrap()
}
fn row(target: f64) -> [f64; 6] {
    [target, 0.0, 1.0, 4.0, 2.0, 4.0]
}
fn sample(i: usize) -> [f64; 6] {
    let phase = i % 128;
    let target = if phase <= 64 {
        phase as f64 / 64.0
    } else {
        (128 - phase) as f64 / 64.0
    };
    [
        target,
        if i.is_multiple_of(2) { 0.0 } else { -0.0 },
        1.0,
        4.0,
        2.0,
        4.0,
    ]
}
pub(super) fn run(export: Option<&Path>) {
    let algebra = Algebra::parse(
        include_str!("../synthesis/Controller.nrel"),
        &[&super::language::LANGUAGE],
    )
    .unwrap();
    let profile = profile();
    let base = include_str!("../synthesis/Controller.nsynth").replace(
        "rule error",
        "slot negativeSpring GravityController.Torque\nrule error",
    );
    let source = format!(
        "{base}{}\nrule negate-spring GravityController.NegTorque springTorque -> negativeSpring cost 1\nrule reflect GravityController.SubTorque negativeSpring negativeLimit -> desiredTorque cost 3\n",
        include_str!("../constraints/Approximate.nsynth")
    );
    let s = Synthesis::parse(&source, &algebra, &[&profile]).unwrap();
    let policy_source = include_str!("../constraints/Strict.npolicy")
        .replace("range desiredTorque -3 3", "range desiredTorque 0 2")
        .replace(
            "within torque desiredTorque 2",
            "within torque desiredTorque 0",
        );
    let policy=Policy::parse(&format!("{policy_source}\nresource negate-spring work 1 scratch 8\nresource reflect work 1 scratch 8\n"),&s).unwrap();
    let inputs: Vec<_> = INPUTS.iter().map(|i| s.slot_id(i.name).unwrap()).collect();
    let goals = [s.slot_id("torque").unwrap()];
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
        interval(4.0, 4.0),
    ];
    let partition = PartitionOptions {
        domain: &domain,
        axes: &[0],
        weights: Weights {
            operations: 10,
            checks: 1,
            scratch_slots: 1,
        },
        limits: CoreLimits {
            operations: Some(5),
            ..CoreLimits::default()
        },
        max_depth: 1,
        max_leaves: 2,
        work_budget: 600_000,
    };
    let transitions = TransitionOptions {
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
    let local = compile_transitioned(&policy, request, partition, transitions).unwrap();
    assert_eq!(local.status, TransitionStatus::BoundaryUnproven);
    let incompatible = local.boundary.unwrap();
    let jump = incompatible.faces[0].outputs[0].difference.unwrap();
    assert!(jump.max() < -1.99);
    let options = JointTransitionOptions {
        partition,
        transitions,
        max_cells: 8,
        max_candidates: 512,
        combination_work_budget: 200_000,
        split_penalty: 5,
    };
    let result = compile_joint_transitions(&policy, request, options).unwrap();
    assert_eq!(result.status, JointTransitionStatus::Compiled);
    assert_eq!(result.cells.len(), 3);
    assert!(result.stats.rejected_pairs > 0);
    let objective = result.objective.unwrap();
    assert_eq!(objective.declared_cost, 16);
    assert_eq!(objective.leaves, 2);
    let compiled = result.compiled.unwrap();
    let boundary = compiled.boundary();
    let difference = boundary.faces[0].outputs[0].difference.unwrap();
    assert_eq!(
        difference,
        interval(-4.440892098500626e-16, -4.440892098500626e-16)
    );
    let regions = compiled.partition().regions();
    assert_eq!(regions[0].selected_policy().plan().cost(), 6);
    assert_eq!(regions[1].selected_policy().plan().cost(), 10);
    assert!(
        regions[1]
            .selected_policy()
            .plan()
            .steps()
            .iter()
            .any(|s| s.rule.name == "reflect")
    );
    // Aggregate the exact 8192-call periodic trace, including the final
    // missing wraparound edge. Counts are ranking evidence, not proofs.
    let rows: Vec<_> = (0..128).map(sample).collect();
    let points: Vec<_> = rows
        .iter()
        .map(|inputs| WorkloadPoint { inputs, visits: 64 })
        .collect();
    let edges: Vec<_> = (0..128)
        .map(|i| WorkloadEdge {
            from: i,
            to: (i + 1) % 128,
            count: if i == 127 { 63 } else { 64 },
        })
        .collect();
    let workload = JointWorkload {
        points: &points,
        edges: &edges,
        dispatch_cost: 2,
        switch_cost: 5,
        worst_case_weight: 3,
    };
    let workload_result =
        compile_workload_transitions(&policy, request, options, workload).unwrap();
    assert_eq!(workload_result.status, JointTransitionStatus::Compiled);
    let workload_plan = workload_result.compiled.unwrap();
    let workload_cost = workload_result.workload_cost.unwrap();
    let workload_objective = workload_result.objective.unwrap();
    // Independently count the selected regions and observed transitions using
    // the executable, rather than the optimizer's tree-search accounting.
    let scores: Vec<_> = workload_plan
        .partition()
        .regions()
        .iter()
        .map(|p| {
            let m = p
                .variants()
                .into_iter()
                .find(|v| v.variant == p.preferred())
                .unwrap()
                .metrics;
            (10 * m.operations + m.checks + m.scratch_slots) as u128
        })
        .collect();
    assert_eq!(scores.len(), 2);
    let mut measured = WorkloadCost {
        split: 5,
        worst_case: *scores.iter().max().unwrap() + 2,
        ..WorkloadCost::default()
    };
    // Illustrative scalar target profile, not hardware timing data.
    let target = TargetCosts {
        intrinsics: IntrinsicCosts {
            neg: 2,
            sub: 3,
            mul: 9,
            min: 7,
            max: 7,
            ..IntrinsicCosts::uniform(4)
        },
        input_read: 2,
        constant_read: 1,
        scratch_read: 3,
        scratch_write: 3,
        output_write: 2,
        check: 1,
        scratch_slot: 4,
    };
    let targeted =
        compile_target_transitions(&policy, request, options, target, Some(workload)).unwrap();
    assert_eq!(targeted.status, JointTransitionStatus::Compiled);
    let target_plan = targeted.compiled.unwrap();
    let target_breakdown = targeted.workload_cost.unwrap();
    let target_objective = targeted.objective.unwrap();
    let target_scores: Vec<_> = target_plan
        .partition()
        .regions()
        .iter()
        .map(|p| p.target_cost(p.preferred(), target).unwrap())
        .collect();
    assert_eq!(target_scores.len(), 2);
    let mut target_measured = WorkloadCost {
        split: 5,
        worst_case: target_scores
            .iter()
            .map(|c| u128::from(c.total()))
            .max()
            .unwrap()
            + 2,
        ..WorkloadCost::default()
    };
    let mut target_runner = target_plan.runner();
    let mut workload_runner = workload_plan.runner();
    let mut graphs = vec![];
    let outdir = export.map(|p| p.join("joint-transitions"));
    if let Some(path) = &outdir {
        std::fs::create_dir_all(path).unwrap();
        let target_path = path.join("target");
        std::fs::create_dir_all(&target_path).unwrap();
        std::fs::write(
            target_path.join("NitrideTransitionPlan.cs"),
            target_plan.emit_csharp(),
        )
        .unwrap();
        std::fs::write(target_path.join("target.txt"), format!("profile: {target:?}\ncore costs: {target_scores:?}\nobjective: {target_objective:?}\nworkload: {target_breakdown:?}")).unwrap();
        std::fs::write(
            path.join("workload.txt"),
            format!(
                "objective: {workload_objective:?}\ncost: {workload_cost:?}\nstats: {:?}",
                workload_result.stats
            ),
        )
        .unwrap();
        std::fs::write(
            path.join("NitrideTransitionPlan.cs"),
            compiled.emit_csharp(),
        )
        .unwrap();
        std::fs::write(path.join("joint.txt"),format!("local failure:\n{incompatible:#?}\nobjective:{objective:#?}\nstats:{:#?}\ncells:{:#?}\nboundary:{boundary:#?}\nfirst rejection:{:#?}",result.stats,result.cells,result.first_rejection)).unwrap();
    }
    for (region, plan) in regions.iter().enumerate() {
        let metrics = plan.variants();
        assert_eq!(
            metrics[2].metrics.operations,
            if region == 0 { 2 } else { 5 }
        );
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
        .map(|p| p.selected_policy().runner())
        .collect();
    let trace_rows: Vec<_> = (0..8192).map(sample).collect();
    let trace: Vec<&[f64]> = trace_rows.iter().map(|r| r.as_slice()).collect();
    // Independent instances, never a batch of stateful transition calls.
    use nitride::semantic_optimizer::{BatchCosts, BatchMode, simd_available};
    let mut batch = compiled
        .partition()
        .batch_runner(
            127,
            BatchMode::Auto(BatchCosts {
                scalar: IntrinsicCosts::uniform(10),
                simd_pair: IntrinsicCosts::uniform(10),
                simd_setup: 1,
            }),
        )
        .unwrap();
    let mut baseline = compiled.partition().runner();
    let mut scalar_evaluations = 0;
    let mut simd_pairs = 0;
    for chunk in trace.chunks(127) {
        let out = batch.evaluate(chunk).unwrap();
        scalar_evaluations += out.stats.scalar_evaluations;
        simd_pairs += out.stats.simd_pairs;
        for (i, input) in chunk.iter().enumerate() {
            let (selected, expected) = baseline.evaluate(input).unwrap();
            let (actual_selected, actual) = out.row(i).unwrap().unwrap();
            assert_eq!(selected, actual_selected);
            assert_eq!(actual[0].to_bits(), expected[0].to_bits());
        }
    }
    assert_eq!(scalar_evaluations + 2 * simd_pairs, 28_480);
    if simd_available() {
        assert!(simd_pairs > 0);
    }
    let invalid_rows: &[&[f64]] = &[&row(0.5), &row(1.1), &[], &row(0.75)];
    let invalid_batch = batch.evaluate(invalid_rows).unwrap();
    for (i, input) in invalid_rows.iter().enumerate() {
        match baseline.evaluate(input) {
            Ok((selected, expected)) => {
                let (s, v) = invalid_batch.row(i).unwrap().unwrap();
                assert_eq!(s, selected);
                assert_eq!(v[0].to_bits(), expected[0].to_bits());
            }
            Err(e) => assert_eq!(invalid_batch.row(i).unwrap().unwrap_err(), e),
        }
    }
    println!(
        "Gravity batch: 8192 independent bitwise rows, {simd_pairs} SIMD pairs, {scalar_evaluations} scalar evaluations"
    );
    if let Some(path) = &outdir {
        std::fs::write(
            path.join("batch.txt"),
            format!(
                "rows: 8192\nsimd_pairs: {simd_pairs}\nscalar_evaluations: {scalar_evaluations}"
            ),
        )
        .unwrap();
    }
    // Two independently certified output contracts over the same physical
    // input tuple: torque command and desired torque telemetry. Only the
    // left region is used here, not mutually exclusive regional strategies.
    use nitride::semantic_pipeline::{
        CompileOptions, FusedPolicyRunner, PolicyFusionMember, ProofMode, compile,
    };
    let telemetry = compile(
        &policy,
        nitride::synthesis::constrained::PolicyRequest {
            search: Request {
                goals: &[s.slot_id("desiredTorque").unwrap()],
                ..request
            },
            samples: &[],
        },
        CompileOptions {
            domain: regions[0].certificate().domain(),
            weights: partition.weights,
            proof_mode: ProofMode::SearchProven,
        },
    )
    .unwrap()
    .compiled
    .unwrap();
    let mapping = [0, 1, 2, 3, 4, 5];
    let mut fusion = FusedPolicyRunner::new(
        6,
        &[
            PolicyFusionMember {
                policy: &regions[0],
                inputs: &mapping,
            },
            PolicyFusionMember {
                policy: &telemetry,
                inputs: &mapping,
            },
        ],
    )
    .unwrap();
    let mut torque = regions[0].runner();
    let mut desired = telemetry.runner();
    let mut original_ops = 0;
    let mut fused_ops = 0;
    for i in 0..8192 {
        let input = row((i % 65) as f64 / 128.0);
        let output = fusion.evaluate(&input).unwrap();
        assert_eq!(output.stats.fallback_members, 0);
        original_ops += output.stats.original_operations;
        fused_ops += output.stats.evaluated;
        for (index, reference) in [&mut torque, &mut desired].into_iter().enumerate() {
            let (variant, expected) = reference.evaluate(&input).unwrap();
            let (actual_variant, actual) = output.member(index).unwrap().unwrap();
            assert_eq!(variant, actual_variant);
            assert_eq!(actual[0].to_bits(), expected[0].to_bits());
        }
    }
    assert_eq!((original_ops, fused_ops), (32_768, 16_384));
    println!(
        "Gravity fusion: 8192 pairs of bitwise policy outputs, {original_ops} separate operations -> {fused_ops} fused operations"
    );
    if let Some(path) = &outdir {
        std::fs::write(
            path.join("fusion.txt"),
            format!(
                "pairs: 8192\noriginal_operations: {original_ops}\nfused_operations: {fused_ops}\n"
            ),
        )
        .unwrap();
    }
    // Global planner: shared torque/telemetry inputs plus an independently
    // held target for another controller. Profile a short trace; then verify
    // a longer workload with the chosen architecture.
    use nitride::semantic_pipeline::{
        GlobalCosts, GlobalMode, GlobalOptions, GlobalStatus, synthesize_global_execution,
    };
    let other_mapping = [6, 1, 2, 3, 4, 5];
    let descriptors = [
        PolicyFusionMember {
            policy: &regions[0],
            inputs: &mapping,
        },
        PolicyFusionMember {
            policy: &telemetry,
            inputs: &mapping,
        },
        PolicyFusionMember {
            policy: &regions[0],
            inputs: &other_mapping,
        },
    ];
    let global_rows: Vec<_> = (0..8192)
        .map(|i| {
            let [a, b, c, d, e, f] = row((i % 65) as f64 / 128.);
            [a, b, c, d, e, f, 0.25]
        })
        .collect();
    let global_trace: Vec<_> = global_rows.iter().map(|r| r.as_slice()).collect();
    let global = synthesize_global_execution(
        7,
        &descriptors,
        &global_trace[..128],
        GlobalOptions {
            capacity: 16,
            costs: GlobalCosts {
                scalar_operation: 100,
                batch_scalar_operation: 100,
                simd_pair: 200,
                dependency_scan: 1,
                input_compare: 1,
                fusion_scan: 1,
                batch_setup: 10,
                worker_launch: 100,
                barrier: 100,
                buffer_byte: 0,
            },
            max_value_buffer_bytes: 4096,
            parallel_workers: nitride::semantic_optimizer::parallel_workers_supported(2)
                .then_some(2),
            allow_simd: true,
            profile_work_budget: 1_000_000,
            search_work_budget: 10_000,
        },
    )
    .unwrap();
    assert_eq!(global.status, GlobalStatus::Compiled);
    let global_plan = global.selected.unwrap();
    assert_eq!(
        global_plan
            .groups()
            .iter()
            .map(|g| g.mode)
            .collect::<Vec<_>>(),
        [GlobalMode::Fused, GlobalMode::Incremental]
    );
    let mut optimized = global_plan.runner();
    let mut refs = [regions[0].runner(), telemetry.runner(), regions[0].runner()];
    for chunk in global_trace.chunks(16) {
        let out = optimized.evaluate(chunk).unwrap();
        for (r, input) in chunk.iter().enumerate() {
            for (m, base) in refs.iter_mut().enumerate() {
                let local = if m == 2 {
                    [input[6], input[1], input[2], input[3], input[4], input[5]]
                } else {
                    input[..6].try_into().unwrap()
                };
                let (v, expected) = base.evaluate(&local).unwrap();
                let (av, actual) = out.cell(r, m).unwrap().unwrap();
                assert_eq!(v, av);
                assert_eq!(expected[0].to_bits(), actual[0].to_bits());
            }
        }
    }
    let separate_cost: u128 = global
        .candidates
        .iter()
        .filter(|g| g.mode == GlobalMode::Sequential)
        .map(|g| g.execution_cost)
        .sum();
    let summary = format!(
        "profile rows: 128\nverification rows: 8192\npolicy results: 24576\nsequential score: {separate_cost}\nselected objective: {:?}\nselected groups: {:?}\nprofile work: {}\nsearch work: {}\n",
        global_plan.objective(),
        global_plan.groups(),
        global.profile_work,
        global.search_work
    );
    println!("Gravity global schedule: {summary}");
    if let Some(path) = &outdir {
        std::fs::write(path.join("global-execution.txt"), summary).unwrap();
    }
    let schedule_options = ScheduleOptions {
        costs: ScheduleCosts {
            intrinsics: IntrinsicCosts::uniform(10),
            scan: 1,
            input_compare: 0,
            buffer_byte: 0,
        },
        max_value_buffer_bytes: 4096,
        profile_work_budget: 1_000_000,
        search_work_budget: 1000,
    };
    #[cfg(not(target_family = "wasm"))]
    {
        use nitride::semantic_pipeline::ParallelScheduleOptions;
        let parallel_options = ParallelScheduleOptions {
            workers: 2,
            worker_launch: 100,
            barrier: 100,
        };
        let report = compiled
            .synthesize_parallel_schedule(&trace[..128], schedule_options, parallel_options)
            .unwrap();
        assert_eq!(report.status, ScheduleStatus::Compiled);
        assert!(report.regions.iter().all(|e| e.parallel.is_some()));
        let schedule = report.selected.unwrap();
        assert!(
            schedule
                .modes()
                .iter()
                .all(|m| *m != ExecutionMode::Parallel)
        );
        println!(
            "Gravity parallel comparison (128 rows): modes {:?}, model {:?}",
            schedule.modes(),
            report.regions
        );
        if let Some(path) = &outdir {
            std::fs::write(
                path.join("parallel-schedule.txt"),
                format!(
                    "modes: {:?}\nobjective: {:?}\nregions: {:#?}",
                    schedule.modes(),
                    schedule.objective(),
                    report.regions
                ),
            )
            .unwrap();
        }
    }
    let schedule_report = compiled
        .synthesize_schedule(&trace, schedule_options)
        .unwrap();
    assert_eq!(schedule_report.status, ScheduleStatus::Compiled);
    let schedule = schedule_report.selected.as_ref().unwrap();
    assert_eq!(
        schedule.modes(),
        [ExecutionMode::Sequential, ExecutionMode::Incremental]
    );
    let high_scan = compiled
        .synthesize_schedule(
            &trace,
            ScheduleOptions {
                costs: ScheduleCosts {
                    scan: 20,
                    ..schedule_options.costs
                },
                ..schedule_options
            },
        )
        .unwrap();
    assert_eq!(
        high_scan.selected.unwrap().modes(),
        [ExecutionMode::Sequential; 2]
    );
    let free_scan = compiled
        .synthesize_schedule(
            &trace,
            ScheduleOptions {
                costs: ScheduleCosts {
                    scan: 0,
                    ..schedule_options.costs
                },
                ..schedule_options
            },
        )
        .unwrap();
    assert_eq!(
        free_scan.selected.unwrap().modes(),
        [ExecutionMode::Incremental; 2]
    );
    let all_sequential_bytes = 8 + schedule_report
        .regions
        .iter()
        .map(|e| e.sequential.value_buffer_bytes)
        .sum::<usize>();
    let limited = compiled
        .synthesize_schedule(
            &trace,
            ScheduleOptions {
                max_value_buffer_bytes: all_sequential_bytes,
                ..schedule_options
            },
        )
        .unwrap();
    assert_eq!(
        limited.selected.unwrap().modes(),
        [ExecutionMode::Sequential; 2]
    );
    let impossible = compiled
        .synthesize_schedule(
            &trace,
            ScheduleOptions {
                max_value_buffer_bytes: all_sequential_bytes - 1,
                ..schedule_options
            },
        )
        .unwrap();
    assert_eq!(impossible.status, ScheduleStatus::NoFeasibleSchedule);
    assert!(impossible.selected.is_none());
    let interrupted = compiled
        .synthesize_schedule(
            &trace,
            ScheduleOptions {
                search_work_budget: 1,
                ..schedule_options
            },
        )
        .unwrap();
    assert_eq!(interrupted.status, ScheduleStatus::SearchBudgetExceeded);
    assert!(interrupted.selected.is_none());
    let incomplete = compiled
        .synthesize_schedule(
            &trace,
            ScheduleOptions {
                profile_work_budget: 1,
                ..schedule_options
            },
        )
        .unwrap();
    assert_eq!(incomplete.status, ScheduleStatus::ProfileBudgetExceeded);
    assert!(incomplete.selected.is_none() && incomplete.regions.is_empty());
    assert!(matches!(
        compiled.synthesize_schedule(&[&row(1.1)], schedule_options),
        Err(ScheduleError::TraceRejected { row: 0, .. })
    ));
    let mut mixed = schedule.runner();
    let mut mixed_evaluated = 0;
    let mut mixed_reused = 0;
    let mut runner = compiled.runner();
    let mut incremental = compiled.incremental_runner();
    let mut evaluated = 0;
    let mut reused = 0;
    let mut switches = 0;
    for i in 0..8192 {
        let input = sample(i);
        let region = usize::from(input[0] > 0.5);
        let before = runner.state();
        let (selected, out) = runner.evaluate(&input).unwrap();
        assert_eq!(selected.region, region);
        assert_eq!(selected.variant, Variant::DomainSpecialized);
        let (mixed_choice, step, mixed_out) = mixed.evaluate(&input).unwrap();
        assert_eq!(mixed_choice, selected);
        assert_eq!(mixed_out[0].to_bits(), out[0].to_bits());
        mixed_evaluated += step.evaluated;
        mixed_reused += step.reused;
        let (inc_choice, stats, inc_out) = incremental.evaluate(&input).unwrap();
        assert_eq!(inc_choice, selected);
        assert_eq!(inc_out[0].to_bits(), out[0].to_bits());
        evaluated += stats.evaluated;
        reused += stats.reused;
        if before.is_some_and(|s| s.region != region) {
            switches += 1;
        }
        let target_previous = target_runner.state();
        let (target_choice, target_out) = target_runner.evaluate(&input).unwrap();
        assert_eq!(target_choice.region, region);
        assert_eq!(target_out[0].to_bits(), out[0].to_bits());
        target_measured.core += u128::from(target_scores[region].total());
        target_measured.dispatch += 2;
        if target_previous.is_some_and(|s| s.region != region) {
            target_measured.switches += 5;
        }
        let previous = workload_runner.state();
        let (choice, workload_out) = workload_runner.evaluate(&input).unwrap();
        assert_eq!(choice.region, region);
        assert_eq!(workload_out[0].to_bits(), out[0].to_bits());
        measured.core += scores[choice.region];
        measured.dispatch += 2;
        if previous.is_some_and(|s| s.region != choice.region) {
            measured.switches += 5;
        }
        let expected = original[region].evaluate(&input).unwrap();
        let reference = checked[region].evaluate(&input).unwrap();
        let spring = input[3] * (input[0] - input[1]);
        let desired = if region == 0 {
            spring
        } else {
            -spring - (-input[5])
        };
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
        assert_eq!(incremental.state(), runner.state());
        assert_eq!(mixed.state(), runner.state());
    }
    assert_eq!(switches, 128);
    assert!(reused > 0);
    assert_eq!(evaluated + reused, 28_480);
    assert_eq!(mixed_evaluated + mixed_reused, 28_480);
    assert_eq!(
        mixed_evaluated,
        schedule_report.regions[0].sequential.evaluated
            + schedule_report.regions[1].incremental.evaluated
    );
    assert_eq!(mixed_reused, schedule_report.regions[1].incremental.reused);
    println!(
        "mixed execution schedule: {:?}, objective {:?}, {mixed_evaluated} evaluated, {mixed_reused} reused, all-sequential buffer {all_sequential_bytes}, profile regions {:?}",
        schedule.modes(),
        schedule.objective(),
        schedule_report.regions
    );
    mixed.reset();
    mixed.evaluate(&row(0.46875)).unwrap();
    let before = mixed.state();
    assert!(matches!(
        mixed.evaluate(&row(0.53125)),
        Err(TransitionRunError::Dwell { .. })
    ));
    assert_eq!(mixed.state(), before);
    mixed.evaluate(&row(0.484375)).unwrap();
    assert_eq!(mixed.evaluate(&row(0.515625)).unwrap().1.evaluated, 5);
    assert!(matches!(
        mixed.evaluate(&row(0.9)),
        Err(TransitionRunError::StepDelta { .. })
    ));
    assert_eq!(mixed.evaluate(&row(0.515625)).unwrap().1.evaluated, 0);
    if let Some(path) = &outdir {
        std::fs::write(
            path.join("execution-schedule.txt"),
            format!(
                "modes: {:?}\nobjective: {:?}\nregions: {:#?}\nprofile work: {}\nsearch work: {}",
                schedule.modes(),
                schedule.objective(),
                schedule_report.regions,
                schedule_report.profile_work,
                schedule_report.search_work
            ),
        )
        .unwrap();
    }
    if let Some(path) = &outdir {
        let descriptions: Vec<_> = regions
            .iter()
            .map(|p| p.execution_plan(p.preferred()).unwrap())
            .collect();
        std::fs::write(
            path.join("execution-plan.txt"),
            format!("evaluated: {evaluated}\nreused: {reused}\nplans: {descriptions:#?}"),
        )
        .unwrap();
    }
    println!(
        "incremental transitions: {evaluated} intrinsic evaluations, {reused} reused, 8192 bitwise rows"
    );
    incremental.reset();
    incremental.evaluate(&row(0.46875)).unwrap();
    let before = incremental.state();
    assert!(matches!(
        incremental.evaluate(&row(0.53125)),
        Err(TransitionRunError::Dwell { .. })
    ));
    assert_eq!(incremental.state(), before);
    incremental.evaluate(&row(0.484375)).unwrap();
    // The failed dwell call did not warm the right region.
    let (_, stats, out) = incremental.evaluate(&row(0.515625)).unwrap();
    assert_eq!(stats.evaluated, 5);
    assert_eq!(out, [1.9375]);
    assert!(matches!(
        incremental.evaluate(&row(0.9)),
        Err(TransitionRunError::StepDelta { .. })
    ));
    let (_, stats, out) = incremental.evaluate(&row(0.515625)).unwrap();
    assert_eq!(stats.evaluated, 0);
    assert_eq!(out, [1.9375]);
    incremental.reset();
    assert_eq!(incremental.evaluate(&row(0.515625)).unwrap().1.evaluated, 5);

    assert_eq!(measured, workload_cost);
    assert_eq!(target_measured, target_breakdown);
    assert_eq!(
        target_measured.total(workload.worst_case_weight),
        target_objective.score
    );
    println!(
        "target transitions: {target_objective:?}, {target_breakdown:?}, per-leaf {target_scores:?}; 8192 bitwise rows"
    );

    assert_eq!(
        measured.total(workload.worst_case_weight),
        workload_objective.score
    );
    println!(
        "workload transitions: {workload_objective:?}, {workload_cost:?}; 8192 independently counted executions and {switches} switches"
    );
    runner.reset();
    runner.evaluate(&row(0.46875)).unwrap();
    assert_eq!(
        runner.evaluate(&row(0.53125)).unwrap_err(),
        TransitionRunError::Dwell {
            from: 0,
            to: 1,
            accepted: 1,
            required: 2
        }
    );
    runner.evaluate(&row(0.484375)).unwrap();
    runner.evaluate(&row(0.515625)).unwrap();
    let state = runner.state();
    assert_eq!(
        runner.evaluate(&row(0.484375)).unwrap_err(),
        TransitionRunError::Dwell {
            from: 1,
            to: 0,
            accepted: 1,
            required: 2
        }
    );
    assert_eq!(
        runner.evaluate(&row(0.9)).unwrap_err(),
        TransitionRunError::StepDelta { output: 0 }
    );
    assert!(matches!(
        runner.evaluate(&row(1.1)),
        Err(TransitionRunError::Partition(_))
    ));
    assert_eq!(runner.state(), state);
    assert_eq!(runner.last_output().unwrap(), [1.9375]);
    runner.evaluate(&row(0.53125)).unwrap();
    runner.evaluate(&row(0.46875)).unwrap();
    assert_eq!(
        runner.state(),
        Some(TransitionState {
            region: 0,
            accepted_dwell: 1
        })
    );
    runner.reset();
    assert_eq!(runner.evaluate(&row(0.5)).unwrap().1, [2.0]);
    runner.evaluate(&row(0.5)).unwrap();
    assert_eq!(
        runner.evaluate(&row(0.5f64.next_up())).unwrap().1,
        [1.9999999999999996]
    );
    println!(
        "joint transitions: local {jump:?} rejected; joint {difference:?}; objective {objective:?}, stats {:?}; 8192 Rust/DSL/handwritten rows, {switches} switches",
        result.stats
    );
}
#[test]
fn joint_synthesis_finds_compatible_reflected_alternative() {
    run(None);
}
