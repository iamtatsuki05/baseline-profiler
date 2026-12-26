//! Paired microbenchmark, excluding finalization and disk writes.
use baseline_profiler::Recorder;
use baseline_profiler_macros::profile;
use std::hint::black_box;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Instant;

const CALLS: u64 = 10_000;

#[inline(never)]
fn plain(i: u64) -> u64 {
    (i..i + 256).map(black_box).sum()
}

#[profile]
#[inline(never)]
fn automatic(i: u64) -> u64 {
    (i..i + 256).map(black_box).sum()
}

async fn one_yield() -> u64 {
    let mut first = true;
    std::future::poll_fn(|ctx| {
        if first {
            first = false;
            ctx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(black_box(42))
        }
    })
    .await
}

fn poll_pair(future: impl Future<Output = u64>) -> u64 {
    let mut task = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    assert!(task.as_mut().poll(&mut cx).is_pending());
    let Poll::Ready(result) = task.poll(&mut cx) else {
        panic!()
    };
    result
}

fn measure(mode: &str) -> (u64, u128) {
    let run = Recorder::new("benchmark").unwrap();
    let start = Instant::now();
    let total = match mode {
        "plain" => (0..CALLS).map(plain).sum(),
        "inactive" => (0..CALLS).map(automatic).sum(),
        "active" => run.scope(|| (0..CALLS).map(automatic).sum()),
        "future" => (0..CALLS / 2).map(|_| poll_pair(one_yield())).sum(),
        "tracked" => (0..CALLS / 2)
            .map(|_| poll_pair(run.task("task", one_yield()).unwrap()))
            .sum(),
        _ => unreachable!(),
    };
    let duration = start.elapsed().as_nanos();
    if matches!(mode, "active" | "tracked") {
        let result = serde_json::to_value(run.finish().unwrap()).unwrap();
        assert_eq!(
            result["profile"]["events"].as_array().unwrap().len(),
            CALLS as usize
        );
        assert_eq!(result["profile"]["dropped"], 0);
    }
    (total, duration)
}
fn main() {
    let modes = ["plain", "inactive", "active", "future", "tracked"];
    println!("pair,plain_ns,inactive_ns,active_ns,future_ns,tracked_ns");
    for round in 0..34 {
        let mut values = [(0, 0); 5];
        for i in 0..5 {
            let index = if round % 2 == 0 { i } else { 4 - i };
            values[index] = measure(modes[index]);
        }
        assert_eq!(values[0].0, values[1].0);
        assert_eq!(values[0].0, values[2].0);
        assert_eq!(values[3].0, values[4].0);
        if round >= 4 {
            print!("{}", round - 3);
            for (_, duration) in values {
                print!(",{duration}");
            }
            println!();
        }
    }
}
