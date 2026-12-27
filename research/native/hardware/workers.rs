use std::{hint::black_box, sync::Barrier, thread, time::Instant};

const CALLS: usize = 1 << 20;

#[inline(never)]
fn leaf(value: u64) -> u64 {
    black_box(value * 3 + 1)
}

#[inline(never)]
fn worker(first: usize, count: usize, ready: &Barrier) -> u64 {
    ready.wait();
    (first..first + count).map(|i| leaf(i as u64)).sum()
}

fn main() {
    let workers = std::env::args().nth(1).unwrap().parse::<usize>().unwrap();
    assert!(matches!(workers, 1 | 4 | 8 | 16 | 64));
    let each = CALLS / workers;
    let ready = &Barrier::new(workers);
    let start = Instant::now();
    let result = thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|i| scope.spawn(move || worker(i * each, each, ready)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum::<u64>()
    });
    println!("{} {}", result, start.elapsed().as_nanos());
}
