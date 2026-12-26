"""Compare stock Cargo and two instrumented GPT-2 builds on one allocated GPU."""

import argparse
import csv
import hashlib
import json
import math
import os
import subprocess
import sys
import time
from pathlib import Path


def execute(command, log, cwd, *, env=None):
    with log.open("wb") as err:
        begin = time.perf_counter()
        run = subprocess.run(
            command,
            cwd=cwd,
            env=env,
            stdout=subprocess.PIPE,
            stderr=err,
            timeout=300,
            check=True,
        )
        elapsed = time.perf_counter() - begin
    return json.loads(run.stdout), elapsed


def check_close(values, expected, tolerance=1e-4):
    if len(values) != len(expected) or any(
        not math.isclose(a, b, abs_tol=tolerance, rel_tol=1e-5)
        for a, b in zip(values, expected)
    ):
        raise ValueError(f"numerical mismatch: {values} vs {expected}")


def run(args):
    base = Path(__file__).resolve().parent
    results = args.results.resolve()
    results.mkdir(mode=0o700, parents=True, exist_ok=False)
    model = args.model.resolve()
    ids = results / "ids.json"
    env = os.environ
    env["CUBLAS_WORKSPACE_CONFIG"] = ":4096:8"
    env["NVIDIA_TF32_OVERRIDE"] = "0"
    env["OMP_NUM_THREADS"] = "4"
    ref, _ = execute(
        [
            sys.executable,
            base / "torch_workload.py",
            "--model",
            model,
            "--text",
            args.text.resolve(),
            "--ids",
            ids,
        ],
        results / "reference.log",
        base,
    )
    ref["input_sha256"] = hashlib.sha256(ids.read_bytes()).hexdigest()
    (results / "reference.json").write_text(json.dumps(ref, allow_nan=False))
    print("reference", ref["gpu"], ref["loss"], flush=True)
    versions = {
        "plain": None,
        "before": args.before.resolve(),
        "after": args.after.resolve(),
    }
    with (results / "runs.csv").open("w", newline="") as f:
        w = csv.DictWriter(
            f,
            lineterminator="\n",
            fieldnames=[
                "mode",
                "round",
                "build",
                "wall_s",
                "compute_s",
                "tokens_per_s",
                "loss_before",
                "loss_after",
                "weight_delta_max",
                "calls",
                "steps_seen",
                "wait_ns",
                "lost",
                "incomplete",
            ],
        )
        w.writeheader()
        for mode in ["inference", "train"]:
            first = None
            for i in range(args.rounds):
                order = list(versions)
                offset = i % 3
                order = order[offset:] + order[:offset]
                if i % 2:
                    order.reverse()
                for name in order:
                    stem = f"{mode}-{i}-{name}"
                    recording = results / f"{stem}.profile.json"
                    exe = versions[name]
                    cmd = (
                        ["cargo"]
                        if exe is None
                        else [
                            exe,
                            "cargo",
                            "--no-system",
                            "--no-source",
                            "--output",
                            recording,
                        ]
                    )
                    cmd.extend(
                        [
                            "run",
                            "--release",
                            "--locked",
                            "--offline",
                            "--",
                            model / "model.safetensors",
                            ids,
                            mode,
                        ]
                    )
                    # Alternating profiler executables can invalidate Cargo's compiler
                    # cache when two builds share the same instrumentation key.
                    log = results / f"{stem}.log"
                    target = base / "native" / "target" / name
                    data, wall = execute(
                        cmd,
                        log,
                        base / "native",
                        env=dict(env, CARGO_TARGET_DIR=str(target)),
                    )
                    if b"Compiling " in log.read_bytes():
                        raise ValueError(
                            f"cold Cargo build in {stem}, prebuild all three targets"
                        )
                    (results / f"{stem}.json").write_text(
                        json.dumps(data, allow_nan=False)
                    )
                    if (
                        data["mode"],
                        data["batch"],
                        data["length"],
                        data["steps"],
                        data["warmup"],
                    ) != (mode, 4, 128, 24, 5):
                        raise ValueError("workload changed")
                    check_close([data["loss_before"]], [ref["loss"]])
                    check_close(
                        data["reference_logits"], ref["reference_logits"], 0.002
                    )
                    if mode == "inference" and data["next_token_ids"] != ref["tokens"]:
                        raise ValueError("reference predictions changed")
                    if (
                        len(data["losses"]) != data["steps"]
                        or not (data["compute_wall_s"] > 0)
                        or not math.isclose(
                            data["tokens_per_s"] * data["compute_wall_s"],
                            data["batch"] * data["length"] * data["steps"],
                        )
                    ):
                        raise ValueError("incomplete computation")
                    if (data["weight_delta_max"] > 0) != (mode == "train"):
                        raise ValueError("parameter update mismatch")
                    if first is None:
                        if name != "plain":
                            raise ValueError("first run must be uninstrumented")
                        first = data
                    check_close(data["losses"], first["losses"])
                    check_close([data["loss_after"]], [first["loss_after"]])
                    if not math.isclose(
                        data["weight_delta_max"],
                        first["weight_delta_max"],
                        abs_tol=1e-9,
                        rel_tol=1e-4,
                    ):
                        raise ValueError("weight update differs")
                    if data["next_token_ids"] != first["next_token_ids"]:
                        raise ValueError("predictions differ")
                    row = {
                        "mode": mode,
                        "round": i,
                        "build": name,
                        "wall_s": wall,
                        "compute_s": data["compute_wall_s"],
                        "tokens_per_s": data["tokens_per_s"],
                        "loss_before": data["loss_before"],
                        "loss_after": data["loss_after"],
                        "weight_delta_max": data["weight_delta_max"],
                    }
                    if exe:
                        capture = json.loads(recording.read_bytes())
                        s = capture["profile"]["summary"]
                        steps = sum(
                            fn["recorded_count"]
                            for fn in s["functions"]
                            if fn["name"].endswith("::step")
                            and "prof_gpt2" in fn["name"]
                        )
                        if (
                            capture["status"] != "completed"
                            or s["lost_transitions"]
                            or s["incomplete_calls"]
                            or sum(fn["recorded_count"] for fn in s["functions"])
                            != s["total_calls"]
                            or steps != data["steps"] + data["warmup"]
                        ):
                            raise ValueError(
                                f"invalid capture {stem} step count {steps}, incomplete={s['incomplete_calls']} lost={s['lost_transitions']}"
                            )
                        row.update(
                            calls=s["total_calls"],
                            steps_seen=steps,
                            wait_ns=capture["metrics"]["native_queue_wait_ns"],
                            lost=s["lost_transitions"],
                            incomplete=s["incomplete_calls"],
                        )
                    w.writerow(row)
                    f.flush()
                    print(
                        stem,
                        round(row["compute_s"], 5),
                        round(wall, 3),
                        row.get("calls"),
                        flush=True,
                    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for flag in ("before", "after", "results", "model", "text"):
        parser.add_argument("--" + flag, type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=6)
    options = parser.parse_args()
    if options.rounds < 1:
        parser.error("positive round count required")
    run(options)
