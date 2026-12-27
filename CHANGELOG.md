# Changelog

Notable changes to Baseline Profiler, the `prof` command, the browser, and the documentation. Unreleased entries describe changes in the source tree awaiting publication.

## Unreleased

The [0.1.0 release preview](docs/release-notes.md) describes the first planned distribution.

### Added

- [Explicit run metadata](docs/capture.md#explicit-experiment-metadata) for Python and Rust, export round trips, workspace summary pages, and on-demand run details.
- [GPU observation status](docs/monitor.md), recovery after transient query failures, and keyboard navigation of dense charts.
- [Measured span totals alongside Python samples](docs/inspect.md), separate sample and task outcome counts, and hotspot sorting in the viewer and CLI.
- Whole-run Python and opt-in Rust SDK summaries with source-linked Hotspots.
- Continuous [Cargo capture](docs/rust.md) for native calls in Rust projects and compiled dependencies without SDK annotations. Captures include whole-run function totals, a bounded timeline, and retention of slow calls.
- Cargo preflight checks for configured toolchains and runners, plus queue wait metrics.
- Adjustable workspace import limits and bounded monitoring through shutdown.
- An independent [Rust SDK](docs/rust.md) for nested synchronous spans, typed arguments, scalar metrics, and optional source snapshots. Optional function instrumentation covers module trees. Executor-independent future tracking supports task inspection in the CLI and browser.
- A native Python wheel containing the SDK, Rust CLI, and embedded web viewer, plus a source distribution with the compiled frontend.
- A [project page](https://iamtatsuki05.github.io/baseline-profiler/) with a source-linked trace, three recorded examples, the offline viewer, and documentation.
- Linux and macOS distribution build workflows, plus a separate manual TestPyPI and PyPI workflow.
- Local JSON inspection in the browser, with run comparison, profiles, source locations, system series, and question-answering candidate replay.
- Run and profile JSON formats shared by Python capture, terminal inspection, and the browser.
- Project-scoped API keys and the v2 workspace API for projects, groups, runs, keys, and shares.
- An explicit workspace migration command that preserves existing run IDs and share snapshots.
- A question-answering example with recorded inference on authored text. Prefix replay uses saved scores and does not estimate runtime for unmeasured selections.
- English documentation, a Japanese README and quick start, and local documentation build and link checks.

### Changed

- Hotspots defaults to self time for complete timed summaries and count for sampled frames. Use `--sort inclusive` for the previous timed ranking. Typed run filters and small values now retain their meaning in the viewer.
- Confirmation plans check context and interval feasibility before proposing work. A gain exactly on the threshold is no longer a candidate.
- On Apple silicon, Rust capture stores the initial thread ID once and reuses one of the eight queues for that thread. On macOS, the runner now streams all recorded addresses through one `atos` process. See the [boundary measurements](research/native/hardware/README.md) and [symbol checks](research/native/hardware/resolve/README.md).
- Rust tracing now keeps clock conversion off the normal hook path, separates writers across eight queues and reuses Cargo builds without recompiling the probe. The queue mapping grows from about 1.5 MiB to 6 MiB. See the [native benchmark](research/native/README.md).
- Bun 1.5.0 manages the Vite frontend and runs its builds and browser checks. Vitest runs on Node.js 24.
- Package metadata now lives at the repository root. Use the root build in place of installing the former SDK-only subdirectory.
- The Rust server embeds the production Vite build. Build `web/` before compiling the Rust binary.
- Profile and evidence fields remain private and are excluded from public result snapshots.

### Fixed

- Python metric thinning now preserves the latest value without inflating event loss or hiding self time. A source lookup finishing during shutdown can no longer change the source list.
- Workspace reads can proceed during a pending write. After an import succeeds, a failed list refresh prompts a reload and closes the registration form.
- The viewer preserves the selected call and zoom between **Profile** and **System** on the same run. Decoded measurements use the same numeric range as local JSON imports.
- Concurrent Python startup, deferred imports after filename cache eviction and cached decorators preserve measured calls.
- Rust captures now distinguish sequential workers when the OS reuses an identifier. Rust SDKs retain the correct parents across nested recorders and when the event budget is full.
