"""Run full Rust instrumentation, including startup and ongoing clock calibration."""

import argparse
import csv
import json
import os
import re
import shutil
import subprocess
import time
from pathlib import Path

CASES = ("plain", "monotonic", "writer", "reader", "writer10", "reader10")


def validate(path, mode, expected):
    report = json.loads(path.read_bytes())
    if report["status"] != "completed":
        raise ValueError(f"incomplete process {path}")
    method = (
        f"rdtscp-{mode.removesuffix('10')}"
        if mode not in ("monotonic", "plain", "revised")
        else None
    )
    if report["args"].get("study_clock") != method:
        raise ValueError(f"unexpected clock {path}")
    summary = report["profile"]["summary"]
    if summary["lost_transitions"] or summary["incomplete_calls"]:
        raise ValueError(f"lost or unpaired events {path}")
    fns = summary["functions"]
    if sum(f["recorded_count"] for f in fns) != summary["total_calls"] or any(
        f["self_ns"] > f["inclusive_ns"] for f in fns
    ):
        raise ValueError(f"incorrect totals {path}")
    for name, count in expected.items():
        if sum(f["recorded_count"] for f in fns if f["name"] == name) != count:
            raise ValueError(f"missing calls to {name}")
    if any(
        not e["complete"]
        or e["start_ns"] + e["duration_ns"] > report["profile"]["duration_ns"]
        for e in report["profile"]["events"]
    ):
        raise ValueError(f"invalid interval {path}")
    main = next(x for x in report["profile"]["events"] if x["name"] == "main")
    return summary["total_calls"], report["metrics"]["native_queue_wait_ns"], main


def run(args):
    root = args.work.resolve()
    root.mkdir(mode=0o700, parents=True, exist_ok=False)
    src = Path(__file__).resolve().parents[3]
    bins = {
        "plain": None,
        "monotonic": args.current.resolve(),
        "writer": args.writer.resolve(),
        "reader": args.reader.resolve(),
    }
    fields = [
        "fixture",
        "round",
        "mode",
        "body_ns",
        "wall_ns",
        "calls",
        "queue_wait_ns",
        "init_ns",
        "cpus",
        "refreshes",
        "calibration_cpu_ns",
        "refresh_cpu_ns",
        "changes",
        "negative_corrections",
        "largest_correction_ns",
        "in_main",
    ]
    with (root / "cost.csv").open("x") as file:
        writer = csv.DictWriter(file, fieldnames=fields, lineterminator="\n")
        writer.writeheader()
        fixtures = [
            (
                "loop",
                "continuous",
                src / "workload.rs",
                128032512000085,
                {
                    "continuous::work": 1_000_000,
                    "continuous::halfway": 1,
                    "continuous::finalize": 1,
                },
            ),
            (
                "dense",
                "density",
                src / "transport/density.rs",
                1499999500000,
                {"density::leaf": 1_000_000},
            ),
        ]
        if args.sweep:
            fixtures = []
            for count in [256, 512, 1024, 2048, 4096]:
                n = 1_000_000
                expected_sum = (n * count * (n + count - 2) // 2) ^ 0x55
                source = root / f"work-{count}.rs"
                original = (src / "workload.rs").read_text()
                if original.count("i + 256") != 1:
                    raise ValueError("workload changed")
                source.write_text(original.replace("i + 256", f"i + {count}"))
                fixtures.append(
                    (
                        str(count),
                        "continuous",
                        source,
                        expected_sum,
                        {
                            "continuous::work": n,
                            "continuous::halfway": 1,
                            "continuous::finalize": 1,
                        },
                    )
                )
        cases = ("plain", "monotonic", "revised", "reader10") if args.sweep else CASES
        if args.packed or args.common:
            method = "packed" if args.packed else "common"
            cases = ("plain", "monotonic", "reader10", method + "10")
            bins[method] = (args.packed or args.common).resolve()
        if args.sweep:
            if not args.revised:
                raise ValueError("pass --revised for the additional comparison")
            bins["revised"] = args.revised.resolve()
        for case, crate, source, result, expected in fixtures:
            work = root / case
            (work / "src").mkdir(parents=True)
            shutil.copyfile(source, work / "src/main.rs")
            (work / "Cargo.toml").write_text(
                f'[package]\nname="{crate}"\nversion="0.1.0"\nedition="2024"\n'
            )
            subprocess.run(
                ["cargo", "generate-lockfile", "--offline"], cwd=work, check=True
            )
            for i in range(-1, args.rounds):
                shift = i % len(cases)
                order = cases[shift:] + cases[:shift]
                for mode in reversed(order) if (i // len(cases)) % 2 else order:
                    path = work / f"{i}-{mode}.json"
                    kind = mode.removesuffix("10")
                    cli = bins[kind]
                    cmd = (
                        ["cargo"]
                        if cli is None
                        else [cli, "cargo", "--no-system", "--output", path]
                    )
                    cmd += [
                        "run",
                        "--release",
                        "--locked",
                        "--offline",
                        "--",
                        "1000000",
                    ]
                    env = dict(os.environ, CARGO_TARGET_DIR=str(work / "target" / mode))
                    if kind in ("reader", "writer", "packed", "common"):
                        env["PROF_STUDY_INIT_MS"] = (
                            "10" if mode.endswith("10") else "200"
                        )
                    start = time.monotonic_ns()
                    proc = subprocess.run(
                        cmd,
                        check=False,
                        cwd=work,
                        env=env,
                        capture_output=True,
                        timeout=120,
                    )
                    wall = time.monotonic_ns() - start
                    log = proc.stderr.decode()
                    if proc.returncode or (i >= 0 and "Compiling " in log):
                        raise RuntimeError(f"{case} {mode} {i}: {log[-700:]}")
                    value, body = map(int, proc.stdout.split())
                    if value != result:
                        raise ValueError("workload output changed")
                    row = {
                        "fixture": case,
                        "round": i,
                        "mode": mode,
                        "body_ns": body,
                        "wall_ns": wall,
                    }
                    if cli:
                        row["calls"], row["queue_wait_ns"], main = validate(
                            path, mode, expected
                        )
                        if i != 0:
                            path.unlink()
                    if kind in ("reader", "writer", "packed", "common"):
                        for key in fields[7:-1]:
                            row[key] = int(re.search(rf"\b{key}=([0-9]+)", log)[1])
                        origin = int(re.search(r"study origin=(\d+)", log)[1])
                        commits = re.findall(r"study publish (\d+) (\d+)", log)
                        if len(commits) != row["refreshes"]:
                            raise ValueError("incomplete sampler log")
                        begin = origin + main["start_ns"]
                        end = begin + main["duration_ns"]
                        row["in_main"] = sum(
                            begin < int(start) <= int(finish) < end
                            for start, finish in commits
                        )
                        if row["in_main"] == 0:
                            raise ValueError("no in-run updates")
                    if i >= 0:
                        writer.writerow(row)
                        file.flush()
            print(case, args.rounds, "rounds verified", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("current", "writer", "reader", "work"):
        parser.add_argument("--" + flag, type=Path, required=True)
    followup = parser.add_mutually_exclusive_group()
    followup.add_argument(
        "--packed", type=Path, help="compare tagged and compact transfers"
    )
    followup.add_argument("--common", type=Path, help="use a single fit at collection")
    followup.add_argument(
        "--sweep",
        action="store_true",
        help="vary work per call while keeping one million calls",
    )
    parser.add_argument("--revised", type=Path)
    parser.add_argument("--rounds", type=int, default=24)
    opts = parser.parse_args()
    if opts.rounds < 1:
        parser.error("positive rounds required")
    run(opts)
