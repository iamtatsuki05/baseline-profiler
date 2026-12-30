"""Time a fixed CPU tree traversal in a fresh working directory."""

import json
import time
from pathlib import Path

import torch
from torch.utils._pytree import tree_map

torch.set_num_threads(2)
torch.set_num_interop_threads(1)
x = torch.ones(5)
tree = (dict(out=(x, x, None), label=1, weights=[x, dict(name="test")]), [None, x, (x, x)])


def make(v):
    return v


def walk(n):
    for _ in range(n):
        y = tree_map(make, tree)
    return y[0]["label"]


times = []
for _ in range(6):
    start = time.perf_counter_ns()
    v = walk(1400)
    elapsed = time.perf_counter_ns() - start
    assert v == 1
    times.append(elapsed)
with Path("timing.json").open("x") as output:
    output.write(json.dumps(times))
