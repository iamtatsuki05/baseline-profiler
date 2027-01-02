"""Run from the repository root. See README.md for environment and protocol."""

import hashlib
import json
import platform
import random
from itertools import permutations
from pathlib import Path
from tempfile import TemporaryDirectory
from time import perf_counter_ns

import numpy as np
import wandb
from baseline_profiler.wandb import StepProfile

from integrations.wandb_example import STEPS, load_batch, save_checkpoint, train_step, update

TARGETS = [load_batch, train_step, save_checkpoint]
SCHEDULES = {"plain": [], "full": list(range(STEPS)), "sixth": list(range(5, STEPS, 6))}


def verify(folder, steps, history, logged, weights):
    assert logged == len(history) == STEPS
    (offline,) = folder.rglob("*.wandb")
    assert offline.stat().st_size > 0
    with np.load(folder / "model.npz") as checkpoint:
        assert weights.tobytes() == checkpoint["weights"].tobytes()
    profiles = sorted(folder.glob("step-*.json"))
    assert len(profiles) == len(steps)
    for step, fields in enumerate(history):
        if step not in steps:
            assert fields.keys() == {"loss"}
    for step, path in zip(steps, profiles):
        profile = json.loads(path.read_text())["profile"]
        summary = profile["summary"]
        assert profile["dropped"] == summary["incomplete_calls"] == summary["lost_transitions"] == 0
        for fn in TARGETS:
            expected = int(fn is not save_checkpoint or (step + 1) % 6 == 0)
            assert history[step][f"calls/{fn.__name__}"] == expected
    tables = [json.loads(p.read_text()) for p in folder.rglob("*.table.json")]
    assert len(tables) == (2 if steps else 0)
    if steps:
        by_column = {t["columns"][0]: t["data"] for t in tables}
        totals = []
        lines = []
        for fn in TARGETS:
            name = fn.__name__
            calls = sum(history[s][f"calls/{name}"] for s in steps)
            times = [history[s][f"profiler/{name}_ms"] for s in steps]
            totals.append([name, calls, sum(times), max(times)])
            lines.extend([s, name, value] for s, value in zip(steps, times))
        assert by_column["function"] == totals
        assert by_column["step"] == lines


def trial(folder, steps):
    rng = np.random.default_rng(21)
    x = rng.standard_normal((4096, 512), dtype=np.float32)
    y = (x[:, :64] + x[:, 64:128]).argmax(axis=1)
    weights = np.zeros((512, 64), dtype=np.float32)
    history = []
    settings = wandb.Settings(
        host="profiler-demo",
        disable_git=True,
        disable_code=True,
        x_disable_stats=True,
        x_disable_meta=True,
        x_save_requirements=False,
        disable_job_creation=True,
        console="off",
    )
    start = perf_counter_ns()
    with wandb.init(
        project="step-benchmark", mode="offline", dir=str(folder), settings=settings
    ) as run:
        loop = perf_counter_ns()
        timings = StepProfile(folder, TARGETS) if steps else None
        for step in range(STEPS):
            args = (step, rng, x, y, weights, folder)
            if step in steps:
                loss, timing = timings.measure(update, *args)
                fields = {"loss": loss, **timing}
            else:
                fields = {"loss": update(*args)}
            if timings and step == STEPS - 1:
                fields.update(timings.panels(steps=steps))
            history.append(fields)
            run.log(fields)
        end = perf_counter_ns()
        logged = run.step
    finish = perf_counter_ns()
    verify(folder, steps, history, logged, weights)
    return {
        "loop_ms": (end - loop) / 1e6,
        "run_ms": (finish - start) / 1e6,
        "losses": [row["loss"] for row in history],
        "weights_sha256": hashlib.sha256(weights.tobytes()).hexdigest(),
    }


def block(order):
    results = {}
    for arm in order:
        with TemporaryDirectory() as folder:
            results[arm] = trial(Path(folder), SCHEDULES[arm])
    for result in results.values():
        for key in ("losses", "weights_sha256"):
            assert result[key] == results["plain"][key]
    return results


def summarize(blocks):
    summary = {}
    for scope in ("loop_ms", "run_ms"):
        plain = np.array([b["plain"][scope] for b in blocks])
        values = {}
        for arm in SCHEDULES:
            times = np.array([b[arm][scope] for b in blocks])
            values[arm] = times
            if arm != "plain":
                values[f"{arm}_delta_ms"] = times - plain
                values[f"{arm}_overhead_pct"] = 100 * (times / plain - 1)
        summary[scope] = {k: np.percentile(v, [25, 50, 75]).tolist() for k, v in values.items()}
    return summary


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run without -O to enable verification")
    block(SCHEDULES)
    orders = list(permutations(SCHEDULES)) * 5
    random.Random(21).shuffle(orders)
    blocks = [block(order) for order in orders]
    print(
        json.dumps(
            {
                "system": platform.platform(),
                "python": platform.python_version(),
                "numpy": np.__version__,
                "wandb": wandb.__version__,
                "schedules": SCHEDULES,
                "quartiles": summarize(blocks),
                "blocks": blocks,
            },
            indent=2,
        )
    )
