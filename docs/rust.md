# Record a Rust program

Choose a capture method for your project. Open its recordings with the
[standalone viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html)
and CLI.

| Method | Source changes | Use it for |
| --- | --- | --- |
| [Cargo capture](#trace-a-cargo-project-without-editing-source) | None | Native function calls in an existing project. |
| [Rust SDK](#add-the-local-crate) | Add the local crate and recording calls. | Selected intervals, metrics, and arguments. |
| [Automatic SDK hooks](#trace-functions-and-async-tasks) | Enable `auto` and annotate functions or modules. | Function intervals and logical async task lifetimes. |

## Trace a Cargo project without editing source

Check the [toolchain requirements](#toolchain), then run the [built CLI](quickstart.md)
in your Cargo project. No profiler dependency is needed.
Use a new output path for each recording.

```sh
prof cargo run --release
prof view --input prof-run.json
prof hotspots --input prof-run.json --json
```

Cargo builds a native executable with entry and exit hooks in the target and its
source-built Rust dependencies. The first build creates a separate copy under
`prof/` in the Cargo target directory. Subsequent runs reuse that build.

Cargo can create or update its lockfile. Pass `--locked` after `run` to require
an existing lockfile. Recorded wall time covers the application process.
It excludes the build, symbol resolution, and report generation.

Put profiler options before `run`. Cargo accepts its own options after `run` and forwards everything after `--` to the application.

```sh
prof cargo --include-dependencies --output api.json \
  run --release --bin api -- --port 9000
prof cargo --no-source --no-system --max-events 5000 \
  --output small.json run --release
```

- Select **Profile** to open the captured Rust main function when available.
- In **Calls**, search for a crate or function, then use **Jump** for the nested interval.

Locations identify the function entry reported by the symbolizer. `<no line info>`
marks an unresolved location whose schema-required line value is a placeholder.

On macOS, a hook can survive when the compiler inlines its function into
a caller. The profiler assigns each recorded entry address to the innermost
frame reported by `atos`. It cannot recover calls whose hooks were removed.
When the linker merges identical code and `atos` cannot name a unique
function, `<deduplicated +0x…>` identifies the offset in that binary.

### Explicit experiment metadata

Add `--metadata experiment.json` before `run` to save typed arguments and the
comparison context. You can leave the program unchanged.

```sh
prof cargo --metadata experiment.json --output run.json run --release
```

Both capture commands use the same [metadata file contract](capture.md#explicit-experiment-metadata).
Invalid metadata fails before Cargo or the workload starts. No raw application
arguments or environment variables are inferred or saved as metadata.

### What the trace covers

- Hooks run on entry and exit of compiled functions, including very short calls and work on other threads. Optimized builds can inline, merge or eliminate functions. Precompiled libraries, C/C++ code, dynamic library internals, build scripts and subprocesses are outside the supported scope.
- A native trace follows threads. It cannot identify a suspended task across worker threads. Use the [Rust SDK](#trace-functions-and-async-tasks) for logical task IDs and time outside polls.
- **Hotspots** aggregates completed calls from startup through shutdown. Use the time and call counts there to rank work. **Timeline** and **Calls** show individual intervals within a separate detail budget.
- Calls incur overhead and the build can change generated code. Use normal release builds for speed comparisons. The application keeps its arguments and exit status. A program that stops before the first entry cannot yield a trace.

### Long runs

Use `prof hotspots --input prof-run.json --json` to inspect function totals.
Select a **Hotspots** row in the viewer to open its source, even if the timeline
no longer contains that call.

The default timeline budget is 20,000 calls. Set `--max-events` before `run` to choose 1 through 100,000.

When the run fits, every observed entry is retained. Otherwise the recorder keeps the first and latest intervals and thins blocks of calls in between. Mixed block indices reduce periodic bias. When the middle budget permits, it prioritizes the completed interval with the largest self time after the initial range. A budget of one keeps only the last entry.

These selections illustrate the call tree and are unsuitable for estimating frequency. Increasing the budget does not change what gets counted.

```sh
prof cargo --max-events 5000 --output long.json run --release
prof hotspots --input long.json --limit 30 --json
```

Check `capture_counts.lost_transitions` for actual recording loss and `incomplete_calls` for open calls at shutdown. A nonzero `profile.dropped` can also reflect timeline compaction. See [recording fields](data-format.md#whole-run-function-totals).

For memory use, backpressure and the cost of tracing, see [recorder details](#recorder-details).

### Source and privacy

Function labels and available line numbers include dependencies by default. Snapshots cover observed Rust files in the workspace, including local dependencies under that root. Use `--include-dependencies` to include observed Rust source from the local Cargo registry too.

Snapshots are limited to 128 KiB per file and 512 KiB total. `--no-source` omits all bodies. Review snapshots before sharing. The CLI stores the result locally and refuses to overwrite an existing recording.

The [server profile limit](cli-server.md#import-sizes) defaults to 4 MiB. A large function summary alone can exceed this limit. Use the offline viewer for such recordings. The inspection CLI accepts files up to 64 MiB.

### Toolchain

Use Rust 1.100.1 with LLVM 23 as tested here. The [additional LLVM passes](https://doc.rust-lang.org/rustc/codegen-options/index.html#passes) used for tracing depend on the compiler version. Other toolchains may reject these flags.

If `rustc` rejects `-sanitizer-coverage-trace-pc-entry-exit`, run `rustc -vV`
in the target project and check the LLVM version. With rustup and Rust
1.100.1 installed, you can select it for a single command in a POSIX shell.

```sh
RUSTUP_TOOLCHAIN=1.100.1 prof cargo run --release
```

The command checks inherited Cargo settings and rejects unsupported compiler, wrapper, runner and target overrides. It manages the host target, target directory, compiler wrapper and [Cargo runner](https://doc.rust-lang.org/cargo/reference/config.html#targettuplerunner). Use a native project without custom wrappers, runners or cross compilation.

- macOS needs Xcode Command Line Tools with [`atos -i -d`](https://man.freebsd.org/cgi/man.cgi?apropos=0&manpath=macOS+13.6.5&query=atos&sektion=1) support. The runner starts `atos` during execution and sends the recorded addresses through one pipe after capture.
- Linux GNU needs binutils with `addr2line` and `readelf`.
- Windows x64 MSVC requires `llvm-symbolizer` on PATH and a project whose selected profile already uses `panic = "abort"`. The LLVM pass does not support MSVC unwinding. The profiler does not change panic behavior.

## Add the local crate

Version 0.1.0 is a preview. The package is not yet published to crates.io. From your application's directory, point Cargo to the SDK in a neighboring checkout.

```sh
cargo add --path ../baseline-profiler/crates/baseline-profiler
```

The package name uses a hyphen. Rust imports use an underscore. The SDK does not depend on the CLI, its frontend build, Python, or a running server.

## Record nested operations

Save this example as `src/main.rs` in a new application, then run `cargo run`.

```rust
use baseline_profiler::Recorder;

fn main() -> std::io::Result<()> {
    let run = Recorder::new("daily-report")?;
    run.argument("batch_size", 32)?;
    let total;
    {
        let _report = run.span("report")?;
        let rows = {
            let _read = run.span("read")?;
            (1..=32).collect::<Vec<u32>>()
        };
        total = {
            let _sum = run.span("summarize")?;
            rows.iter().sum::<u32>()
        };
        run.metric("rows", rows.len())?;
    }
    run.metric("total", total)?;
    run.finish()?.save_new("run.json")
}
```

- Keep the returned guard in a named variable. `let _ = run.span("read")?;` drops it immediately.
- Close nested guards in reverse order.
- Do not hold a span guard across `.await`.

The default recorder uses one logical thread and measures elapsed wall time,
including waits and instrumentation.

### Attach source

Call `run.source(include_str!("main.rs"))?;` once in a file to embed its contents
in the binary and recording. By default, only compiler-provided file labels and
line numbers are recorded.

Absolute paths and parent-relative paths are reduced to the filename. Distinct
files that reduce to the same label produce an error. Review explicitly supplied
source, arguments, and metrics before sharing.

## Inspect the result

Import `run.json` into the viewer or use the [separately built CLI](quickstart.md).

```sh
prof hotspots --input run.json --json
prof explain --input run.json --event 2 --json
prof view --input run.json
```

In this example event 2 is `summarize`, nested under `report`. The run contains 32 rows and a total of 528. `save_new` refuses to overwrite a file. Use another output path for subsequent runs. For other destinations, pass a writer to `recording.write_to(writer)`.

## Recording limits

- With `Recorder::new`, each run can contain 20,000 explicit spans, 64 distinct arguments and 63 application metrics. Additional entries return errors. Propagate these errors to avoid presenting a partial measurement.
- Arguments are set once. Repeated metric names retain the latest scalar value. `wall_time_s` measures the run from recorder creation to finalization, excluding JSON output.
- Numeric values must be finite with magnitude at most 9,007,199,254,740,991. Elapsed nanoseconds must fit the same range.
- Source bodies and event names consume memory. Keep profiles within the [workspace import limits](data-format.md) when registering them with a server.
- The default SDK records only the intervals you mark. It does not infer unobserved calls or collect system counters. Use separate runs without instrumentation when evaluating speed.

## Trace functions and async tasks

[Open a recorded Rust task tree](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=rust). Choose **First poll** to jump to the corresponding interval and source. The task ID in the event detail opens the task again.

Run the [Tokio example](https://github.com/iamtatsuki05/baseline-profiler/tree/main/examples/rust-tasks) from the repository root. Choose a directory with no existing `tasks.json`.

```sh
cargo run --release --locked --manifest-path examples/rust-tasks/Cargo.toml
prof tasks --input tasks.json --json
prof tasks --input tasks.json --task 1 --json
prof view --input tasks.json
```

Two workers load different ranges and return a combined total of 2,080. The recorder tracks the root, both spawned workers and their two nested `load` futures. The synchronous `sum` and `combine` functions appear on the timeline. Worker thread IDs, poll counts and durations may differ across runs.

### Enable automatic instrumentation

The default recorder remains synchronous. The `auto` feature adds runtime-independent future tracking. To instrument ordinary functions too, add the companion procedural macro. The following assumes a neighboring checkout.

```sh
cargo add --path ../baseline-profiler/crates/baseline-profiler \
  --features auto
cargo add --path ../baseline-profiler/crates/baseline-profiler-macros
```

Apply one attribute to a module, then activate recording for the desired part of the program. The macro instruments the bodies of functions, methods, trait defaults and nested modules. Use `#[profile(skip)]` to exclude high-frequency helpers.

```rust
use baseline_profiler::Recorder;
use baseline_profiler_macros::profile;

#[profile]
mod report {
    pub fn build() -> u64 {
        subtotal() * 2
    }

    fn subtotal() -> u64 {
        (1..=32).sum()
    }
}

fn main() -> std::io::Result<()> {
    let run = Recorder::new("report")?;
    let value = run.scope(report::build);
    run.metric("total", value)?;
    run.finish()?.save_new("report.json")
}
```

#### Instrument a file tree

Replace the entry module declaration `mod report;` with the following to instrument
a file tree. One invocation walks ordinary child modules on disk, including
`child.rs` and `child/mod.rs`, without per-function attributes.

```rust
mod report {
    baseline_profiler_macros::profile_file!("src/report.rs");
}
```

Paths are relative to the consuming crate. To include a known file in the source pane, call `run.source_named("src/report.rs", include_str!("report.rs"))?;` from `src/main.rs`. Supply each file explicitly. The default stores a file label and line number. The macro records the function definition line. Explicit spans record the call site.

#### Instrumentation limits

The compile-time transformation covers ordinary function bodies in the selected
source tree. It excludes dependencies, external binaries, closures, other macros'
generated functions, and `const fn`.

For conditional external modules, file-level attributes, or location-dependent
macros, see the [macro limits](https://github.com/iamtatsuki05/baseline-profiler/tree/main/crates/baseline-profiler-macros).
To remove the inactive hook from a normal build, apply the attribute with your
application's `cfg_attr`. Gate the profiling entry point with the same feature.

### Track an async entry point

Use `run.task` for a root future. Its owned wrapper stays movable if the future
is `Send`. Use `track_task` **inside the active task** where work is handed to an
executor. This example uses a Tokio runtime, a recorder named `run`, and an
instrumented async `load` function.

```rust
let answer = run.task("request", async {
    tokio::spawn(baseline_profiler::track_task("worker", load())).await
})?.await?;
```

An awaited instrumented `async fn` uses its caller's active context automatically. A detached spawn on another thread needs the wrapper to preserve that relationship. An unwrapped spawn cannot inherit the thread-local context.

Wait for tracked tasks to finish or be dropped before calling `finish`. The recorder rejects a live future. Cancellation by dropping a pending wrapper is recorded, including wrappers dropped before their first poll. Panic reporting requires unwinding.

### Interpret time and cost

- **Elapsed** covers registration to completion, cancellation or unwind. For an annotated async function registration occurs on its first poll. An explicit wrapper starts when created.
- **In polls** sums elapsed time inside the future's polls, including nested work. **Outside polls** is the remainder, including scheduling, suspension and recorder overhead. Neither is a CPU or an I/O counter.
- Timeline intervals represent individual polls or synchronous calls. Repeated polls are not distinct task invocations. Parent and child times overlap. Use the Tasks tab for task counts and lifetimes.
- With `Recorder::new`, the recorder retains up to 20,000 tasks and 20,000 events independently. When the event budget fills, child tasks can still link to their parent and record their poll counts. The `dropped` counter counts omitted records. The automatic hook lets application code continue after reaching the limit. Use narrower scopes or skip hot functions for long jobs.
- No async runtime is linked by the recorder. The optional mode uses thread-local context and a shared lock for short recording updates. It never holds the lock while running a user function or polling a future. Very short functions and concurrent tasks can be sensitive to instrumentation.

Run the paired [microbenchmark](https://github.com/iamtatsuki05/baseline-profiler/blob/main/examples/rust-tasks/examples/overhead.rs) with `cargo run --release --locked --manifest-path examples/rust-tasks/Cargo.toml --example overhead`. It prints nanoseconds per trial for 10,000 calls and 5,000 two-poll futures, after four warmup rounds. It validates output equality and retained event counts. Serialization and file writes are excluded.

### Continuous SDK recording

Use `Recorder::continuous("name")?` to keep completed-call totals throughout a
long run. It works with manual spans and the optional automatic hooks. The
original `Recorder::new` preserves its explicit recording-limit errors.

Continuous recordings retain the first 5,000 and most recent 15,000 intervals.
Hotspots use `profile.summary` for totals after those individual intervals are
discarded. Missing parents are not retained as dangling references. Storage for
active frames and distinct functions depends on the workload.

With automatic async tracking, the same first and last detail budget applies to
task IDs. The recorder keeps lifetime counts across all tasks, including those
cancelled before their first poll. `profile.task_summary` contains `total_tasks`,
`completed`, `cancelled` and `panicked`. Polls are execution intervals. A
completed poll does not mean its task finished successfully. Only retained
task and parent IDs are linked. Finish or cancel all tracked tasks before
calling `finish`.

## Recorder details

### Memory and queue pressure

The recorder reserves about 6 MiB for eight shared queues of 32,768 transitions.
Threads have recording-local IDs and separate stacks, even when they share a
queue. A new thread gets a new ID if the operating system reuses a handle.
Linux x86-64 and macOS on Apple silicon dedicate one queue to the thread that
initializes the probe. The other seven serve the remaining threads.

Memory also depends on the number of distinct functions and threads, the depth of active stacks and the timeline budget.

A full queue slows producers until the reader catches up. The run metrics `native_queue_waits` and `native_queue_wait_ns` count waits and their total nanoseconds across producers. Exit timestamps are taken before waiting. A wait inside a child can still affect the parent's timing, and waits on multiple threads can overlap. Do not subtract the total from wall time.

If a full buffer stops draining for two seconds, the profiler stops collecting and reports a failed capture. The target can continue without waiting indefinitely.

### Timing and benchmark references

For repeat runs, keep the same path to `prof`. When comparing two builds,
set a separate `CARGO_TARGET_DIR` for each and warm both before timing.
[Cargo startup and function layout](https://github.com/iamtatsuki05/baseline-profiler/blob/main/research/scale/cargo.md)
can change the measured overhead even when call counts match.

On Linux, the recorder reads `CLOCK_MONOTONIC` at every instrumented boundary. When a queue is full on Linux x86-64, the producer briefly polls for progress after yielding before checking the stall deadline. This preserves the timestamps of individual calls.

The [clock study](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/native/clocks) compares hardware counters and the effect of reading a clock twice per call. The [per-CPU recalibration study](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/native/clocks/periodic) measured clock agreement on three Xeon models. Frequent updates improved agreement with the system clock. The million-call loop still exceeded 10% overhead.

The benchmark reports cover different workloads and timing boundaries.

- [Clock and queue benchmark](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/native/transport) compares full capture at different call rates.
- [Linux measurements](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/native/linux) include Cargo startup and symbol resolution.
- [Mac symbol resolution](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/native/hardware/resolve) compares batch and streaming lookups before inline frame support.
- [Native benchmark](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/native) covers source search, Markdown rendering, and a million-call loop.
- [Reader measurements](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/native/reader) separate target time from command latency on Linux and macOS.
- [GPT-2 benchmark](https://github.com/iamtatsuki05/baseline-profiler/tree/main/research/gpu/torch-2.15) covers Rust inference and training on a Linux GPU with PyTorch 2.15 and CUDA 13.2.
