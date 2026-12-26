use std::{hint::black_box, time::Instant};
#[inline(never)]
fn work(i: u64) -> u64 {
    (i..i + 256).map(black_box).sum()
}
#[inline(never)]
fn halfway(x: u64) -> u64 {
    black_box(x)
}
#[inline(never)]
fn finalize(x: u64) -> u64 {
    black_box(x ^ 0x55)
}
fn main() {
    let n: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let start = Instant::now();
    let sum = halfway((0..n / 2).map(work).sum::<u64>()) + (n / 2..n).map(work).sum::<u64>();
    println!("{} {}", finalize(sum), start.elapsed().as_nanos());
}
