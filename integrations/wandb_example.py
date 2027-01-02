"""Train a small classifier on generated data and log a single W&B run."""

import argparse
from pathlib import Path

import numpy as np
import wandb
from baseline_profiler.wandb import StepProfile

STEPS = 24


def load_batch(rng, x, y):
    indices = rng.integers(0, len(x), 1024)
    return x[indices], y[indices]


def train_step(weights, inputs, labels):
    logits = inputs @ weights
    logits -= logits.max(axis=1, keepdims=True)
    probs = np.exp(logits)
    probs /= probs.sum(axis=1, keepdims=True)
    row = np.arange(len(labels))
    loss = -np.log(probs[row, labels]).mean()
    probs[row, labels] -= 1
    weights -= 0.45 * (inputs.T @ probs) / len(labels)
    return float(loss)


def save_checkpoint(weights, path):
    np.savez_compressed(path, weights=weights)


def update(step, rng, x, y, weights, output):
    batch = load_batch(rng, x, y)
    loss = train_step(weights, *batch)
    if (step + 1) % 6 == 0:
        save_checkpoint(weights, output / "model.npz")
    return loss


def train(run, output):
    rng = np.random.default_rng(21)
    x = rng.standard_normal((4096, 512), dtype=np.float32)
    y = (x[:, :64] + x[:, 64:128]).argmax(axis=1)
    weights = np.zeros((512, 64), dtype=np.float32)
    timings = StepProfile(output, [load_batch, train_step, save_checkpoint])
    for step in range(STEPS):
        loss, timing = timings.measure(update, step, rng, x, y, weights, output)
        fields = {"loss": loss, **timing}
        if step == STEPS - 1:
            fields.update(timings.panels())
        run.log(fields)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--online", action="store_true")
    parser.add_argument("--project", required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    with wandb.init(
        project=args.project,
        name="checkpoint-timing",
        mode="online" if args.online else "offline",
        dir=str(args.output.resolve()),
        settings=wandb.Settings(
            host="profiler-demo",
            disable_git=True,
            disable_code=True,
            x_disable_stats=True,
            x_disable_meta=True,
            x_save_requirements=False,
            disable_job_creation=True,
            console="off",
        ),
    ) as run:
        train(run, args.output)
