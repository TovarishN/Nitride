"""Replay the historical generated CSharp4 choice-feedback experiment."""

import argparse
from collections import Counter, defaultdict
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(REPO / "scripts"))
from benchmark_recovery_speed import archive_revision, sha
from report_paths import report_path, write_report


REVISION = "536f73c62c82910421c9f2ac33c8d7f3a263f29f"
PROBES = {
    "members.cs": """class C {
    [return: A] public int Method(int x) { return x; }
    [field: A] int field = 1, second;
    System.Collections.Generic.List<int[]> data;
    int Property { get { return 0; } set {} }
    int this[int x] { get { return x; } }
    public static C operator +(C x, C y) { return x; }
    public static implicit operator int(C x) { return 0; }
    event System.Action E;
    event System.Action F { add {} remove {} }
    C() {}
    ~C() {}
}
""",
    "broken-members.cs": """class C {
    int missing = ;
    System.Collections.Generic.List<int[]> data
    int Property { get { return 0; } set {
    int this[int x] { get { return x; } }
}
""",
    "broken-attribute.cs": """class C {
    [return A] int first;
    [field: ] int second;
    [private: A] int third;
}
""",
    "broken-tail.cs": """class C {
    int /* comment */ f(
""",
}


def build(workspace, toolchain, offline):
    archive_revision(REVISION, workspace)
    subprocess.run(
        ["git", "apply", HERE / "experiment.patch", HERE / "audit-lock.patch"],
        cwd=workspace, check=True
    )
    audit = workspace / "scripts/compiler-audit"
    target = workspace / "target"
    args = ["cargo", f"+{toolchain}", "build", "--locked", "--target-dir", target]
    if offline:
        args.append("--offline")
    subprocess.run(args, cwd=audit, check=True)
    suffix = ".exe" if os.name == "nt" else ""
    return target / "debug" / f"nitride-compiler-audit{suffix}"


def observe(binary, mode, source, candidate):
    env = dict(os.environ, NITRIDE_PROFILE_CHOICE="1")
    env.pop("NITRIDE_MEMBER_TYPE_MEMO", None)
    if candidate:
        env["NITRIDE_MEMBER_TYPE_MEMO"] = "1"
    process = subprocess.run(
        [binary, mode, source], env=env, text=True, capture_output=True, check=True
    )
    result = json.loads(process.stdout)
    counters = Counter({key: result.get(key, 0) for key in ("work", "native_syntax_calls")})
    for line in process.stderr.splitlines():
        if line.startswith("choice,"):
            _, site, index, _, work, matched = line.split(",")
            outcome = "matched" if matched == "true" else "failed"
            counters[f"{site} {outcome} attempts"] += 1
            counters[f"{site} {outcome} work"] += int(work)
            if outcome == "failed":
                counters[f"{site} arm {index} failed work"] += int(work)
    return result, counters


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--toolchain", default="stable")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--report", default="choice-feedback.json")
    args = parser.parse_args()
    report_path(args.report)
    with TemporaryDirectory(prefix="nitride-choice-feedback-") as temp:
        workspace = Path(temp)
        binary = build(workspace, args.toolchain, args.offline)
        corpus = sorted((workspace / "languages/csharp4/corpus").rglob("*.cs"))
        if not corpus:
            raise RuntimeError("Missing CSharp4 corpus")
        probes = []
        for name, content in PROBES.items():
            path = workspace / name
            path.write_bytes(content.encode("utf-8"))
            probes.append(path)
        totals = defaultdict(Counter)
        for mode in ("strict", "recover"):
            for group, paths in (("corpus", corpus), ("probes", probes)):
                for path in paths:
                    baseline, before = observe(binary, mode, path, candidate=False)
                    guarded, after = observe(binary, mode, path, candidate=True)
                    for key in ("fingerprint", "error", "diagnostics", "nodes"):
                        if baseline.get(key) != guarded.get(key):
                            raise RuntimeError(f"{mode} {path.name}: changed {key}")
                    malformed = path.name.startswith("broken-")
                    if malformed and mode == "strict":
                        if "error" not in baseline:
                            raise RuntimeError(f"{mode} {path.name}: expected rejection")
                    else:
                        if ("fingerprint" not in baseline
                                or (baseline["diagnostics"] > 0) != malformed):
                            raise RuntimeError(f"{mode} {path.name}: unexpected diagnostics")
                    totals[f"{mode} {group} baseline"].update(before)
                    totals[f"{mode} {group} guarded"].update(after)
        pairs = 2 * (len(corpus) + len(probes))
        report = {"revision": REVISION, "profile": "generated CSharp4",
                  "toolchain": subprocess.check_output(
                      ["rustc", f"+{args.toolchain}", "-vV"], text=True).strip(),
                  "patch_sha256": sha(HERE / "experiment.patch"),
                  "lock_sha256": sha(workspace / "scripts/compiler-audit/Cargo.lock"),
                  "binary_sha256": sha(binary),
                  "inputs": {str(p.relative_to(workspace)): sha(p) for p in corpus + probes},
                  "pairs": pairs, "counters": totals}
        print(json.dumps(totals, indent=2, sort_keys=True))
        print(f"Matched {pairs} strict/recover pairs. {write_report(args.report, report)}")


if __name__ == "__main__":
    main()
