"""Small deterministic capture with local imports, nested calls and explicit metrics."""

import time

from baseline_profiler import metric, profile, span
from workload_helpers import score_batch


@profile
def evaluate():
    total = 0
    with span("prepare"):
        batches = [list(range(120)) for _ in range(6)]
    for step, batch in enumerate(batches):
        with span("score_batch"):
            total += score_batch(batch)
            time.sleep(0.08)
        metric("completed_batches", step + 1, unit="batches")
    return total


if __name__ == "__main__":
    total = evaluate()
    metric("score", total, unit="points")
    print(f"score={total}")
