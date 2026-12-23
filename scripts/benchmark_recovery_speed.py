"""Measure generated Engine parser recovery with one or two Git revisions."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tarfile
import tempfile

from report_paths import ROOT, report_path, write_report
from workloads import damaged, generated


SIZES = {"64k": 64 << 10, "256k": 256 << 10, "1m": 1 << 20, "4m": 4 << 20}
PATTERNS = ("valid", "one", "junk", "dense")
AUDIT = Path("scripts/compiler-audit")
SIGNATURE = ("source_bytes", "fingerprint", "nodes", "diagnostics", "fallbacks")


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def command(*args, **kwargs):
    return subprocess.check_output(args, cwd=ROOT, text=True, **kwargs).strip()


def assess_work(baseline, candidate):
    low, high = min(baseline), max(baseline)
    first, last = min(candidate), max(candidate)
    if low == high:
        return {"policy": "exact", "passed": first == last == low,
                "allowed_range": [low, high]}
    # Cache eviction already varies between fresh baseline processes. Require
    # overlapping ranges and at most one observed spread beyond either end.
    spread = high - low
    allowed = [max(0, low - spread), high + spread]
    return {"policy": "bounded baseline variation",
            "passed": first <= high and last >= low and allowed[0] <= first and last <= allowed[1],
            "allowed_range": allowed}


def archive_revision(revision, destination):
    paths = ["Cargo.toml", "Cargo.lock", "crates", "examples", "languages", str(AUDIT)]
    with subprocess.Popen(["git", "archive", revision, *paths], cwd=ROOT,
                          stdout=subprocess.PIPE) as archive:
        with tarfile.open(fileobj=archive.stdout, mode="r|") as files:
            files.extractall(destination, filter="data")
        if archive.wait():
            raise RuntimeError(f"Unable to archive {revision}")


def build(revision, target, toolchain, folder, offline):
    target_dir = folder / "target"
    log = folder / "build.log"
    env = {key: value for key, value in os.environ.items()
           if not key.startswith(("CARGO_PROFILE_", "CARGO_TARGET_", "CARGO_BUILD_"))
           and key not in {"RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTFLAGS"}}
    # Explicitly override Cargo configuration and inherited flags.
    env["CARGO_ENCODED_RUSTFLAGS"] = ""
    with tempfile.TemporaryDirectory(prefix="nitride-recovery-source-") as source:
        archive_revision(revision, source)
        manifest = Path(source) / AUDIT / "Cargo.toml"
        args = ["cargo", f"+{toolchain}", "build", "--locked", "--release",
                "--no-default-features", "--target", target, "--target-dir", str(target_dir),
                "--manifest-path", str(manifest)]
        if offline:
            args.append("--offline")
        with log.open("wb") as stream:
            result = subprocess.run(args, cwd=source, env=env, stdout=stream, stderr=subprocess.STDOUT)
        if result.returncode:
            raise RuntimeError(f"Build failed for {revision}; see {log}")
    release = target_dir / target / "release"
    suffix = ".exe" if "windows" in target else ""
    binary = release / f"nitride-compiler-audit{suffix}"
    fingerprints = [
        *(release / ".fingerprint").glob("nitride-core-*/lib-nitride_core.json"),
        *(release / "build" / "nitride-core").glob("*/fingerprint/lib-nitride_core.json"),
    ]
    if len(fingerprints) != 1:
        raise RuntimeError(f"Expected one target core fingerprint under {release}; found {fingerprints}")
    fingerprint = fingerprints[0]
    info = json.loads(fingerprint.read_text(encoding="utf-8"))
    features = json.loads(info["features"])
    if info["rustflags"] or features:
        raise RuntimeError(f"Expected portable core build; see {fingerprint}")
    return {
        "revision": revision,
        "tree": command("git", "rev-parse", f"{revision}^{{tree}}"),
        "command": args,
        "file": str(binary.relative_to(ROOT)),
        "build_log": str(log.relative_to(ROOT)),
        "sha256": sha(binary),
        "bytes": binary.stat().st_size,
        "core_fingerprint_file": str(fingerprint.relative_to(ROOT)),
        "core_rustflags": info["rustflags"],
        "core_features": features,
    }


def fixtures(folder, sizes, patterns):
    for size in sizes:
        source = generated(SIZES[size])
        for pattern in patterns:
            text = source if pattern == "valid" else damaged(source, pattern)
            path = folder / f"{size}-{pattern}.engine"
            path.write_bytes(text.encode("utf-8"))
            yield path, "strict" if pattern == "valid" else "recover"


def observe(binary, mode, path):
    return json.loads(command(str(ROOT / binary["file"]), mode, str(path)))


def measure(variants, path, mode, rounds):
    row = {
        "id": path.stem, "mode": mode, "file": str(path.relative_to(ROOT)),
        "bytes": path.stat().st_size, "sha256": sha(path),
        "warmups": {}, "samples": {name: [] for name in variants},
        "mismatches": [],
    }
    expected = None
    names = list(variants)
    for round_id in range(-1, rounds):
        for name in (names if round_id % 2 else reversed(names)):
            sample = observe(variants[name], mode, path)
            signature = {key: sample[key] for key in SIGNATURE}
            if expected is None:
                expected = signature
            if (signature != expected or signature["source_bytes"] != row["bytes"]
                    or not signature["nodes"]
                    or (signature["diagnostics"] > 0) != (mode == "recover")):
                row["mismatches"].append({"variant": name, "round": round_id,
                                          "expected": expected, "actual": signature})
            if round_id < 0:
                row["warmups"][name] = sample
            else:
                row["samples"][name].append(sample)
    row["signature"] = expected
    row["median_ns"] = {name: statistics.median(s["elapsed_ns"] for s in samples)
                        for name, samples in row["samples"].items()}
    work = {name: [s["work"] for s in samples] for name, samples in row["samples"].items()}
    row["work_range"] = {name: [min(values), max(values)] for name, values in work.items()}
    if "candidate" in work:
        row["work_assessment"] = assess_work(work["baseline"], work["candidate"])
        if not row["work_assessment"]["passed"]:
            row["mismatches"].append({"work_range": row["work_range"],
                                      "assessment": row["work_assessment"]})
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rounds", type=int, default=7)
    parser.add_argument("--report", default="recovery-speed.json",
                        help="JSON basename under target/reports/")
    parser.add_argument("--sizes", choices=SIZES, nargs="+", default=["64k", "256k", "1m"])
    parser.add_argument("--patterns", choices=PATTERNS, nargs="+", default=list(PATTERNS))
    parser.add_argument("--baseline-revision", default="HEAD")
    parser.add_argument("--candidate-revision", help="second revision for an alternating comparison")
    parser.add_argument("--toolchain", default="stable", help="installed rustup toolchain")
    parser.add_argument("--offline", action="store_true", help="build from cached Cargo dependencies")
    args = parser.parse_args()
    if args.rounds < 3:
        parser.error("--rounds must be at least 3")
    if len(set(args.sizes)) != len(args.sizes) or len(set(args.patterns)) != len(args.patterns):
        parser.error("sizes and patterns must not repeat")
    report_path(args.report)
    toolchain = command("rustc", f"+{args.toolchain}", "-vV")
    target = next(line.removeprefix("host: ") for line in toolchain.splitlines()
                  if line.startswith("host: "))
    revisions = {"baseline": args.baseline_revision}
    if args.candidate_revision:
        revisions["candidate"] = args.candidate_revision
    revisions = {name: command("git", "rev-parse", "--verify", "--end-of-options", f"{ref}^{{commit}}")
                 for name, ref in revisions.items()}
    for revision in set(revisions.values()):
        try:
            subprocess.run(["git", "cat-file", "-e", f"{revision}:crates/nitride-engine-fixture"],
                           cwd=ROOT, check=True, capture_output=True)
        except subprocess.CalledProcessError:
            parser.error(f"{revision} has no Engine fixture; use a revision after C# moved to CSNitride")
    work_dir = ROOT / "target" / "recovery-audit"
    work_dir.mkdir(parents=True, exist_ok=True)
    folder = Path(tempfile.mkdtemp(prefix="run-", dir=work_dir))
    variants = {}
    for name, revision in revisions.items():
        print(f"Building {name} {revision[:12]}", flush=True)
        variant_dir = folder / name
        variant_dir.mkdir()
        variants[name] = build(revision, target, args.toolchain, variant_dir, args.offline)
    cpu = platform.processor()
    if platform.system() == "Darwin":
        try:
            cpu = command("sysctl", "-n", "machdep.cpu.brand_string", stderr=subprocess.DEVNULL)
        except (OSError, subprocess.SubprocessError):
            pass
    report = {
        "started_at": datetime.now(timezone.utc).isoformat(),
        "profile": "generated Engine", "host": platform.platform(), "cpu": cpu or platform.machine(),
        "target": target,
        "rustc": toolchain, "cargo": command("cargo", f"+{args.toolchain}", "-V"),
        "sources": {name: sha(ROOT / name) for name in (
            "scripts/benchmark_recovery_speed.py", "scripts/workloads.py")},
        "variants": variants, "rounds": args.rounds, "sizes": args.sizes, "patterns": args.patterns,
        "method": "Portable release with full LTO, no PGO or optional scanners. One checked fresh "
                  "process warmup per case/variant, followed by fresh process samples with alternating "
                  "variant order. The snapshot timer excludes I/O, export, fingerprinting and process launch.",
        "cases": [], "complete": False,
    }
    inputs = folder / "inputs"
    inputs.mkdir()
    for path, mode in fixtures(inputs, args.sizes, args.patterns):
        row = measure(variants, path, mode, args.rounds)
        report["cases"].append(row)
        write_report(args.report, report)
        print(row["id"], row["median_ns"], row["work_range"], flush=True)
    failures = sum(len(row["mismatches"]) for row in report["cases"])
    report["complete"] = True
    report["mismatch_count"] = failures
    report["finished_at"] = datetime.now(timezone.utc).isoformat()
    print(write_report(args.report, report), flush=True)
    return bool(failures)


if __name__ == "__main__":
    raise SystemExit(main())
