"""Time the same million-call workload on one host, without application dependencies."""

import argparse
import csv
import json
import os
import subprocess
import time
from pathlib import Path


def run(args):
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=False, mode=0o700)
    (work / "src").mkdir()
    workload = Path(__file__).resolve().parents[1] / "workload.rs"
    (work / "src/main.rs").write_bytes(workload.read_bytes())
    (work / "Cargo.toml").write_text(
        '[package]\nname="continuous"\nversion="0.1.0"\nedition="2024"\n'
    )
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=work, check=True)
    versions = {
        "plain": None,
        "before": args.before.resolve(),
        "after": args.after.resolve(),
    }
    with (work / "loop.csv").open("x") as out:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(
            ["round", "mode", "body_ns", "wall_ns", "work_calls", "lost", "wait_ns"]
        )
        for i in range(-1, args.rounds):
            order = list(versions)
            order = order[i % 3 :] + order[: i % 3]
            if i % 2:
                order.reverse()
            for name in order:
                trace = work / f"{i}-{name}.json"
                exe = versions[name]
                cmd = ["cargo"] if exe is None else [exe, "cargo", "--output", trace]
                if exe and not args.system:
                    cmd.append("--no-system")
                cmd.extend(
                    ["run", "--release", "--locked", "--offline", "--", "1000000"]
                )
                # Switching RUSTC_WRAPPER paths in a shared target can invalidate
                # Cargo's cached compiler information on every mode change.
                env = dict(os.environ, CARGO_TARGET_DIR=str(work / "target" / name))
                start = time.monotonic_ns()
                result = subprocess.run(
                    cmd, cwd=work, env=env, capture_output=True, check=True, timeout=80
                )
                wall = time.monotonic_ns() - start
                if i >= 0 and b"Compiling " in result.stderr:
                    raise RuntimeError(f"unexpected rebuild in round {i}: {name}")
                answer, body = map(int, result.stdout.split())
                if answer != 128032512000085:
                    raise ValueError("incorrect loop result")
                metrics = ["", "", ""]
                if exe:
                    report = json.loads(trace.read_bytes())
                    summary = report["profile"]["summary"]
                    counts = {
                        fn["name"]: fn["recorded_count"] for fn in summary["functions"]
                    }
                    if (
                        report["status"] != "completed"
                        or any(s["points"] for s in report["profile"]["series"])
                        != args.system
                        or counts["continuous::work"] != 1000000
                        or counts["continuous::halfway"] != 1
                        or counts["continuous::finalize"] != 1
                        or summary["lost_transitions"]
                        or summary["incomplete_calls"]
                        or sum(fn["recorded_count"] for fn in summary["functions"])
                        != summary["total_calls"]
                    ):
                        raise ValueError(f"invalid recording {trace}")
                    metrics = [
                        counts["continuous::work"],
                        summary["lost_transitions"],
                        report["metrics"]["native_queue_wait_ns"],
                    ]
                    if i != 0:
                        trace.unlink()
                if i >= 0:
                    writer.writerow([i, name, body, wall, *metrics])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("before", "after", "work"):
        parser.add_argument("--" + flag, required=True, type=Path)
    parser.add_argument("--rounds", type=int, default=15)
    parser.add_argument(
        "--system", action="store_true", help="require host samples in both profiles"
    )
    opts = parser.parse_args()
    if opts.rounds < 1:
        parser.error("--rounds must be positive")
    run(opts)
