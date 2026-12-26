# Baseline Profiler for Rust

Record synchronous Rust operations and open the resulting JSON in the
[offline viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html)
or with the separate [prof CLI](https://github.com/iamtatsuki05/baseline-profiler).
Building the recorder requires only Rust and Cargo.

```rust,no_run
use baseline_profiler::Recorder;

fn main() -> std::io::Result<()> {
    let run = Recorder::new("daily-report")?;
    run.argument("batch_size", 32)?;
    let rows = [12, 7, 23];
    let total: i32 = {
        let _span = run.span("summarize")?;
        rows.iter().sum()
    };
    run.metric("rows", rows.len())?;
    run.metric("total", total)?;
    run.finish()?.save_new("run.json")
}
```

Keep the guard in a named variable. Each guard closes when it leaves scope.
Use one recorder for a single synchronous call tree. Do not hold a guard across
an await point. The times are elapsed wall times, including waits and recording
overhead. This crate does not sample functions or collect hardware counters.

A recording contains call-site file labels and line numbers. Source text is
opt-in. Review source, names and values before sharing. The example under
`examples/report.rs` shows how to attach a known file at compile time.
