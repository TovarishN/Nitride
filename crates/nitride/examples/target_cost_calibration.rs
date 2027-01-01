//! Reproducible *proxy* calibration of scalar Rust intrinsic loop costs.
//! These timings include loop/black_box overhead and are not hardware
//! instruction latencies. Run on the intended target in release mode.
use nitride::{
    numeric::Intrinsic,
    semantic_optimizer::{IntrinsicCosts, TargetCosts},
};
use std::{hint::black_box, time::Instant};

const ROWS: usize = 256;
const REPEATS: usize = 4096;
const ROUNDS: usize = 7;

fn timing(rows: &[[f64; 2]], op: impl Fn(f64, f64) -> f64) -> u128 {
    let start = Instant::now();
    for _ in 0..REPEATS {
        for &[a, b] in rows {
            black_box(op(black_box(a), black_box(b)));
        }
    }
    start.elapsed().as_nanos()
}

fn run(rows: &[[f64; 2]], op: Intrinsic) -> u128 {
    // Match outside the timed loop so every intrinsic can inline.
    match op {
        Intrinsic::Identity => timing(rows, |a, b| Intrinsic::Identity.apply(a, b)),
        Intrinsic::Neg => timing(rows, |a, b| Intrinsic::Neg.apply(a, b)),
        Intrinsic::Add => timing(rows, |a, b| Intrinsic::Add.apply(a, b)),
        Intrinsic::Sub => timing(rows, |a, b| Intrinsic::Sub.apply(a, b)),
        Intrinsic::Mul => timing(rows, |a, b| Intrinsic::Mul.apply(a, b)),
        Intrinsic::Div => timing(rows, |a, b| Intrinsic::Div.apply(a, b)),
        Intrinsic::Min => timing(rows, |a, b| Intrinsic::Min.apply(a, b)),
        Intrinsic::Max => timing(rows, |a, b| Intrinsic::Max.apply(a, b)),
    }
}

fn main() {
    let rows: Vec<_> = (0..ROWS)
        .map(|i| {
            let a = (i as f64 - 127.0) / 32.0;
            let b = ((i * 13 % ROWS) + 1) as f64 / 32.0;
            [a, if i % 2 == 0 { b } else { -b }]
        })
        .collect();
    let ops = [
        Intrinsic::Identity,
        Intrinsic::Neg,
        Intrinsic::Add,
        Intrinsic::Sub,
        Intrinsic::Mul,
        Intrinsic::Div,
        Intrinsic::Min,
        Intrinsic::Max,
    ];
    // One warmup per intrinsic. Rotate measurement order each round.
    for op in ops {
        black_box(run(&rows, op));
    }
    let mut measurements = [[0u128; 8]; ROUNDS];
    for (round, timings) in measurements.iter_mut().enumerate() {
        for offset in 0..ops.len() {
            let index = (round + offset) % ops.len();
            timings[index] = run(&rows, ops[index]);
        }
    }
    let calls = (ROWS * REPEATS) as u128;
    println!(
        "arch={} os={} debug={} calls_per_round={calls} rounds={ROUNDS}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        cfg!(debug_assertions)
    );
    println!("intrinsic,min_ps_per_call,median_ps_per_call,max_ps_per_call");
    let mut costs = [0u32; 8];
    for (i, cost) in costs.iter_mut().enumerate() {
        let mut values = measurements.map(|round| round[i]);
        values.sort_unstable();
        let ps = |nanos: u128| (nanos * 1000 + calls / 2) / calls;
        let median = ps(values[ROUNDS / 2]);
        println!(
            "{:?},{},{median},{}",
            ops[i],
            ps(values[0]),
            ps(values[ROUNDS - 1])
        );
        *cost = u32::try_from(median.max(1)).expect("proxy cost exceeds u32");
    }
    let profile = TargetCosts {
        intrinsics: IntrinsicCosts {
            identity: costs[0],
            neg: costs[1],
            add: costs[2],
            sub: costs[3],
            mul: costs[4],
            div: costs[5],
            min: costs[6],
            max: costs[7],
        },
        ..TargetCosts::default()
    };
    println!(
        "Candidate profile (raw observed loop cost; other costs deliberately uncalibrated): {profile:?}"
    );
}
