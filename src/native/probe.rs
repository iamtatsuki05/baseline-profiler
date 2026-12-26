#![no_std]

use core::{
    cell::UnsafeCell,
    ffi::{c_int, c_void},
    ptr,
    sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicUsize, Ordering},
};

const LIMIT: usize = 40_000;
const OFF: u8 = 0;
const INITIALIZING: u8 = 1;
const RUNNING: u8 = 2;
const STOPPED: u8 = 3;

struct Slot {
    words: UnsafeCell<[u64; 3]>,
    ready: AtomicBool,
}
// One reserved index has one writer. Readers inspect only Release-published slots.
unsafe impl Sync for Slot {}
impl Slot {
    const fn new() -> Self {
        Self {
            words: UnsafeCell::new([0; 3]),
            ready: AtomicBool::new(false),
        }
    }
}

static STATE: AtomicU8 = AtomicU8::new(OFF);
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicUsize = AtomicUsize::new(0);
static INIT_DROPPED: AtomicUsize = AtomicUsize::new(0);
static FILE: AtomicIsize = AtomicIsize::new(-1);
static OWNER: AtomicUsize = AtomicUsize::new(0);
static SLOTS: [Slot; LIMIT] = [const { Slot::new() }; LIMIT];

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
    match STATE.load(Ordering::Acquire) {
        OFF => {
            if STATE
                .compare_exchange(OFF, INITIALIZING, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
            {
                INIT_DROPPED.fetch_add(1, Ordering::Relaxed);
                return;
            }
            if !initialize() {
                STATE.store(STOPPED, Ordering::Release);
                return;
            }
            STATE.store(RUNNING, Ordering::Release);
        }
        RUNNING => (),
        INITIALIZING => {
            INIT_DROPPED.fetch_add(1, Ordering::Relaxed);
            return;
        }
        _ => return,
    }
    IN_FLIGHT.fetch_add(1, Ordering::AcqRel);
    if STATE.load(Ordering::Acquire) != RUNNING {
        IN_FLIGHT.fetch_sub(1, Ordering::Release);
        return;
    }
    let index = COUNT.fetch_add(1, Ordering::Relaxed);
    if index >= LIMIT {
        IN_FLIGHT.fetch_sub(1, Ordering::Release);
        return;
    }
    let Some(stamp) = platform::time() else {
        IN_FLIGHT.fetch_sub(1, Ordering::Release);
        return;
    };
    let slot = &SLOTS[index];
    unsafe { *slot.words.get() = [stamp.to_le(), platform::thread().to_le(), pc.to_le()] };
    slot.ready.store(true, Ordering::Release);
    IN_FLIGHT.fetch_sub(1, Ordering::Release);
}

fn initialize() -> bool {
    if !platform::clock_init() {
        return false;
    }
    let handle = platform::open();
    if handle == -1 {
        return false;
    }
    FILE.store(handle, Ordering::Relaxed);
    OWNER.store(platform::pid(), Ordering::Relaxed);
    if !platform::at_exit(flush) {
        platform::close(handle);
        FILE.store(-1, Ordering::Relaxed);
        return false;
    }
    true
}

extern "C" fn flush() {
    if STATE.swap(STOPPED, Ordering::AcqRel) != RUNNING {
        return;
    }
    let handle = FILE.swap(-1, Ordering::Relaxed);
    if handle == -1 {
        return;
    }
    if OWNER.load(Ordering::Relaxed) != platform::pid() {
        platform::close(handle);
        return;
    }
    let writing = IN_FLIGHT.load(Ordering::Acquire) != 0;
    let reserved = COUNT.load(Ordering::Acquire);
    let mut count = 0;
    while count < reserved.min(LIMIT) && SLOTS[count].ready.load(Ordering::Acquire) {
        count += 1;
    }
    // Threads can remain alive during atexit. Never wait on them or read unfinished slots.
    let dropped = reserved
        .saturating_sub(count)
        .saturating_add(INIT_DROPPED.load(Ordering::Relaxed))
        .max(usize::from(writing));
    let header = [
        0x50524f4631u64.to_le(),
        platform::image_base().to_le(),
        (count as u64).to_le(),
        (dropped as u64).to_le(),
    ];
    let mut valid = write_words(handle, &header);
    let mut offset = 0;
    let mut chunk = [0u64; 256 * 3];
    while valid && offset < count {
        let batch = (count - offset).min(256);
        for i in 0..batch {
            let words = unsafe { *SLOTS[offset + i].words.get() };
            chunk[i * 3..i * 3 + 3].copy_from_slice(&words);
        }
        valid = write_words(handle, &chunk[..batch * 3]);
        offset += batch;
    }
    platform::close(handle);
}

fn write_words(handle: isize, words: &[u64]) -> bool {
    let mut bytes = words.len() * 8;
    let mut data = words.as_ptr().cast::<u8>();
    let mut interrupted = 0;
    while bytes > 0 {
        let written = platform::write(handle, data, bytes);
        if written < 0 && platform::interrupted() && interrupted < 8 {
            interrupted += 1;
            continue;
        }
        if written <= 0 {
            return false;
        }
        let used = written as usize;
        if used > bytes {
            return false;
        }
        bytes -= used;
        data = unsafe { data.add(used) };
    }
    true
}

