// This file is part of the fixed, single-thread Intel PT fixture.
#[inline(always)]
fn now_ns() -> u64 {
    unsafe extern "C" {
        fn clock_gettime(clock: i32, stamp: *mut [i64; 2]) -> i32;
    }
    let mut stamp = [0; 2];
    assert_eq!(unsafe { clock_gettime(1, &mut stamp) }, 0);
    stamp[0] as u64 * 1_000_000_000 + stamp[1] as u64
}

#[no_mangle]
#[inline(never)]
pub fn pt_timed() -> (u64, u64, u64) {
    let first = now_ns();
    let result = black_box(pt_region());
    (first, now_ns(), result)
}

fn main() {
    for _ in 0..64 {
        let outer = now_ns();
        let (first, last, value) = black_box(pt_timed());
        let end = now_ns();
        assert_eq!(value, 17);
        println!("{outer} {first} {last} {end} {value}");
    }
}
