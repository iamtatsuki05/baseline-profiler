//! Diagnostic hook bodies only. These callbacks never create a profile.
#![no_std]

use core::hint::black_box;

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __sanitizer_cov_trace_pc_entry() {
    core::arch::naked_asm!(".p2align 6", "mov rdi, [rsp]", "jmp {inner}", inner = sym enter);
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
    #[cfg(control = "rdtsc")]
    black_box(unsafe { core::arch::x86_64::_rdtsc() });
    #[cfg(any(control = "rdtscp", control = "ordered"))]
    {
        let mut aux = 0;
        let ticks = unsafe { core::arch::x86_64::__rdtscp(&mut aux) };
        #[cfg(control = "ordered")]
        unsafe {
            core::arch::x86_64::_mm_lfence()
        };
        black_box(ticks);
        black_box(aux);
    }
    #[cfg(control = "osclock")]
    {
        unsafe extern "C" {
            fn clock_gettime(id: i32, ts: *mut [i64; 2]) -> i32;
        }
        let mut ts = core::mem::MaybeUninit::uninit();
        if unsafe { clock_gettime(1, ts.as_mut_ptr()) } != 0 {
            unsafe { core::arch::asm!("ud2", options(noreturn)) };
        }
        // A successful CLOCK_MONOTONIC read initializes the entire timespec.
        let [s, ns] = unsafe { ts.assume_init() };
        black_box((s as u64) * 1_000_000_000 + ns as u64);
    }
}
