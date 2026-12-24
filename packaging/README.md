# Baseline Profiler

Follow a performance result into the Python calls, captured code, and system measurements behind it. Compare recorded arguments and metrics in a local browser, or inspect the same evidence with the `prof` command.

[Project and demo](https://iamtatsuki05.github.io/baseline-profiler/) · [Documentation](https://iamtatsuki05.github.io/baseline-profiler/docs/) · [Source](https://github.com/iamtatsuki05/baseline-profiler)

## Install

This package contains the Rust `prof` executable, its built-in web interface, and the `baseline_profiler` Python SDK. It has no Python runtime dependencies. A matching wheel needs Python 3.9 or newer. Source package builds require Python 3.10 or newer, a Rust compiler and a C toolchain. The source distribution includes the compiled web interface.

During release preparation, install a locally built wheel with `python -m pip install /path/to/baseline_profiler-0.1.0-*.whl`. Index installation becomes available after publication.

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

Running this script with `prof python` combines these regions with sampling. Standalone SDK use saves `prof-run.json` at normal shutdown. Existing output files are never overwritten. Add `--no-source` when recording should omit source bodies, and review all recorded values before sharing.

The project is in alpha. Linux NVIDIA collection has fixture tests; physical GPU validation and a general low-overhead guarantee remain outstanding. The Python recorder uses standard interpreter hooks. Read the [capture guide](https://iamtatsuki05.github.io/baseline-profiler/docs/capture.html) for its boundaries.
