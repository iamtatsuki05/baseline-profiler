use std::hint::black_box;
use std::time::Instant;
unsafe extern "C" {
    fn sched_getaffinity(pid: i32, len: usize, mask: *mut u64) -> i32;
    fn sched_setaffinity(pid: i32, len: usize, mask: *const u64) -> i32;
}
#[inline(never)]
fn timed(mask: &[u64; 16], migrate: bool, i: usize) -> (u128, usize) {
    let start = Instant::now();
    if migrate {
        assert_eq!(unsafe { sched_setaffinity(0, 128, mask.as_ptr()) }, 0);
    }
    let v = (i..i + 256).map(black_box).sum::<usize>();
    (start.elapsed().as_nanos(), v)
}
fn main() {
    let mut allowed = [0; 16];
    assert_eq!(
        unsafe { sched_getaffinity(0, 128, allowed.as_mut_ptr()) },
        0
    );
    let mut masks = Vec::new();
    for n in 0..1024 {
        if allowed[n / 64] & (1u64 << (n % 64)) != 0 {
            let mut m = [0u64; 16];
            m[n / 64] = 1u64 << (n % 64);
            masks.push(m);
        }
    }
    assert!(masks.len() > 1);
    let mut pairs = Vec::with_capacity(30000);
    let mut total = 0;
    assert_eq!(unsafe { sched_setaffinity(0, 128, masks[0].as_ptr()) }, 0);
    for i in 0..30_000 {
        let mask = &masks[((i + 1) / 2) % masks.len()];
        let outer = Instant::now();
        let (inner, v) = timed(mask, i % 2 == 1, i);
        let elapsed = outer.elapsed().as_nanos();
        pairs.push((inner, elapsed));
        total += v;
    }
    assert_eq!(total, (0..30000usize).map(|i| i * 256 + 255 * 128).sum());
    for (inner, outer) in pairs {
        println!("{inner} {outer}");
    }
}
