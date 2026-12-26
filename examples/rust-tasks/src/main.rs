use baseline_profiler::{Recorder, track_task};
use baseline_profiler_macros::profile;

#[profile]
mod pipeline {
    pub async fn load(offset: u32) -> u32 {
        tokio::time::sleep(std::time::Duration::from_millis(12)).await;
        sum(offset)
    }

    fn sum(offset: u32) -> u32 {
        (offset..offset + 32).sum()
    }

    pub fn combine(left: u32, right: u32) -> u32 {
        left + right
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let run = Recorder::new("async-report")?;
    run.source(include_str!("main.rs"))?;
    let result = run
        .task("report", async {
            let left = tokio::spawn(track_task("left", pipeline::load(1)));
            let right = tokio::spawn(track_task("right", pipeline::load(33)));
            Ok::<_, tokio::task::JoinError>(pipeline::combine(left.await?, right.await?))
        })?
        .await?;
    run.metric("total", result)?;
    run.finish()?.save_new("tasks.json")?;
    println!("total={result}");
    Ok(())
}
