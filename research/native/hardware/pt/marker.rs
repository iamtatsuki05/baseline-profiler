//! Built into the fixed single-thread fixture only. No storage shared with prof.
#![no_std]

unsafe extern "C" {
    fn clock_gettime(clock: i32, stamp: *mut [i64; 2]) -> i32;
    fn abort() -> !;
}

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __sanitizer_cov_trace_pc_entry() {
    core::arch::naked_asm!("mov rdi, [rsp]", "jmp {enter}", enter = sym enter);
}

extern "C" fn enter(ip: u64) {
    if ip <= 1 {
        unsafe { abort() }
    }
    record(ip - 1);
}

#[unsafe(no_mangle)]
pub extern "C" fn __sanitizer_cov_trace_pc_exit() {
    record(0);
}

#[inline(always)]
fn record(pc: u64) {
    const MARK: u64 = 1 << 63;
    let mut stamp = [0; 2];
    if unsafe { clock_gettime(1, &mut stamp) } != 0 || pc >= MARK {
        unsafe { abort() }
    }
    let [seconds, nanos] = stamp;
    if seconds < 0 || !(0..1_000_000_000).contains(&nanos) {
        unsafe { abort() }
    }
    let Some(ns) = seconds
        .checked_mul(1_000_000_000)
        .and_then(|v| v.checked_add(nanos))
    else {
        unsafe { abort() }
    };
    let tag = pc | MARK;
    #[cfg(ptw)]
    unsafe {
        core::arch::asm!(
            "ptwrite {tag}",
            "ptwrite {time}",
            tag = in(reg) tag,
            time = in(reg) ns,
            options(nostack, preserves_flags)
        );
    }
    #[cfg(not(ptw))]
    unsafe {
        unsafe extern "C" {
            fn write(fd: i32, data: *const u8, count: usize) -> isize;
        }
        // The control uses the same two words in a private pipe. A short write
        // or an unexpected diagnostic must never count as a complete trace.
        if write(2, [tag, ns as u64].as_ptr().cast(), 16) != 16 {
            abort();
        }
    }
}
