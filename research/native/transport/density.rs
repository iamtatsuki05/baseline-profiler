use std::{hint::black_box, time::Instant};
#[inline(never)]
fn leaf(i: u64) -> u64 {
    black_box(i).wrapping_mul(3).wrapping_add(1)
}
fn main() {
    let n: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let start = Instant::now();
    let result = (0..n).map(leaf).sum::<u64>();
    let elapsed = start.elapsed().as_nanos();
    assert_eq!(result, n * (3 * n - 1) / 2);
    println!("{result} {elapsed}");
}
