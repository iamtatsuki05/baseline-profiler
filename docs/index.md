# Baseline Profiler

[Project](https://iamtatsuki05.github.io/baseline-profiler/) · [Live examples](https://iamtatsuki05.github.io/baseline-profiler/demo/) · [Release notes](release-notes.md)

Baseline Profiler connects run metrics, recorded execution, source locations, and input-level evidence. Use the browser to explore a run and `prof` to work with the same records from a terminal.

## Start here

Follow the [quick start](quickstart.md) to build the app and open a run without an account. The [Japanese quick start](quickstart.ja.md) follows the same steps.

The [browser guide](web.md) explains the views and selection controls. The [CLI and server guide](cli-server.md) covers persistent workspaces, authentication, imports, and sharing.

## Record and investigate

- [Capture a Python program](capture.md).
- [Record a Rust program](rust.md).
- [Inspect a saved profile](inspect.md).
- [Record system measurements](monitor.md).
- [Connect application code](integrations.md).
- [Work with an agent](agent.md).

A profile explains what the recorder observed. Use separate, comparable measurements to decide whether a change improves performance. Missing data and a zero measurement have different meanings.

## Understand the records

The [run format](data-format.md) describes the JSON shared by producers and readers. The [architecture](architecture.md) explains the local-file and server paths, including the boundary around public shares.

The [roadmap](roadmap.md) describes planned work and the evidence required before broader performance or compatibility claims.
