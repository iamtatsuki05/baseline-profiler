"""Rebuild the clock-only controls on x86-64 Linux. Write raw observations to stdout."""

import csv
import os
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

BASE = Path(__file__).resolve().parent
CASES = ("plain", "trampoline", "osclock", "rdtsc", "rdtscp", "ordered")


def build(work):
    source = work / "src/main.rs"
    source.parent.mkdir()
    shutil.copyfile(BASE.parent / "workload.rs", source)
    flags = [
        "-Cpasses=sancov-module",
        "-Cllvm-args=-sanitizer-coverage-level=1",
        "-Cllvm-args=-sanitizer-coverage-trace-pc-entry-exit",
        "-Cdebuginfo=1",
        "-Cstrip=none",
    ]
    for case in CASES:
        cmd = [
            "rustc",
            "--crate-name",
            "continuous",
            "--edition=2024",
            "src/main.rs",
            "--crate-type=bin",
            "-Copt-level=3",
            "-Cembed-bitcode=no",
            "-Cstrip=debuginfo",
            "-o",
            case,
        ]
        if case != "plain":
            subprocess.run(
                [
                    "rustc",
                    "--edition=2024",
                    "--crate-type=lib",
                    "--emit=obj",
                    "-Cpanic=abort",
                    "-Copt-level=3",
                    "--cfg",
                    f'control="{case}"',
                    BASE / "control.rs",
                    "-o",
                    "probe.o",
                ],
                check=True,
                cwd=work,
            )
            cmd.extend(
                ["--target", "x86_64-unknown-linux-gnu", *flags, "-Clink-arg=probe.o"]
            )
        subprocess.run(cmd, check=True, cwd=work)


def measure(work, writer):
    mask = os.sched_getaffinity(0)
    if len(mask) < 2:
        raise RuntimeError("need at least two available logical CPUs")
    try:
        for cpu in sorted(mask)[:2]:
            os.sched_setaffinity(0, {cpu})
            for i in range(-1, 18):
                shift = i % len(CASES)
                order = CASES[shift:] + CASES[:shift]
                for case in reversed(order) if (i // len(CASES)) % 2 else order:
                    raw = subprocess.check_output([work / case, "1000000"], timeout=30)
                    value, elapsed = map(int, raw.split())
                    if value != 128032512000085 or elapsed <= 0:
                        raise ValueError("loop output mismatch")
                    if i >= 0:
                        writer.writerow([cpu, i, case, elapsed])
    finally:
        os.sched_setaffinity(0, mask)


if __name__ == "__main__":
    if sys.platform != "linux" or platform.machine() != "x86_64":
        raise SystemExit("requires x86-64 Linux")
    features = [
        set(s.split(":", 1)[1].split())
        for s in Path("/proc/cpuinfo").read_text().splitlines()
        if s.startswith("flags")
    ]
    if not features or not all({"tsc", "rdtscp"} <= flags for flags in features):
        raise SystemExit("requires TSC and RDTSCP on all participating CPUs")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        build(root)
        output = csv.writer(sys.stdout, lineterminator="\n")
        output.writerow(["cpu", "round", "build", "body_ns"])
        measure(root, output)
