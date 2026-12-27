"""Time the original loop with only the specified hook operations."""

import argparse
import csv
import platform
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def build(work, name, host, aligned):
    flags = ["rustc", "--edition=2024", "-Copt-level=3"]
    cmd = [*flags, "--crate-name=continuous", HERE.parent / "workload.rs", "-o", name]
    if name != "plain":
        subprocess.run(
            [
                *flags,
                "--crate-type=lib",
                "--emit=obj",
                "-Cpanic=abort",
                "--cfg",
                f'cost="{name}"',
                HERE / "hook_cost.rs",
                "-o",
                "probe.o",
            ],
            cwd=work,
            check=True,
        )
        cmd += [
            "--target",
            host,
            "-Cpasses=sancov-module",
            "-Cllvm-args=-sanitizer-coverage-level=1",
            "-Cllvm-args=-sanitizer-coverage-trace-pc-entry-exit",
            "-Cdebuginfo=1",
            "-Cstrip=none",
            "-Clink-arg=probe.o",
        ]
    if aligned:
        cmd.append("-Cllvm-args=--align-all-functions=5")
    subprocess.run(cmd, cwd=work, check=True)


def loop_offset(program):
    assembly = subprocess.check_output(
        ["objdump", "-d", "--demangle", program], text=True
    )
    body = assembly.split("<continuous::work>:\n", 1)[1].split("\n\n", 1)[0]
    jumps = re.findall(r"\bjne\s+([0-9a-f]+)\s+<continuous::work\+", body)
    if len(jumps) != 1:
        raise ValueError("cannot identify benchmark loop")
    return int(jumps[0], 16) % 32


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--align",
        action="store_true",
        help="force 32-byte function alignment in each application build (Linux x86-64 only)",
    )
    args = parser.parse_args()
    cases = ["plain", "entry", "identity", "stamp", "both"]
    host = (platform.system(), platform.machine())
    if host == ("Linux", "x86_64"):
        target = "x86_64-unknown-linux-gnu"
        flags = [
            set(line.split())
            for line in Path("/proc/cpuinfo").read_text().splitlines()
            if line.startswith("flags")
        ]
        if not flags or not all("rdtscp" in f for f in flags):
            raise SystemExit("the ordered control requires RDTSCP")
        cases.append("ordered")
    elif host == ("Darwin", "arm64"):
        if args.align:
            parser.error("--align requires Linux x86-64")
        target = "aarch64-apple-darwin"
    else:
        raise SystemExit("requires Linux x86-64 GNU or Apple Silicon")
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        offsets = {}
        for name in cases:
            build(work, name, target, args.align)
            offsets[name] = loop_offset(work / name) if host[0] == "Linux" else ""
            if args.align and offsets[name] != 0:
                raise ValueError(f"hot loop not aligned in {name}")
        writer = csv.writer(sys.stdout, lineterminator="\n")
        writer.writerow(["round", "mode", "body_ns", "loop_mod32"])
        for i in range(-1, len(cases) * 4):
            index = i % len(cases)
            order = cases[index:] + cases[:index]
            if (i // len(cases)) % 2:
                order.reverse()
            for name in order:
                answer, body = map(
                    int,
                    subprocess.check_output(
                        [work / name, "1000000"], timeout=60
                    ).split(),
                )
                if answer != 128032512000085 or body <= 0:
                    raise ValueError("invalid loop output")
                if i >= 0:
                    writer.writerow([i, name, body, offsets[name]])


if __name__ == "__main__":
    main()
