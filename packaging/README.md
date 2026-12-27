# Baseline Profiler

Inspect Python calls, captured code, and system measurements behind a performance result. Compare recorded arguments and metrics in a local browser or with the `prof` command. The CLI also traces Cargo programs and their compiled Rust dependencies.

[Project and demo](https://iamtatsuki05.github.io/baseline-profiler/) · [Documentation](https://iamtatsuki05.github.io/baseline-profiler/docs/) · [Source](https://github.com/iamtatsuki05/baseline-profiler)

## Install

This package contains the Rust `prof` executable, its built-in web interface, and the `baseline_profiler` Python SDK. It has no Python runtime dependencies. A matching wheel needs Python 3.9 or newer. Source package builds require Python 3.10 or newer, a Rust compiler, and a C toolchain. The source distribution includes the compiled web interface.

The current version is an unpublished preview. Install a locally built wheel by replacing `WHEEL_PATH` with its exact path.

```sh
python -m pip install WHEEL_PATH
```

See the [release guide](https://iamtatsuki05.github.io/baseline-profiler/docs/releasing.html) for build instructions and binary targets. Index installation becomes available after publication.

## Record and inspect a program

```sh
prof python --output run.json app.py
prof view --input run.json
```

`prof view` starts a loopback server and prints a private browser URL. Keep that URL private and stop the server when finished. Use `prof --trace python --output trace.json app.py` for detailed Python call intervals. The default samples stacks. Samples can miss native work holding the GIL and do not establish complete execution coverage.

## Add regions and measurements

```python
from baseline_profiler import argument, metric, profile

argument("workers", 4)

@profile
def process_batch():
    total = sum(range(1000))
    metric("items", 1000, unit="items")
    return total

process_batch()
```

Run this script with `prof python` to combine these regions with sampling. Standalone SDK use saves `prof-run.json` at normal shutdown. Existing output files are never overwritten. Add `--no-source` to omit source bodies. Review all recorded values before sharing.

The project is in alpha. Linux NVIDIA collection has fixture tests. Physical GPU validation and a general overhead study remain outstanding. The Python recorder uses standard interpreter hooks. Read the [capture guide](https://iamtatsuki05.github.io/baseline-profiler/docs/capture.html) for its boundaries.
