"""Interleaved release builds for boundary instrumentation experiments."""

import argparse
import csv
import json
import os
import subprocess
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
N = 1 << 20
CASES = ("loop", "leaf", "1", "4", "8", "16", "64")


def scenario(case):
    if case == "loop":
        return (
            "continuous",
            HERE.parent / "workload.rs",
            "1000000",
            128032512000085,
            {"work": 1000000, "halfway": 1, "finalize": 1},
        )
    if case == "leaf":
        return (
            "density",
            HERE.parent / "transport/density.rs",
            "1000000",
            1499999500000,
            {"leaf": 1000000},
        )
    return (
        "workers",
        HERE / "workers.rs",
        case,
        N * (3 * N - 1) // 2,
        {"leaf": N, "worker": int(case)},
    )


def verify(path, crate, counts, system):
    run = json.loads(path.read_bytes())
    profile = run["profile"]
    totals = profile["summary"]
    if (
        run["status"] != "completed"
        or profile["collector"] != "rust-llvm"
        or totals["lost_transitions"]
        or totals["incomplete_calls"]
    ):
        raise ValueError("lost or incomplete recording")
    series = profile["series"]
    if bool(series) != system or any(not s["points"] for s in series):
        raise ValueError("unexpected monitor state")
    first = [s["points"][0][0] for s in series]
    if any(not 0 <= t <= profile["duration_ns"] for t in first):
        raise ValueError("invalid monitor time")
    fns = totals["functions"]
    if sum(f["recorded_count"] for f in fns) != totals["total_calls"]:
        raise ValueError("function counts do not reconcile")
    for name, count in counts.items():
        frames = [f for f in fns if f["name"] == f"{crate}::{name}"]
        if sum(f["recorded_count"] for f in frames) != count:
            raise ValueError(f"bad count for {name}")
        if not frames or any(
            f["line"] < 1 or f["file"] != "src/main.rs" for f in frames
        ):
            raise ValueError(f"missing source for {name}")
    if any(not 0 <= f["self_ns"] <= f["inclusive_ns"] for f in fns):
        raise ValueError("invalid totals")
    if crate == "workers" and totals["threads"] < counts["worker"] + 1:
        raise ValueError("missing worker threads")
    events = profile["events"]
    by_id = {x["id"]: x for x in events}
    if len(events) != len(by_id) or not events:
        raise ValueError("empty timeline or duplicate IDs")
    for event in events:
        start = event["start_ns"]
        end = start + event["duration_ns"]
        if not event["complete"] or not 0 <= start <= end <= profile["duration_ns"]:
            raise ValueError("invalid interval")
        if event["parent"] is not None:
            parent = by_id.get(event["parent"])
            if (
                parent is None
                or parent["thread"] != event["thread"]
                or parent["id"] >= event["id"]
                or start < parent["start_ns"]
                or end > parent["start_ns"] + parent["duration_ns"]
            ):
                raise ValueError("invalid parent interval")
    return [
        totals[k]
        for k in ["total_calls", "threads", "lost_transitions", "incomplete_calls"]
    ] + [
        run["metrics"]["native_queue_wait_ns"],
        len(events),
        len(series),
        min(first, default=""),
        max(first, default=""),
    ]


def measure(args):
    versions = {"plain": None, "baseline": args.baseline.resolve()}
    for opt in args.candidate:
        key, path = opt.split("=", 1)
        if not key.isidentifier() or key in versions:
            raise ValueError(f"invalid or duplicate name {key}")
        versions[key] = Path(path).resolve()
    root = args.work.resolve()
    root.mkdir(mode=0o700, parents=True, exist_ok=False)
    # Do not let an interrupted pass look like a shorter completed experiment.
    pending = root / "times.partial"
    with pending.open("x", newline="") as out:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(
            [
                "case",
                "round",
                "mode",
                "system",
                "body_ns",
                "command_ns",
                "calls",
                "threads",
                "lost",
                "incomplete",
                "wait_ns",
                "visible",
                "series",
                "first_ns",
                "last_first_ns",
            ]
        )
        for case in args.cases:
            crate, source, arg, expected, counts = scenario(case)
            work = root / case
            (work / "src").mkdir(parents=True)
            (work / "src/main.rs").write_bytes(source.read_bytes())
            (work / "Cargo.toml").write_text(
                f'[package]\nname="{crate}"\nversion="0.1.0"\nedition="2024"\n'
            )
            subprocess.run(
                ["cargo", "generate-lockfile", "--offline"], cwd=work, check=True
            )
            for i in range(-1, args.rounds):
                order = list(versions)
                k = i % len(order)
                order = order[k:] + order[:k]
                if (i // len(order)) % 2:
                    order.reverse()
                for name in order:
                    exe = versions[name]
                    report = work / (name + ".json")
                    command = (
                        ["cargo"] if not exe else [exe, "cargo", "--output", report]
                    )
                    if exe and not args.system:
                        command.append("--no-system")
                    command += ["run", "--release", "--offline", "--locked", "--", arg]
                    env = dict(os.environ, CARGO_TARGET_DIR=str(work / "target" / name))
                    start = time.monotonic_ns()
                    p = subprocess.run(
                        command,
                        check=False,
                        capture_output=True,
                        env=env,
                        cwd=work,
                        timeout=120,
                    )
                    elapsed = time.monotonic_ns() - start
                    if p.returncode or (i >= 0 and b"Compiling " in p.stderr):
                        raise RuntimeError(f"{case}/{i}/{name}: {p.stderr[-750:]!r}")
                    value, body = map(int, p.stdout.split())
                    if value != expected or body <= 0:
                        raise ValueError("workload result changed")
                    info = [""] * 9
                    if exe:
                        info = verify(report, crate, counts, args.system)
                        report.unlink()
                    if i >= 0:
                        writer.writerow(
                            [case, i, name, int(args.system), body, elapsed, *info]
                        )
                out.flush()
            print(case, args.rounds, "rounds verified", flush=True)
    pending.rename(root / "times.csv")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument(
        "--candidate", action="append", required=True, metavar="NAME=PATH"
    )
    parser.add_argument("--cases", choices=CASES, nargs="+", default=CASES)
    parser.add_argument("--rounds", type=int, default=24)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--system", action="store_true")
    opts = parser.parse_args()
    if opts.rounds < 1 or len(set(opts.cases)) != len(opts.cases):
        parser.error("use a positive number of rounds and distinct cases")
    measure(opts)
