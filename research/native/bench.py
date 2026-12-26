"""Compare two profiler builds on immutable local Cargo registry packages."""

import argparse
import csv
import hashlib
import json
import os
import shutil
import subprocess
import time
from pathlib import Path
from statistics import median


def registry(name):
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    paths = list((cargo_home / "registry/src").glob("*/" + name))
    if len(paths) != 1:
        raise RuntimeError(f"Expected one installed registry package {name}, found {len(paths)}")
    return paths[0]


def dependencies(root):
    # Restrict the corpus to registry Rust sources at the pinned project revision.
    raw = subprocess.check_output(
        [
            "cargo",
            "metadata",
            "--locked",
            "--offline",
            "--format-version=1",
            "--filter-platform",
            "aarch64-apple-darwin",
        ],
        cwd=Path(__file__).resolve().parents[2],
    )
    dest = root / "dependencies"
    dest.mkdir()
    for pkg in json.loads(raw)["packages"]:
        if not (pkg.get("source") or "").startswith("registry+"):
            continue
        src = Path(pkg["manifest_path"]).parent / "src"
        for f in src.rglob("*.rs"):
            if f.is_symlink() or not f.is_file():
                continue
            copy = dest / (pkg["name"] + "-" + pkg["version"]) / f.relative_to(src)
            copy.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(f, copy)


def stage(root, workload):
    root.mkdir(exist_ok=False, parents=True)
    dependencies(root)
    for package in ("ripgrep-14.1.1", "pulldown-cmark-0.12.2"):
        shutil.copytree(
            registry(package), root / package, ignore=shutil.ignore_patterns("target", ".git")
        )
    shutil.copytree(registry("tokio-1.55.0") / "src", root / "corpus")
    markdown = sorted(registry("tokio-1.55.0").rglob("*.md"))
    (root / "markdown.txt").write_bytes(b"\n\n".join(p.read_bytes() for p in markdown))
    micro = root / "micro"
    (micro / "src").mkdir(parents=True)
    (micro / "Cargo.toml").write_text(
        '[package]\nname="continuous"\nversion="0.1.0"\nedition="2024"\n'
    )
    shutil.copyfile(workload, micro / "src/main.rs")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=micro, check=True)


def normalize(name, output):
    if name == "micro":
        value, ns = output.split()
        assert int(value) == 128032512000085
        return value, int(ns) / 1e6
    if name.startswith("rg"):
        assert output
        output = b"\n".join(sorted(output.splitlines()))
    assert output
    return output, ""


