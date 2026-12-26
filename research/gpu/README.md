# Rust tracing on a Linux GPU

See the [PyTorch 2.15 and CUDA 13.2 results](torch-2.15/README.md) for the current stack. The measurements below use PyTorch 2.9.

We ran GPT-2 inference and training through ordinary Cargo, [the previous profiler](https://github.com/iamtatsuki05/baseline-profiler/commit/a7b610e) and [the revised reader](https://github.com/iamtatsuki05/baseline-profiler/commit/b6bae13). The table uses the median of six launches per cell in milliseconds, followed by the observed range. The overhead column compares the revised median with the uninstrumented median. [All 36 launches](runs.csv) include per-run throughput, losses and recording checks.

| Workload | Interval | Plain | Previous | Reader | Overhead |
| --- | --- | ---: | ---: | ---: | ---: |
| Inference | 24 steps | 363.0 (353.2–370.7) | 370.5 (351.9–373.3) | 359.2 (346.9–380.8) | -1.05% |
| Inference | Command | 3,645.0 (3,535.5–4,752.9) | 4,236.6 (3,887.7–5,153.1) | 4,207.3 (3,950.7–4,393.2) | +15.42% |
| Training | 24 steps | 1,297.4 (1,284.9–1,307.7) | 1,302.3 (1,284.2–1,307.1) | 1,296.7 (1,290.6–1,302.6) | -0.05% |
| Training | Command | 4,135.8 (3,822.3–4,745.5) | 4,525.7 (4,324.3–5,439.7) | 4,684.2 (4,224.0–5,226.1) | +13.26% |

The 24-step intervals overlap across builds. The negative median differences do not establish a speedup. Both command medians exceed the 10% overhead target. The training command was also slower than the previous profiler in this trial. We did not isolate Cargo, file system or reporting cost within the difference.

Across both trials the CLI reopened all 48 profiles. Each had zero lost transitions, zero incomplete calls and zero queue wait, with the per-function counts adding up to the total. For the revised reader the inference runs recorded 144,628–144,647 calls and kept 15,213 timeline intervals. The training runs recorded 355,361–355,382 calls and kept 17,357 intervals. Individual counts can vary even when the outputs match.

Each trial checks the same model outputs. All 72 launches across the two trials produced [these values](outputs.json) after excluding elapsed time and throughput. The training loss went from 2.781850 to 2.746684. The largest absolute change in the monitored weight matrix was 0.000003731. The independent initial forward pass differed by 0.00000024 in loss and at most 0.000069 over the 16 checked logits.

The [earlier trial](hook.csv) compared the previous profiler against a [rejected hook change](https://github.com/iamtatsuki05/baseline-profiler/commit/cfc6b26) on the same host. The first uninstrumented command took 11.48 s, including 8.99 s in Cargo. No launch log in either trial showed a compilation. We keep the trials separate. In both CSVs, `plain` means uninstrumented, `before` means a7b610e and `after` means the candidate for that trial.

## What we measured

- One NVIDIA GeForce RTX 2080 Ti, Linux x86-64, rustc 1.100.1, PyTorch 2.9.0+cu130, tch 0.22.0 and Transformers 4.56.1. Four CPU threads. The workload loads the 124,439,808 trained parameters of [GPT-2](https://huggingface.co/openai-community/gpt2/tree/607a30d783dfa663caf39e06633721c8d4cfcd7e). The weights are external.
- The first 512 GPT-2 tokens of the repository README at a7b610e form four sequences of length 128. Each process warms up for five steps, restores the initial parameters, and runs 24 steps on that fixed batch. CUDA is synchronized on both sides of the measured interval. Throughput counts 12,288 input tokens, with 127 next-token targets per sequence.
- Inference is a forward pass with next-token cross-entropy and no gradients. It measures teacher forcing, so it does not estimate autoregressive generation speed. Training includes the forward pass, backward pass and updates of all learned parameters with stochastic gradient descent at a learning rate of 0.00001. Both modes use 32-bit floats, tied embeddings and zero dropout. Reusing the batch tests execution consistency only.
- Each mode has six rounds with the three commands rotated and reversed. Each command runs first, second and third twice. `compute_s` measures synchronized host time around the model steps. `wall_s` measures the whole command including Cargo, process launch, model load, warm-up, validation, teardown and profile output. The Python reference runs separately. The first command in each trial is retained.
- The compiled Rust program and its source-built Rust dependencies are instrumented on entry and exit. LibTorch internals, CUDA kernels and optimized-away Rust calls have no individual hooks. System monitoring and source capture are disabled. All profiled runs keep the default timeline budget of 20,000. The full function summary is checked separately from retained intervals.

## Validation

The [Python reference](torch_workload.py) independently loads the checkpoint using Transformers. The [Rust model](native/src/main.rs) checks parameter names and shapes, and uses the same input IDs. We compare the initial loss, 16 logits at the final position of the first sequence, and the inference predictions for all four sequences. [Reference values and input digest](reference.json) identify this batch.

Within each mode the harness compares all 24 step losses, final loss, four next-token predictions and the largest absolute update in the first block's feed-forward input matrix against the first uninstrumented run. The independent Python check covers the initial forward pass. It does not validate every gradient. An instrumented run must have 29 step calls including warm-up, zero lost transitions and zero incomplete calls. The reader trial also checks that the per-function counts sum to the total.

## Reproduce on one allocated GPU

The original measurements above use the historical stack. The current benchmark requires **tch 0.27.0 and CUDA-enabled PyTorch 2.15.0**. Both tch and its torch-sys build dependency now use zip 9.10.1. The profiler CLI has no dependency on this benchmark. Keep results from the two stacks separate.

Use Python 3.12, Transformers 4.56.1, a C++ compiler for torch-sys, GNU binutils and the [CLI build tools](../../docs/quickstart.md). Install PyTorch 2.15.0 for the allocated GPU and driver. Verify the Python environment below before building. The PyTorch library version check must pass. Prepare local copies of the pinned model snapshot including `model.safetensors` and tokenizer files, and the Rust dependencies. For the current stack, build the profiler in separate checkouts at caa9c2c and 246ac36 using `make build`. Set `BEFORE` and `AFTER` to the absolute paths of the release executables. Set `MODEL` to the absolute snapshot directory. Keep the three target directories separate. Switching profiler executables in one directory can invalidate Cargo’s compiler cache. The harness uses the paths below and rejects measured launches that compile crates.

Run from the checkout containing the benchmark. Fetch dependencies while online if they are not already cached. Build **all three** paths before measuring to exclude compilation from command times. The build check links LibTorch without loading weights. The actual benchmark requires CUDA and fails on CPU-only hosts.

```sh
set -eu
work=$(mktemp -d)
git show a7b610e:README.md > "$work/input.md"
python - <<'PYTHON'
import torch
if torch.__version__.split("+")[0] != "2.15.0" or not torch.version.cuda:
    raise SystemExit("Expected a CUDA build of PyTorch 2.15.0")
PYTHON
export LIBTORCH_USE_PYTORCH=1
torch_lib=$(python -c 'from pathlib import Path; import torch; print(Path(torch.__file__).parent / "lib")')
export LD_LIBRARY_PATH="$torch_lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=4
export HF_HUB_OFFLINE=1 TOKENIZERS_PARALLELISM=false
(
  cd research/gpu/native
  cargo fetch --locked
  CARGO_TARGET_DIR="$PWD/target/plain" cargo run --release --locked --offline -- --build-check
  CARGO_TARGET_DIR="$PWD/target/before" "$BEFORE" cargo --no-source --no-system --output "$work/before.json" run --release --locked --offline -- --build-check
  CARGO_TARGET_DIR="$PWD/target/after" "$AFTER" cargo --no-source --no-system --output "$work/after.json" run --release --locked --offline -- --build-check
)
python research/gpu/bench.py --model "$MODEL" --text "$work/input.md" \
  --before "$BEFORE" --after "$AFTER" --rounds 6 --results "$work/results"
```

Keep the per-run logs and profiles private. Check that none of the measured logs contain Cargo compilation steps. The output directory must be new. For comparison with the original study, the historical profiler revisions were a7b610e and b6bae13, with cfc6b26 as the rejected candidate. Repeating those builds on the new stack is a separate measurement.
