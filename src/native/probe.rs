#![no_std]

use core::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicPtr, AtomicU8, AtomicU64, Ordering},
};

// The runner reads the mapping only after the process exits. Windows ExitProcess
// can bypass CRT exit handlers, so there is no deferred flush to lose.
const LIMIT: usize = 40_000;
#[repr(C)]
struct Log {
    magic: AtomicU64,
    base: AtomicU64,
    next: AtomicU64,
    rows: [[AtomicU64; 3]; LIMIT],
}
const BYTES: usize = core::mem::size_of::<Log>();
const OFF: u8 = 0;
const INITIALIZING: u8 = 1;
const RUNNING: u8 = 2;
const STOPPED: u8 = 3;
static STATE: AtomicU8 = AtomicU8::new(OFF);
static LOG: AtomicPtr<Log> = AtomicPtr::new(ptr::null_mut());

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __sanitizer_cov_trace_pc_entry() {
    core::arch::naked_asm!("mov x0, x30", "b {record}", record = sym record_entry);
}

#[cfg(all(target_arch = "x86_64", not(windows)))]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __sanitizer_cov_trace_pc_entry() {
    core::arch::naked_asm!("mov rdi, [rsp]", "jmp {record}", record = sym record_entry);
}

#[cfg(all(target_arch = "x86_64", windows))]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __sanitizer_cov_trace_pc_entry() {
    core::arch::naked_asm!("mov rcx, [rsp]", "jmp {record}", record = sym record_entry);
}

#[unsafe(no_mangle)]
pub extern "C" fn __sanitizer_cov_trace_pc_exit() {
    record(0);
}

extern "C" fn record_entry(pc: usize) {
    record(pc.saturating_sub(1) as u64);
}

fn record(pc: u64) {
    if STATE.load(Ordering::Acquire) != RUNNING && !initialize() {
        return;
    }
    // RUNNING publishes the page-aligned mapping, kept until process teardown.
    let log = unsafe { &*LOG.load(Ordering::Relaxed) };
    let index = log.next.fetch_add(1, Ordering::Relaxed) as usize;
    if let Some(slot) = log.rows.get(index)
        && let Some(stamp) = platform::time()
    {
        slot[1].store(platform::thread(), Ordering::Relaxed);
        slot[2].store(pc, Ordering::Relaxed);
        // A process may stop between reserving and filling a slot.
        slot[0].store(stamp, Ordering::Release);
    }
}

#[cold]
fn initialize() -> bool {
    match STATE.compare_exchange(OFF, INITIALIZING, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => (),
        Err(INITIALIZING) => {
            // A reentrant hook cannot wait for itself. Reject a partial start
            // instead of pairing a missing entry with another function's exit.
            return STATE.compare_exchange(
                INITIALIZING,
                STOPPED,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) == Err(RUNNING);
        }
        Err(state) => return state == RUNNING,
    }
    let raw = platform::map();
    if raw.is_null() || !platform::clock_init() {
        STATE.store(STOPPED, Ordering::Release);
        return false;
    }
    let log = unsafe { &*raw };
    log.magic.store(0x50524f4632, Ordering::Relaxed);
    log.base.store(platform::image_base(), Ordering::Relaxed);
    log.next.store(0, Ordering::Relaxed);
    LOG.store(raw, Ordering::Relaxed);
    if STATE
        .compare_exchange(INITIALIZING, RUNNING, Ordering::Release, Ordering::Relaxed)
        .is_err()
    {
        log.magic.store(0, Ordering::Release);
        return false;
    }
    true
}

#[cfg(unix)]
mod platform {
    use super::*;
    use core::ffi::{c_char, c_int};
    unsafe extern "C" {
        fn getenv(name: *const c_char) -> *mut c_char;
        fn open(path: *const c_char, flags: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
        fn ftruncate(fd: c_int, size: i64) -> c_int;
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            offset: i64,
        ) -> *mut c_void;
        fn pthread_atfork(
            before: Option<extern "C" fn()>,
            parent: Option<extern "C" fn()>,
            child: Option<extern "C" fn()>,
        ) -> c_int;
        fn pthread_self() -> usize;
    }
    pub fn thread() -> u64 {
        unsafe { pthread_self() as u64 }
    }
    extern "C" fn after_fork() {
        STATE.store(STOPPED, Ordering::Relaxed);
    }
    pub fn map() -> *mut Log {
        let path = unsafe { getenv(c"PROF_NATIVE_LOG".as_ptr()) };
        if path.is_null() || unsafe { pthread_atfork(None, None, Some(after_fork)) } != 0 {
            return ptr::null_mut();
        }
        // O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC
        #[cfg(target_os = "macos")]
        let flags = 2 | 0x200 | 0x800 | 0x1000000;
        #[cfg(target_os = "linux")]
        let flags = 2 | 0x40 | 0x80 | 0x80000;
        unsafe {
            let fd = open(path, flags, 0o600 as c_int);
            if fd < 0 {
                return ptr::null_mut();
            }
            let mut view = ptr::null_mut();
            if ftruncate(fd, BYTES as i64) == 0 {
                let mapped = mmap(ptr::null_mut(), BYTES, 3, 1, fd, 0);
                if mapped as isize != -1 {
                    view = mapped.cast();
                }
            }
            close(fd);
            view
        }
    }

