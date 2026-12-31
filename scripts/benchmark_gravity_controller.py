#!/usr/bin/env python3
"""Build and run the dependency-free Gravity controller benchmark locally."""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def run(command, cwd, env=None):
    completed = subprocess.run(command, cwd=cwd, env=env, check=True,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    print(completed.stdout, end="")
    return completed.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk-version", required=True, help="installed .NET SDK, e.g. 8.0.410")
    args = parser.parse_args()
    output = ROOT / "target" / "gravity-controller-benchmark"
    output.mkdir(parents=True, exist_ok=True)
    for name in ("Program.cs", "ControllerBenchmark.csproj"):
        shutil.copyfile(ROOT / "examples/gravity-controller/csharp" / name, output / name)
    (output / "global.json").write_text(json.dumps(
        {"sdk": {"version": args.sdk_version, "rollForward": "disable"}}))
    (output / "NuGet.Config").write_text(
        "<configuration><packageSources><clear /></packageSources></configuration>\n")
    env = dict(os.environ, DOTNET_CLI_HOME=str(output / "dotnet-home"),
               NUGET_PACKAGES=str(output / "packages"), DOTNET_SKIP_FIRST_TIME_EXPERIENCE="1",
               DOTNET_CLI_TELEMETRY_OPTOUT="1", MSBUILDDISABLENODEREUSE="1")
    rust = run(["cargo", "run", "--offline", "--release", "--locked", "-p",
                "nitride-gravity-controller", "--", str(output)], ROOT)
    build = run(["dotnet", "build", "ControllerBenchmark.csproj", "-c", "Release",
                 "--disable-build-servers", "--configfile", "NuGet.Config", "-p:NuGetAudit=false",
                 "-p:GeneratedPlan=" + str(output / "NitrideNumericPlan.cs")], output, env)
    csharp = run(["dotnet", "bin/Release/net8.0/ControllerBenchmark.dll"], output, env)
    (output / "rust.log").write_text(rust)
    (output / "csharp.log").write_text(build + csharp)
    records = []
    for line in (rust + csharp).splitlines():
        match = re.fullmatch(r"(rust|csharp (?:generated|direct|handwritten)) steps=(\d+) checksum=([.\d-]+) elapsed_ns=(\d+) allocations(?:_bytes)?=(\d+)", line)
        if match:
            name, steps, checksum, elapsed, allocated = match.groups()
            records.append(dict(name=name, steps=int(steps), checksum=float(checksum),
                                elapsed_ns=int(elapsed), allocated=int(allocated)))
    if len(records) != 10 or len({r["checksum"] for r in records}) != 1 or any(
            r["steps"] != 1_000_000 or r["allocated"] != 0 for r in records):
        raise RuntimeError("benchmark record count, allocation or checksum mismatch")
    report = {"platform": platform.platform(), "architecture": platform.machine(),
              "rustc": run(["rustc", "--version"], ROOT).strip(),
              "dotnet_sdk": args.sdk_version, "samples": records}
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")

if __name__ == "__main__":
    main()
