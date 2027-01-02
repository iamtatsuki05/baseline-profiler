# Offline W&B step profiling on CPU

Run from the repository root with CPython 3.13.14, NumPy 2.5.5 and wandb 0.32.0.
The benchmark uses the local Python SDK and writes JSON to standard output.

```sh
PYTHONPATH=python VECLIB_MAXIMUM_THREADS=1 OMP_NUM_THREADS=1 MKL_NUM_THREADS=1 \
OPENBLAS_NUM_THREADS=1 WANDB_SILENT=true python -m research.wandb.benchmark > results.json
```

Each trial starts a fresh offline run in a temporary directory. The
[example classifier](../../integrations/wandb_example.py) takes 24 updates
(batch size 1,024) on generated float32 data (4,096 × 512, 64 classes, seed 21).
All trials log loss once per update and write four compressed checkpoints.
**Plain** calls `update` directly. **Full** profiles every update. **Sixth**
profiles zero-based steps 5, 11, 17 and 23. All four include checkpoint writes,
so these measurements overrepresent checkpoint work.

## Results on Apple M1 Max, macOS 27.2.1 arm64

One process ran one warm-up block, then 30 measured blocks with all three
conditions. Each of the six orders occurred five times, shuffled with seed 21.
Values are medians [25th, 75th percentiles]. Each percentage uses
`100 × (profiled / plain − 1)` within a block before aggregation.

| Scope | Condition | Wall time (ms) | Paired increase (%) |
| --- | --- | ---: | ---: |
| Loop | Plain | 46.22 [45.28, 47.75] | — |
| Loop | Full | 82.79 [80.46, 84.60] | 77.16 [73.45, 81.34] |
| Loop | Sixth | 59.94 [59.08, 60.43] | 29.07 [25.02, 32.55] |
| Run | Plain | 56.68 [55.82, 57.86] | — |
| Run | Full | 92.83 [90.80, 95.48] | 63.39 [59.54, 68.47] |
| Run | Sixth | 69.94 [68.47, 70.98] | 23.54 [20.55, 25.90] |

The loop timer includes `StepProfile` construction where applicable, updates,
checkpoint and profile files, both final charts, retaining the payloads and
all 24 `run.log` calls. The run timer also covers `wandb.init` and context exit.
Both exclude imports, data and settings preparation, verification and cleanup.
These estimates apply to this short CPU workload with a warmed offline client.
They do not measure network transfer, accelerator execution or cold startup.

All 90 measured runs had identical loss sequences and final weight hashes.
The benchmark checks the final checkpoint's weights against memory, the
24-step counter, a nonempty offline file, and both saved chart tables in
profiled runs. The 840 traces had zero drops, incomplete calls or lost
transitions. Logged call counts for batch loading, training and saving were
24/24/4 in full runs and 4/4/4 in sixth runs. Local files are removed after
verification. The JSON retains the trial order, times, losses and weight hashes.

## Read a single run

[These four columns](example.csv) come from a separate offline run of
`integrations/wandb_example.py` on the same machine. The four longest
updates are the ones that save checkpoints (steps 5, 11, 17 and 23).
The save function accounts for 6.30–6.71 ms of each of those updates.
`step_ms` stops before trace serialization and logging. Use the loop
comparison above to estimate the cost of adding profiling.
