# Baseline Profiler

[Project](https://iamtatsuki05.github.io/baseline-profiler/) · [Live examples](https://iamtatsuki05.github.io/baseline-profiler/demo/) · [Release notes](release-notes.md)

Record Python and Rust calls, jump to their source, and compare run metrics. The browser, the `prof` command and an agent can inspect the same JSON file.

## Start here

- **Try it in the browser.** Open the [batch demo](https://iamtatsuki05.github.io/baseline-profiler/demo/) and select `make_csv`.
- **Record your own run.** Follow the [quick start](quickstart.md) or [日本語クイックスタート](quickstart.ja.md). For PowerShell, see [Windows](windows.md).

Version 0.1.0 is in preparation. Use the source build until the packages are published.

## Record and investigate

| Task | Guide |
| --- | --- |
| Capture a program | [Python](capture.md) · [Rust and Cargo](rust.md) |
| Relate calls to CPU, memory, I/O or GPU measurements | [System monitoring](monitor.md) |
| Find a slow call and its source | [Browser](web.md) · [Terminal](inspect.md) |
| Compare arguments and check a speedup | [Agent workflow](agent.md) |
| Estimate tracing cost and plan a large capture | [Performance measurements](performance.md) |
| Organize runs and share selected fields | [Server commands](cli-server.md) · [Integrations](integrations.md) |

Use separate unprofiled runs to judge speed changes. Treat a missing measurement as unknown.

## Understand the records

The [data format](data-format.md) defines the fields. The [architecture](architecture.md) describes local files, private workspaces and public snapshots. See the [roadmap](roadmap.md) for open questions.
