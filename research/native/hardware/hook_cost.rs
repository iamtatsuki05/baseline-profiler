//! Isolate the price of boundary reads. No mode here produces a profile.
#![no_std]
use core::hint::black_box;

#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn __sanitizer_cov_trace_pc_entry() {
    #[cfg(target_arch = "x86_64")]
    core::arch::naked_asm!("mov rdi, [rsp]", "jmp {entry}", entry = sym enter);
    #[cfg(target_arch = "aarch64")]
    core::arch::naked_asm!("mov x0, x30", "b {entry}", entry = sym enter);
}

extern "C" fn enter(pc: usize) {
    point(pc.saturating_sub(1));
}

#[unsafe(no_mangle)]
pub extern "C" fn __sanitizer_cov_trace_pc_exit() {
    point(0);
}

#[inline(always)]
fn point(pc: usize) {
    black_box(pc);
    #[cfg(any(cost = "identity", cost = "both"))]
    {
        unsafe extern "C" {
            fn pthread_self() -> usize;
        }
        black_box(unsafe { pthread_self() });
    }
    #[cfg(all(any(cost = "stamp", cost = "both"), target_os = "macos"))]
    {
        unsafe extern "C" {
            fn mach_absolute_time() -> u64;
        }
        black_box(unsafe { mach_absolute_time() });
    }
    #[cfg(all(any(cost = "stamp", cost = "both"), target_os = "linux"))]
    {
        unsafe extern "C" {
            fn clock_gettime(id: i32, t: *mut [i64; 2]) -> i32;
            fn abort() -> !;
        }
        let mut t = core::mem::MaybeUninit::uninit();
        if unsafe { clock_gettime(1, t.as_mut_ptr()) } != 0 {
            unsafe { abort() }
        }
        let [s, ns] = unsafe { t.assume_init() };
        black_box(s as u64 * 1_000_000_000 + ns as u64);
    }
    #[cfg(all(cost = "ordered", target_arch = "x86_64"))]
    {
        let mut cpu = 0;
        let v = unsafe { core::arch::x86_64::__rdtscp(&mut cpu) };
        unsafe { core::arch::x86_64::_mm_lfence() };
        black_box((v, cpu));
    }
}