    #[cfg(target_os = "macos")]
    mod clock {
        use super::*;
        #[repr(C)]
        struct Timebase {
            numer: u32,
            denom: u32,
        }
        unsafe extern "C" {
            fn mach_absolute_time() -> u64;
            fn mach_timebase_info(info: *mut Timebase) -> c_int;
            static _mh_execute_header: u8;
        }
        static SCALE: AtomicU64 = AtomicU64::new(0);
        pub fn init() -> bool {
            let mut scale = Timebase { numer: 0, denom: 0 };
            if unsafe { mach_timebase_info(&mut scale) } != 0
                || scale.numer == 0
                || scale.denom == 0
            {
                return false;
            }
            SCALE.store(
                ((scale.numer as u64) << 32) | scale.denom as u64,
                Ordering::Relaxed,
            );
            true
        }
        pub fn time() -> Option<u64> {
            let scale = SCALE.load(Ordering::Relaxed);
            Some(
                (unsafe { mach_absolute_time() } as u128 * (scale >> 32) as u128
                    / (scale as u32) as u128) as u64,
            )
        }

        pub fn base() -> u64 {
            ptr::addr_of!(_mh_execute_header) as u64
        }
    }
    #[cfg(target_os = "linux")]
    mod clock {
        use super::*;
        #[repr(C)]
        struct Timespec {
            seconds: isize,
            nanos: isize,
        }
        unsafe extern "C" {
            fn clock_gettime(clock: c_int, stamp: *mut Timespec) -> c_int;
            static __ehdr_start: u8;
        }
        pub fn init() -> bool {
            true
        }
        pub fn time() -> Option<u64> {
            let mut stamp = Timespec {
                seconds: 0,
                nanos: 0,
            };
            if unsafe { clock_gettime(1, &mut stamp) } != 0 {
                return None;
            }
            Some(stamp.seconds as u64 * 1_000_000_000 + stamp.nanos as u64)
        }

        pub fn base() -> u64 {
            ptr::addr_of!(__ehdr_start) as u64
        }
    }
    pub fn clock_init() -> bool {
        clock::init()
    }
    pub fn time() -> Option<u64> {
        clock::time()
    }

    pub fn image_base() -> u64 {
        clock::base()
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const c_void,
            creation: u32,
            flags: u32,
            template: Handle,
        ) -> Handle;
        fn CreateFileMappingW(
            file: Handle,
            security: *const c_void,
            protect: u32,
            high: u32,
            low: u32,
            name: *const u16,
        ) -> Handle;
        fn MapViewOfFile(
            mapping: Handle,
            access: u32,
            high: u32,
            low: u32,
            size: usize,
        ) -> *mut c_void;
        fn CloseHandle(handle: Handle) -> i32;
        fn QueryPerformanceCounter(counter: *mut i64) -> i32;
        fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
        fn GetCurrentThreadId() -> u32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }
    static FREQUENCY: AtomicU64 = AtomicU64::new(0);
    pub fn thread() -> u64 {
        unsafe { GetCurrentThreadId() as u64 }
    }
    pub fn clock_init() -> bool {
        let mut hz = 0;
        if unsafe { QueryPerformanceFrequency(&mut hz) } == 0 || hz <= 0 {
            return false;
        }
        FREQUENCY.store(hz as u64, Ordering::Relaxed);
        true
    }
    pub fn time() -> Option<u64> {
        let mut ticks = 0;
        if unsafe { QueryPerformanceCounter(&mut ticks) } == 0 || ticks < 0 {
            return None;
        }
        Some((ticks as u128 * 1_000_000_000 / FREQUENCY.load(Ordering::Relaxed) as u128) as u64)
    }
    pub fn map() -> *mut Log {
        let name: [u16; 16] = [
            80, 82, 79, 70, 95, 78, 65, 84, 73, 86, 69, 95, 76, 79, 71, 0,
        ];
        let mut buffer = [0u16; 4096];
        let n = unsafe {
            GetEnvironmentVariableW(name.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
        };
        if n == 0 || n >= buffer.len() as u32 {
            return ptr::null_mut();
        }
        unsafe {
            // GENERIC_READ | GENERIC_WRITE, CREATE_NEW, PAGE_READWRITE, FILE_MAP_WRITE.
            let file = CreateFileW(
                buffer.as_ptr(),
                0xc0000000,
                0,
                ptr::null(),
                1,
                0x80,
                ptr::null_mut(),
            );
            if file as isize == -1 {
                return ptr::null_mut();
            }
            let mapping = CreateFileMappingW(file, ptr::null(), 4, 0, BYTES as u32, ptr::null());
            CloseHandle(file);
            if mapping.is_null() {
                return ptr::null_mut();
            }
            let view = MapViewOfFile(mapping, 2, 0, 0, BYTES);
            CloseHandle(mapping);
            view.cast()
        }
    }
    pub fn image_base() -> u64 {
        unsafe { GetModuleHandleW(ptr::null()) as u64 }
    }
}
