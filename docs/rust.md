# Record a Rust program

Use the Rust SDK to time synchronous operations in your application. It records nested intervals, call sites, arguments and metrics. You only need Cargo and a Rust toolchain supporting edition 2024. The separate `prof` executable can inspect these recordings, and the [standalone viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html) opens them in a browser.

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

Keep the returned guard in a named variable. `let _ = run.span("read")?;` drops it immediately. Nested guards must close in reverse order. The audit trail records elapsed wall time, including waits and instrumentation. Avoid overlapping tasks and do not hold guards across `.await`. All events use one logical thread.

To attach the source for a file, call `run.source(include_str!("main.rs"))?;` once in that file. This embeds its contents in the binary and recording. By default only compiler-provided file labels and line numbers are recorded. Absolute paths and parent-relative paths are reduced to the filename. Distinct files that reduce to the same label produce an error. Review explicitly supplied source, arguments and metrics before sharing.

## Inspect the result

Import `run.json` into the viewer or use the [separately built CLI](quickstart.md).

```sh
prof hotspots --input run.json --json
prof explain --input run.json --event 2 --json
prof view --input run.json
```

In this example event 2 is `summarize`, nested under `report`. The run contains 32 rows and a total of 528. `save_new` refuses to overwrite a file. Use another output path for subsequent runs. For other destinations, pass a writer to `recording.write_to(writer)`.

## Recording limits

- Each run can contain 20,000 explicit spans, 64 distinct arguments and 63 application metrics. Additional entries return errors. Propagate these errors to avoid presenting a partial measurement.
- Arguments are set once. Repeated metric names retain the latest scalar value. `wall_time_s` measures the run from recorder creation to finalization, excluding JSON output.
- Numeric values must be finite with magnitude at most 9,007,199,254,740,991. Elapsed nanoseconds must fit the same range.
- Source bodies and event names consume memory. Keep profiles within the [workspace import limits](data-format.md) when registering them with a server.
- This SDK records only the intervals you mark. It does not infer unobserved calls or collect system counters. Use separate runs without instrumentation when evaluating speed.
