"""Compare full Cargo runs over 10,000 distinct Rust function addresses."""

import argparse
import csv
import json
import os
import statistics
import subprocess
import time
from pathlib import Path

N = 10_000


def fixture(work):
    src = work / "src"
    src.mkdir()
    (work / "Cargo.toml").write_text(
        '[package]\nname="many"\nversion="0.1.0"\nedition="2024"\n'
    )
    with (src / "main.rs").open("w") as f:
        for i in range(1, N + 1):
            print(
                f"#[inline(never)] fn step{i}(v:u64)->u64 {{ v.wrapping_add({i}) }}",
                file=f,
            )
        print(f"static TABLE:[fn(u64)->u64;{N}]=[", file=f)
        print(",".join(f"step{i}" for i in range(1, N + 1)), file=f)
        print(
            """];
fn main() {
    let start = std::time::Instant::now();
    let mut v = 0;
    for f in std::hint::black_box(&TABLE) { v = f(v); }
    println!("{} {}",v,start.elapsed().as_nanos());
}""",
            file=f,
        )
    subprocess.run(["cargo", "generate-lockfile", "--offline"], check=True, cwd=work)


def verify(file):
    report = json.loads(file.read_bytes())
    profile = report["profile"]
    totals = profile["summary"]
    funcs = totals["functions"]
    if (
        report["status"] != "completed"
        or totals["lost_transitions"]
        or totals["incomplete_calls"]
    ):
        raise ValueError("incomplete capture")
    if sum(r["recorded_count"] for r in funcs) != totals["total_calls"]:
        raise ValueError("counts do not reconcile")
    expected = [(f"many::step{i}", "src/main.rs", i, 1) for i in range(1, N + 1)]
    actual = [
        (f["name"], f["file"], f["line"], f["recorded_count"])
        for f in funcs
        if f["name"].startswith("many::step")
    ]
    if sorted(actual) != sorted(expected):
        raise ValueError(
            f"symbol mismatch: {len(actual)} functions, first rows {actual[:3]}"
        )
    events = [e for e in profile["events"] if e["name"].startswith("many::step")]
    if len(events) != N or any(
        not e["complete"] or (e["name"], e["file"], e["line"]) != expected[i][:3]
        for i, e in enumerate(events)
    ):
        raise ValueError(f"bad detailed locations or order of {len(events)} events")
    return totals["total_calls"]


def main(args):
    root = args.work.resolve()
    root.mkdir(mode=0o700, parents=True, exist_ok=False)
    fixture(root)
    programs = {
        "plain": None,
        "before": args.before.resolve(),
        "after": args.after.resolve(),
    }
    times = {m: [] for m in programs}
    tmp = root / "times.partial"
    with tmp.open("x", newline="") as out:
        csvout = csv.writer(out, lineterminator="\n")
        csvout.writerow(
            ["round", "mode", "command_ns", "body_ns", "calls", "verified_sites"]
        )
        for i in range(-1, args.rounds):
            order = list(programs)
            k = i % len(order)
            order = order[k:] + order[:k]
            if i // len(order) % 2:
                order.reverse()
            for mode in order:
                exe = programs[mode]
                report = root / "profile.json"
                cmd = (
                    ["cargo"]
                    if exe is None
                    else [exe, "cargo", "--output", report, "--no-system"]
                )
                cmd += ["run", "--release", "--offline", "--locked"]
                env = dict(os.environ, CARGO_TARGET_DIR=str(root / "target" / mode))
                start = time.monotonic_ns()
                p = subprocess.run(
                    cmd,
                    check=False,
                    capture_output=True,
                    timeout=240,
                    cwd=root,
                    env=env,
                )
                elapsed = time.monotonic_ns() - start
                if p.returncode or (i >= 0 and b"Compiling " in p.stderr):
                    raise ValueError(f"{i} {mode} {p.stderr[-500:]!r}")
                value, body = map(int, p.stdout.split())
                if value != N * (N + 1) // 2 or not 0 < body <= elapsed:
                    raise ValueError("unexpected workload output")
                calls = ""
                if exe:
                    calls = verify(report)
                    report.unlink()
                if i >= 0:
                    csvout.writerow([i, mode, elapsed, body, calls, N if exe else ""])
                    times[mode].append(elapsed)
            out.flush()
    tmp.rename(root / "times.csv")
    print(
        {
            key: round(statistics.median(values) / 1e6, 3)
            for key, values in times.items()
        }
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("before", "after", "work"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=18)
    options = parser.parse_args()
    if options.rounds < 1:
        parser.error("need at least one round")
    main(options)
