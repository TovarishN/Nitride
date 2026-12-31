//! Measure native grouped analysis phases separately from LSP transport.
use nitride_lsp::{analysis, registry::Registry};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    assert!(
        args.len() >= 2,
        "usage: program_benchmark WORKSPACE MEMBER..."
    );
    let paths: Vec<_> = args[1..]
        .iter()
        .map(|p| p.canonicalize().unwrap())
        .collect();
    let mut buffers: HashMap<_, _> = paths
        .iter()
        .map(|p| (p.clone(), std::fs::read_to_string(p).unwrap()))
        .collect();
    let mut registry = Registry::default();
    registry.reload(&args[..1], &|_| None);
    let at = buffers[&paths[0]].find("= 1;").unwrap() + 2;
    let mut rows = vec![];
    for edit in 0..6 {
        buffers
            .get_mut(&paths[0])
            .unwrap()
            .replace_range(at..at + 1, if edit % 2 == 0 { "2" } else { "1" });
        let read = |p: &Path| buffers.get(p).cloned();
        let mut fresh_registry = Registry::default();
        fresh_registry.reload(&args[..1], &|_| None);
        let mut samples = vec![];
        for path in &paths {
            let start = Instant::now();
            let next = analysis::analyze(&registry, path, &buffers[path], &read).unwrap();
            let elapsed = start.elapsed().as_nanos();
            // The new registry has a different loaded language and no previous
            // revision. For each file check diagnostics against that oracle.
            let expected = analysis::analyze(&fresh_registry, path, &buffers[path], &read).unwrap();
            assert_eq!(next.problems, expected.problems);
            assert_eq!(next.index.references, expected.index.references);
            let t = next.timings;
            samples.push(json!({"elapsed_ns":elapsed,"parse_ns":t.parse_ns,"materialize_ns":t.materialize_ns,
                "semantic_ns":t.semantic_ns,"editor_ns":t.editor_ns,"index_ns":t.index_ns,"hints_ns":t.hints_ns,
                "group_reused":t.group_reused,"diagnostics":next.problems.len()}));
        }
        if edit != 0 {
            rows.push(samples);
        }
    }
    println!("{}", json!({"samples":rows}));
}
