# GPT-2 on PyTorch 2.15 and CUDA 13.2

On a single RTX 2080 Ti, recording added **1.33%** to the median time for 24 inference steps and **−0.06%** for training. The training difference is too small to interpret as a speedup. Neither workload exceeded 10% in any of the 12 comparisons of the timed steps against the ordinary command in the same round.

Whole-command times were less consistent. Across the two runs, median overhead was 7.68% for inference and 3.47% for training. Inference command overhead varied from 12.57% in the first run to 1.31% in the second. Three of the 12 inference commands and one of the 12 training commands exceeded 10% in same-round comparisons. These measurements do not establish a general 10% ceiling.

## Timings

Times are medians in milliseconds. Plain means uninstrumented Cargo. Overhead divides the revised median by the plain median and subtracts one. Change uses the previous profiler as the denominator. The pooled rows take medians over 12 observations per condition, without averaging the two percentages.

| Run | Workload | Interval | Plain | Previous | Revised | Overhead | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | Inference | 24 steps | 351.51 | 362.45 | 364.10 | +3.58% | +0.46% |
| 1 | Inference | Command | 2,950.06 | 3,295.57 | 3,320.95 | +12.57% | +0.77% |
| 1 | Training | 24 steps | 1,297.80 | 1,295.33 | 1,295.68 | -0.16% | +0.03% |
| 1 | Training | Command | 3,890.40 | 3,951.08 | 4,067.67 | +4.56% | +2.95% |
| 2 | Inference | 24 steps | 362.92 | 362.97 | 361.00 | -0.53% | -0.54% |
| 2 | Inference | Command | 2,636.01 | 2,698.64 | 2,670.62 | +1.31% | -1.04% |
| 2 | Training | 24 steps | 1,298.81 | 1,298.40 | 1,299.03 | +0.02% | +0.05% |
| 2 | Training | Command | 3,742.08 | 3,804.63 | 3,824.13 | +2.19% | +0.51% |
| Pooled | Inference | 24 steps | 357.83 | 362.45 | 362.59 | +1.33% | +0.04% |
| Pooled | Inference | Command | 2,910.54 | 3,241.94 | 3,134.00 | +7.68% | -3.33% |
| Pooled | Training | 24 steps | 1,298.06 | 1,297.34 | 1,297.23 | -0.06% | -0.01% |
| Pooled | Training | Command | 3,777.72 | 3,896.50 | 3,908.64 | +3.47% | +0.31% |

[Run 1 observations](run-1.csv) · [Run 2 observations](run-2.csv)

The revised build processed a median of 33,890 input tokens per second in inference and 9,472 in training. The profiler versions differed by less than 0.05% on pooled step time for each workload. There was no measurable queue wait. We cannot attribute differences in process startup, shared storage and reporting to the clock change alone.

## Workload and controls

We ran the same 124,439,808-parameter GPT-2 checkpoint on one NVIDIA GeForce RTX 2080 Ti with 11,264 MiB, Linux x86-64 and driver 615.71.10. The environment used Python 3.12, PyTorch 2.15.0+cu132, CUDA 13.2, tch 0.27.0, Transformers 4.56.1 and rustc 1.100.1. The [input digest and reference values](reference.json) identify the batch. The [workload and model source](../README.md#what-we-measured) are unchanged.

We compared ordinary Cargo with profilers built at [caa9c2c](https://github.com/iamtatsuki05/baseline-profiler/commit/caa9c2c) and [246ac36](https://github.com/iamtatsuki05/baseline-profiler/commit/246ac36). Each executable had its own warm Cargo target directory. We inspected all launch logs for compilation. The three commands used release mode, the same locked offline dependencies and the same inputs. Both profiler commands used `--no-system --no-source` and the default timeline budget. Each mode rotated the order of the three commands over six rounds per allocation. We repeated the six rounds on the same node in a second allocation after seeing variation in launch times. We retained the first launch and all subsequent measurements in both runs.

Each process used five warm-up steps, restored weights and performed 24 timed steps with a fixed batch of four sequences of length 128. CUDA synchronization brackets the timed steps. Inference uses teacher forcing with next-token cross-entropy. Training includes the forward pass, backward pass and full SGD updates at a learning rate of 0.00001. The command timer includes Cargo, loading the weights, warm-up, validation, teardown and report writing. The Python reference runs outside this timer. This test does not measure autoregressive generation or training quality.

## Validation

Across both runs the 72 launches matched the [previously saved Rust outputs](../outputs.json) for the corresponding mode after removing time and throughput. That includes the 24 step losses, final loss, selected logits, token predictions and maximum parameter change in the monitored matrix. Training loss changed from 2.781850 to 2.746684. The maximum absolute difference in 16 checked logits against the independent Python forward pass was below 0.000069. The reference does not independently verify every gradient.

The inference profiles contained 144,104–144,126 calls and the training profiles contained 354,841–354,871 calls. All 48 profiles reopened with `prof hotspots`. The per-function counts summed to the total, each trace included 29 calls to `Model::step`, and lost transitions and incomplete calls were zero. The profiler traces compiled Rust function boundaries including source-built Rust dependencies. It does not trace individual CUDA kernels, internal LibTorch calls or functions removed by compiler optimization. Timeline compaction is separate from whole-run totals.

Follow the [reproduction instructions](../README.md#reproduce-on-one-allocated-gpu) with the revisions above. Use a new results directory per run.
