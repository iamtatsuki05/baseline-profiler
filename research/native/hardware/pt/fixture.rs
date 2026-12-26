use std::hint::black_box;

#[no_mangle]
#[inline(never)]
pub extern "C" fn pt_direct(x: u64) -> u64 {
    black_box(x.wrapping_add(1))
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn pt_indirect(x: u64) -> u64 {
    black_box(x.wrapping_add(2))
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn pt_recurse(depth: u64) -> u64 {
    if black_box(depth) == 0 {
        black_box(1)
    } else {
        black_box(pt_recurse(depth - 1).wrapping_add(1))
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn pt_region() -> u64 {
    let direct = black_box(pt_direct(10));
    let indirect: extern "C" fn(u64) -> u64 = black_box(pt_indirect);
    let indirect = black_box(indirect(direct));
    black_box(indirect.wrapping_add(pt_recurse(3)))
}

#[cfg(not(stamped))]
fn main() {
    println!("{}", black_box(pt_region()));
}

#[cfg(stamped)]
include!("brackets.rs");
