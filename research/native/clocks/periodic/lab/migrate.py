"""Compare each recorded call against its caller and callee monotonic timers."""

import argparse
import csv
import json
import os
import shutil
import statistics
import subprocess
from pathlib import Path


def run(root, bins):
    root.mkdir(mode=0o700, parents=True, exist_ok=False)
    (root / "src").mkdir()
    shutil.copyfile(Path(__file__).with_suffix(".rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(
        '[package]\nname="boundary_clock"\nversion="0.1.0"\nedition="2024"\n'
    )
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=root, check=True)
    modes = ("monotonic", "writer", "reader", "writer10", "reader10")
    for method in ("packed", "common"):
        if method in bins:
            modes = ("monotonic", "reader10", method + "10")
    with (root / "migration.csv").open("x") as out:
        w = csv.writer(out, lineterminator="\n")
        w.writerow(
            [
                "round",
                "mode",
                "kind",
                "n",
                "outside",
                "max_gap_ns",
                "reversed",
                "min_ns",
                "median_ns",
                "inner_median_ns",
                "outer_median_ns",
            ]
        )
        for i in range(len(modes)):
            for mode in modes[i:] + modes[:i]:
                exe = bins[mode.removesuffix("10")]
                trace = root / "run.json"
                cmd = [
                    exe,
                    "cargo",
                    "--no-system",
                    "--no-source",
                    "--max-events",
                    "100000",
                    "--output",
                    trace,
                    "run",
                    "--release",
                    "--locked",
                    "--offline",
                ]
                env = dict(
                    os.environ,
                    CARGO_TARGET_DIR=str(root / "target" / mode),
                    PROF_STUDY_INIT_MS="10" if mode.endswith("10") else "200",
                )
                res = subprocess.run(
                    cmd, cwd=root, capture_output=True, check=False, timeout=90, env=env
                )
                if res.returncode:
                    raise RuntimeError(f"{i} {mode}: {res.stderr[-500:]!r}")
                times = [
                    tuple(map(int, row.split())) for row in res.stdout.splitlines()
                ]
                record = json.loads(trace.read_bytes())
                trace.unlink()
                profile = record["profile"]
                expected = (
                    None if mode == "monotonic" else f"rdtscp-{mode.removesuffix('10')}"
                )
                if (
                    record["status"] != "completed"
                    or record["args"].get("study_clock") != expected
                ):
                    raise ValueError(f"wrong build or status for {mode}")
                s = profile["summary"]
                if (
                    s["threads"] != 1
                    or s["total_calls"] != len(profile["events"])
                    or any(
                        e["id"] != j or not e["complete"]
                        for j, e in enumerate(profile["events"])
                    )
                    or sum(x["recorded_count"] for x in s["functions"])
                    != s["total_calls"]
                    or s["lost_transitions"]
                    or s["incomplete_calls"]
                ):
                    raise ValueError("incomplete capture")
                calls = [
                    (x["start_ns"], x["duration_ns"])
                    for x in profile["events"]
                    if x["name"] == "boundary_clock::timed"
                ]
                if len(times) != 30000 or len(calls) != 30000:
                    raise ValueError("wrong number of intervals")
                for parity, kind in enumerate(["same", "switch"]):
                    gaps = []
                    backwards = 0
                    for j in range(parity, len(times), 2):
                        lo, hi = times[j]
                        if not 0 <= lo <= hi:
                            raise ValueError("invalid reference interval")
                        start, dt = calls[j]
                        if j:
                            backwards += int(start < sum(calls[j - 1]))
                        gaps.append(max(lo - dt, dt - hi, 0))
                    durations = [dt for _, dt in calls[parity::2]]
                    w.writerow(
                        [
                            i,
                            mode,
                            kind,
                            len(gaps),
                            sum(x > 0 for x in gaps),
                            max(gaps),
                            backwards,
                            min(durations),
                            statistics.median(durations),
                            statistics.median(a for a, _ in times[parity::2]),
                            statistics.median(b for _, b in times[parity::2]),
                        ]
                    )
                out.flush()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("current", "writer", "reader", "work"):
        parser.add_argument("--" + flag, required=True, type=Path)
    followup = parser.add_mutually_exclusive_group()
    for mode in ("packed", "common"):
        followup.add_argument("--" + mode, type=Path)
    args = parser.parse_args()
    bins = {
        "monotonic": args.current.resolve(),
        "writer": args.writer.resolve(),
        "reader": args.reader.resolve(),
    }
    for mode in ("packed", "common"):
        if path := getattr(args, mode):
            bins[mode] = path.resolve()
    run(args.work.resolve(), bins)