#[cfg(unix)]
mod platform {
    use super::*;
    use core::ffi::c_char;
    unsafe extern "C" {
        fn getenv(name: *const c_char) -> *mut c_char;
        #[link_name = "open"]
        fn os_open(path: *const c_char, flags: c_int, ...) -> c_int;
        #[link_name = "write"]
        fn os_write(fd: c_int, bytes: *const c_void, count: usize) -> isize;
        #[link_name = "close"]
        fn os_close(fd: c_int) -> c_int;
        fn atexit(callback: extern "C" fn()) -> c_int;
        fn pthread_atfork(
            before: Option<extern "C" fn()>,
            parent: Option<extern "C" fn()>,
            child: Option<extern "C" fn()>,
        ) -> c_int;
        fn pthread_self() -> usize;
        fn getpid() -> c_int;
    }
    pub fn pid() -> usize {
        unsafe { getpid() as usize }
    }
    pub fn thread() -> u64 {
        unsafe { pthread_self() as u64 }
    }
    extern "C" fn after_fork() {
        STATE.store(STOPPED, Ordering::Relaxed);
    }
    pub fn at_exit(callback: extern "C" fn()) -> bool {
        unsafe { pthread_atfork(None, None, Some(after_fork)) == 0 && atexit(callback) == 0 }
    }
    pub fn open() -> isize {
        let path = unsafe { getenv(c"PROF_NATIVE_LOG".as_ptr()) };
        if path.is_null() {
            return -1;
        }
        #[cfg(target_os = "macos")]
        let flags = 1 | 0x200 | 0x800 | 0x1000000;
        #[cfg(target_os = "linux")]
        let flags = 1 | 0x40 | 0x80 | 0x80000;
        unsafe { os_open(path, flags, 0o600 as c_int) as isize }
    }
    pub fn close(handle: isize) {
        unsafe {
            os_close(handle as c_int);
        }
    }
    pub fn write(handle: isize, data: *const u8, size: usize) -> isize {
        unsafe { os_write(handle as c_int, data.cast(), size) }
    }

    #[cfg(target_os = "macos")]
    mod clock {
        use super::*;
        use core::sync::atomic::AtomicU64;
        #[repr(C)]
        struct Timebase {
            numer: u32,
            denom: u32,
        }
        unsafe extern "C" {
            fn mach_absolute_time() -> u64;
            fn mach_timebase_info(info: *mut Timebase) -> c_int;
            fn __error() -> *mut c_int;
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
        pub fn interrupted() -> bool {
            unsafe { *__error() == 4 }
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
            fn __errno_location() -> *mut c_int;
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
        pub fn interrupted() -> bool {
            unsafe { *__errno_location() == 4 }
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
    pub fn interrupted() -> bool {
        clock::interrupted()
    }
    pub fn image_base() -> u64 {
        clock::base()
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use core::sync::atomic::AtomicU64;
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
        fn WriteFile(
            handle: Handle,
            bytes: *const c_void,
            size: u32,
            written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn QueryPerformanceCounter(counter: *mut i64) -> i32;
        fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn GetCurrentThreadId() -> u32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }
    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> c_int;
    }
    static FREQUENCY: AtomicU64 = AtomicU64::new(0);
    pub fn pid() -> usize {
        unsafe { GetCurrentProcessId() as usize }
    }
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
    pub fn open() -> isize {
        let name: [u16; 16] = [
            80, 82, 79, 70, 95, 78, 65, 84, 73, 86, 69, 95, 76, 79, 71, 0,
        ];
        let mut buffer = [0u16; 4096];
        let n = unsafe {
            GetEnvironmentVariableW(name.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
        };
        if n == 0 || n >= buffer.len() as u32 {
            return -1;
        }
        unsafe {
            CreateFileW(
                buffer.as_ptr(),
                0x40000000,
                0,
                ptr::null(),
                1,
                0x80,
                ptr::null_mut(),
            ) as isize
        }
    }
    pub fn close(handle: isize) {
        unsafe {
            CloseHandle(handle as Handle);
        }
    }
    pub fn at_exit(callback: extern "C" fn()) -> bool {
        unsafe { atexit(callback) == 0 }
    }
    pub fn write(handle: isize, data: *const u8, size: usize) -> isize {
        let mut done = 0;
        if unsafe {
            WriteFile(
                handle as Handle,
                data.cast(),
                size.min(u32::MAX as usize) as u32,
                &mut done,
                ptr::null_mut(),
            )
        } == 0
        {
            -1
        } else {
            done as isize
        }
    }
    pub fn interrupted() -> bool {
        false
    }
    pub fn image_base() -> u64 {
        unsafe { GetModuleHandleW(ptr::null()) as u64 }
    }
}