def run(args):
    root = args.work.resolve()
    versions = {"plain": None, "before": args.before.resolve(), "after": args.after.resolve()}
    if os.environ.get("CARGO_TARGET_DIR") or os.environ.get("CARGO_BUILD_TARGET"):
        raise ValueError("Use default host and target paths for this benchmark")
    rg = ["-c", "--no-heading", "--no-config", "--no-ignore", "--color", "never", "pub|async|await"]
    cases = [
        ("micro", root / "micro", ["1000000"], None),
        ("rg-1", root / "ripgrep-14.1.1", ["-j1", *rg, "../corpus"], None),
        ("rg-4", root / "ripgrep-14.1.1", ["-j4", *rg, "../corpus"], None),
        ("rg-deps-4", root / "ripgrep-14.1.1", ["-j4", *rg, "../dependencies"], None),
        ("markdown", root / "pulldown-cmark-0.12.2", [], root / "markdown.txt"),
    ]
    results = root / "results"
    results.mkdir(exist_ok=False)
    with (results / "runs.csv").open("w") as stream:
        writer = csv.DictWriter(
            stream,
            fieldnames=[
                "case",
                "round",
                "mode",
                "wall_ms",
                "process_ms",
                "body_ms",
                "output_sha256",
                "bytes",
                "calls",
                "lost",
                "incomplete",
                "waits",
                "wait_ns",
                "main_ms",
                "anchor_calls",
                "functions",
                "count_signature",
            ],
        )
        writer.writeheader()
        for name, cwd, params, stdin in cases:
            expected = anchor = None
            for iteration in range(-1, args.rounds):
                # Balance all three launch positions and reverse their order.
                order = list(versions)
                at = iteration % 3
                order = order[at:] + order[:at]
                if iteration % 2:
                    order.reverse()
                for mode in order:
                    record = results / f"{name}-{iteration}-{mode}.json"
                    cmd = ["cargo", "run", "--locked", "--release", "--offline", "--", *params]
                    if versions[mode]:
                        cmd = [
                            str(versions[mode]),
                            "cargo",
                            "--no-system",
                            "--output",
                            str(record),
                            *cmd[1:],
                        ]
                    start = time.perf_counter_ns()
                    with stdin.open("rb") if stdin else open(os.devnull, "rb") as input_file:
                        proc = subprocess.run(
                            cmd,
                            check=False,
                            cwd=cwd,
                            stdin=input_file,
                            capture_output=True,
                            timeout=args.timeout,
                        )
                    wall = (time.perf_counter_ns() - start) / 1e6
                    (results / f"{name}-{iteration}-{mode}.log").write_bytes(proc.stderr)
                    if proc.returncode:
                        raise RuntimeError(f"{name} {mode} failed; inspect saved log")
                    output, body = normalize(name, proc.stdout)
                    digest = hashlib.sha256(output).hexdigest()
                    if expected is None:
                        expected = digest
                    assert digest == expected, (name, mode, "output mismatch")
                    row = {
                        "case": name,
                        "round": iteration,
                        "mode": mode,
                        "wall_ms": wall,
                        "body_ms": body,
                        "output_sha256": digest,
                    }
                    if versions[mode] is None:
                        exe = {"micro": "continuous", "markdown": "pulldown-cmark"}.get(name, "rg")
                        binary = (
                            cwd / "target/release" / (exe + (".exe" if os.name == "nt" else ""))
                        )
                        with stdin.open("rb") if stdin else open(os.devnull, "rb") as input_file:
                            app_start = time.perf_counter_ns()
                            direct = subprocess.run(
                                [str(binary), *params],
                                cwd=cwd,
                                stdin=input_file,
                                capture_output=True,
                                check=True,
                                timeout=args.timeout,
                            )
                            row["process_ms"] = (time.perf_counter_ns() - app_start) / 1e6
                        assert normalize(name, direct.stdout)[0] == output
                    else:
                        data = json.loads(record.read_bytes())
                        assert data["status"] == "completed"
                        row["process_ms"] = data["profile"]["duration_ns"] / 1e6
                        summary = data["profile"]["summary"]
                        signature = sorted(
                            (f["name"], f["file"], f["line"], f["recorded_count"])
                            for f in summary["functions"]
                        )
                        sig_path = results / f"{name}-{iteration}-{mode}.counts.json"
                        sig_path.write_text(json.dumps(signature))
                        assert summary["lost_transitions"] == summary["incomplete_calls"] == 0, (
                            name,
                            mode,
                            "capture incomplete",
                        )
                        assert summary["total_calls"] == sum(f[3] for f in signature) > 0
                        main = next(e for e in data["profile"]["events"] if e["name"] == "main")
                        assert main["complete"]
                        row["main_ms"] = main["duration_ns"] / 1e6
                        row["functions"] = len(signature)
                        # Counts in randomized HashMaps and work stealing may vary.
                        # Check a deterministic function on the core application path.
                        function = {
                            "micro": "continuous::work",
                            "markdown": "<pulldown_cmark::tree::Tree<pulldown_cmark::parse::Item>>::append",
                        }.get(name, "<regex_automata::meta::regex::Regex>::search_half")
                        row["anchor_calls"] = sum(r[3] for r in signature if r[0] == function)
                        if anchor is None:
                            anchor = row["anchor_calls"]
                        assert row["anchor_calls"] == anchor > 0
                        if name == "micro":
                            assert summary["total_calls"] >= 1_000_003
                            assert (
                                sum(r[3] for r in signature if r[0] == "continuous::work")
                                == 1000000
                            )
                        row.update(
                            bytes=record.stat().st_size,
                            calls=summary["total_calls"],
                            lost=summary["lost_transitions"],
                            incomplete=summary["incomplete_calls"],
                            waits=data["metrics"]["native_queue_waits"],
                            wait_ns=data["metrics"]["native_queue_wait_ns"],
                            count_signature=sig_path.name,
                        )
                    if iteration >= 0:
                        writer.writerow(row)
                        stream.flush()
                    print(name, iteration, mode, round(wall, 2), flush=True)


def summarize(path):
    with path.open() as f:
        rows = list(csv.DictReader(f))
    for case in dict.fromkeys(r["case"] for r in rows):
        for mode in ("plain", "before", "after"):
            group = [r for r in rows if r["case"] == case and r["mode"] == mode]
            stats = []
            for key in ("body_ms", "main_ms", "wall_ms", "calls", "wait_ns"):
                values = [float(r[key]) for r in group if r[key]]
                if values:
                    stats.append(
                        f"{key}={median(values):.3f} [{min(values):.3f}, {max(values):.3f}]"
                    )
            print(case, mode, len(group), *stats)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run without -O to enable validation")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--stage", type=Path, metavar="MICRO_RS")
    parser.add_argument("--before", type=Path)
    parser.add_argument("--after", type=Path)
    parser.add_argument("--rounds", type=int, default=7)
    parser.add_argument("--timeout", type=int, default=600)
    args = parser.parse_args()
    if args.stage:
        stage(args.work, args.stage)
    elif not args.before or not args.after or args.rounds < 1:
        parser.error("measurement requires --before, --after and positive --rounds")
    else:
        run(args)
        summarize(args.work / "results" / "runs.csv")
