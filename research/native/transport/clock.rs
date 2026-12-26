use std::{
    ffi::{c_int, c_void},
    hint::black_box,
    time::Instant,
};

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
compile_error!("This diagnostic needs Linux x86-64 with glibc");
const CLOCK_MONOTONIC: c_int = 1;
const RTLD_NOLOAD: c_int = 4;
const RTLD_NOW: c_int = 2;

type Clock = unsafe extern "C" fn(c_int, *mut [i64; 2]) -> i32;
unsafe extern "C" {
    fn dlopen(name: *const u8, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
    fn clock_gettime(id: i32, t: *mut [i64; 2]) -> i32;
}

fn ns(f: Clock) -> u64 {
    let mut ts = std::mem::MaybeUninit::uninit();
    assert_eq!(unsafe { f(CLOCK_MONOTONIC, ts.as_mut_ptr()) }, 0);
    // Both clock implementations initialize the timespec on success.
    let [s, n] = unsafe { ts.assume_init() };
    s as u64 * 1_000_000_000 + n as u64
}

fn main() {
    let h = unsafe { dlopen(c"linux-vdso.so.1".as_ptr().cast(), RTLD_NOLOAD | RTLD_NOW) };
    assert!(!h.is_null());
    let p = unsafe { dlsym(h, c"__vdso_clock_gettime".as_ptr().cast()) };
    assert!(!p.is_null());
    // On Linux x86-64 this vDSO symbol has the clock_gettime ABI.
    let vdso = unsafe { std::mem::transmute::<*mut c_void, Clock>(p) };
    let sys: Clock = clock_gettime;
    for _ in 0..100_000 {
        let a = ns(sys);
        let b = ns(vdso);
        let c = ns(sys);
        assert!(a <= b && b <= c);
    }
    println!("round,libc_ns,vdso_ns");
    for i in 0..16 {
        let mut out = [0; 2];
        for j in [i % 2, 1 - i % 2] {
            let f = [sys, vdso][j];
            let t = Instant::now();
            for _ in 0..2_000_000 {
                black_box(ns(f));
            }
            out[j] = t.elapsed().as_nanos();
        }
        if i > 0 {
            println!("{i},{},{}", out[0], out[1]);
        }
    }
}
