use baseline_profiler::Recorder;
use std::io;

fn main() -> io::Result<()> {
    let run = Recorder::new("daily-report")?;
    run.source(include_str!("report.rs"))?;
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
        {
            let _write = run.span("output")?;
            println!("total={total}");
        }
        run.metric("rows", rows.len())?;
    }
    run.metric("total", total)?;
    run.finish()?.save_new("run.json")
}
