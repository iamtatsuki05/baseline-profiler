use core::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicPtr, AtomicU8, AtomicU64, Ordering},
};

mod channel;
mod scale;
use channel::{ACTIVE, BYTES, CAPACITY, FAILED, Log, READY};
const OFF: u8 = 0;
const INITIALIZING: u8 = 1;
const RUNNING: u8 = 2;
const STOPPED: u8 = 3;
static STATE: AtomicU8 = AtomicU8::new(OFF);
static LOG: AtomicPtr<Log> = AtomicPtr::new(ptr::null_mut());

// OS thread handles can be reused as soon as a worker exits. Give each
// lifetime one ID, with no destructor or shared counter on the hot path.
#[inline(always)]
fn thread_id() -> u64 {
    thread_local! {
        static ID: AtomicU64 = const { AtomicU64::new(0) };
    }
    ID.with(|id| {
        let value = id.load(Ordering::Relaxed);
        if value != 0 { value } else { register(id) }
    })
}

#[cold]
#[inline(never)]
fn register(id: &AtomicU64) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    // A reentrant hook may have registered this same thread in the meantime.
    match id.compare_exchange(0, next, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => next,
        Err(current) => current,
    }
}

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
    record::<true>(0);
}

extern "C" fn record_entry(pc: usize) {
    record::<false>(pc.saturating_sub(1) as u64);
}

#[inline(always)]
fn record<const EXIT: bool>(pc: u64) {
    if STATE.load(Ordering::Acquire) != RUNNING && !initialize() {
        return;
    }
    // RUNNING publishes the page-aligned mapping, kept until process teardown.
    let log = unsafe { &*LOG.load(Ordering::Relaxed) };
    // Timestamp an exit before queue backpressure can extend the function.
    // Entries are timestamped after waiting, just before returning to user code.
    let exit_stamp = if EXIT {
        let Some(stamp) = platform::stamp() else {
            fail(log);
            return;
        };
        stamp
    } else {
        0
    };
    let tid = thread_id();
    let lane = log.shard(tid);
    // The dedicated producer never needs a thread ID after choosing its
    // queue. Keep it out of the clock call's live register set.
    if channel::single_writer(lane) {
        submit::<true, EXIT>(log, &log.queues[0], tid, pc, exit_stamp);
    } else {
        submit::<false, EXIT>(log, &log.queues[lane], tid, pc, exit_stamp);
    }
}

#[inline(always)]
fn submit<const PRIMARY: bool, const EXIT: bool>(
    log: &Log,
    queue: &channel::Queue,
    tid: u64,
    pc: u64,
    exit_stamp: u64,
) {
    let index = reserve(queue, PRIMARY);
    if !has_room::<PRIMARY>(log, queue, index) {
        return;
    }
    // Put the address in place before the entry clock read. Only the
    // final release store makes these fields visible to the reader.
    let (row, thread) = queue.slot(index, PRIMARY);
    if let Some(thread) = thread {
        thread.store(tid, Ordering::Relaxed);
    }
    row[1].store(pc, Ordering::Relaxed);
    let stamp = if EXIT {
        exit_stamp
    } else {
        let Some(stamp) = platform::stamp() else {
            fail(log);
            return;
        };
        stamp
    };
    #[cfg(target_os = "linux")]
    let stamp = stamp | channel::phase(index);
    row[0].store(stamp, Ordering::Release);
}

#[inline(always)]
fn has_room<const PRIMARY: bool>(log: &Log, queue: &channel::Queue, index: u64) -> bool {
    // A stale local bound can only trigger an earlier acquire. Only the
    // initial pthread uses this cache, including its reentrant reservations.
    static LIMIT: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(CAPACITY as u64);
    if PRIMARY && index < LIMIT.load(Ordering::Relaxed) {
        return true;
    }
    let limit = queue.consumed.0.load(Ordering::Acquire) + CAPACITY as u64;
    if PRIMARY {
        LIMIT.store(limit, Ordering::Relaxed);
    }
    index < limit || wait_for_reader(log, queue, index)
}

#[inline(always)]
fn reserve(queue: &channel::Queue, _primary: bool) -> u64 {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if _primary {
        // Only the initializing pthread writes this aligned counter. A single
        // xadd cannot be interrupted halfway by a signal on that thread. Other
        // CPUs only read the counter. The release store to the row publishes it.
        let mut index = 1u64;
        unsafe {
            core::arch::asm!(
                "xadd qword ptr [{next}], {index}",
                next = in(reg) queue.next.0.as_ptr(),
                index = inout(reg) index,
                options(nostack),
            );
        }
        return index;
    }
    queue.next.0.fetch_add(1, Ordering::Relaxed)
}

fn time_ns(log: &Log) -> Option<u64> {
    Some(scale::nanoseconds(
        platform::stamp()?,
        log.numerator.load(Ordering::Relaxed),
        log.denominator.load(Ordering::Relaxed),
    ))
}

#[cold]
fn fail(log: &Log) {
    STATE.store(STOPPED, Ordering::Release);
    log.state.store(FAILED, Ordering::Release);
}

#[cold]
#[cfg_attr(all(target_os = "linux", target_arch = "x86_64"), inline(never))]
fn wait_for_reader(log: &Log, queue: &channel::Queue, index: u64) -> bool {
    // Bounded backpressure keeps a stalled or killed runner from hanging the
    // user's program. A stalled recording is rejected, never reported as whole.
    let Some(start) = time_ns(log) else {
        fail(log);
        return false;
    };
    struct WaitCost<'a> {
        log: &'a Log,
        start: u64,
    }
    impl Drop for WaitCost<'_> {
        fn drop(&mut self) {
            if let Some(end) = time_ns(self.log) {
                self.log
                    .wait_ns
                    .fetch_add(end.saturating_sub(self.start), Ordering::Relaxed);
            }
        }
    }
    log.wait_count.fetch_add(1, Ordering::Relaxed);
    let _cost = WaitCost { log, start };
    let mut previous = queue.consumed.0.load(Ordering::Acquire);
    let mut since = start;
    while index >= previous + CAPACITY as u64 {
        if log.state.load(Ordering::Acquire) != ACTIVE {
            STATE.store(STOPPED, Ordering::Release);
            return false;
        }
        platform::yield_cpu();
        // On a full queue the reader returns capacity in batches. Give it
        // time to advance before polling the watchdog clock again.
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        for _ in 0..64 {
            if queue.consumed.0.load(Ordering::Relaxed) != previous {
                break;
            }
            core::hint::spin_loop();
        }
        let next = queue.consumed.0.load(Ordering::Acquire);
        if index < next + CAPACITY as u64 {
            return true;
        }
        let Some(now) = time_ns(log) else {
            fail(log);
            return false;
        };
        if next != previous {
            since = now;
            previous = next;
        }
        if now.saturating_sub(since) > 2_000_000_000 {
            fail(log);
            return false;
        }
    }
    true
}

#[cold]
#[cfg_attr(all(target_os = "linux", target_arch = "x86_64"), inline(never))]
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
    if raw.is_null() {
        STATE.store(STOPPED, Ordering::Release);
        return false;
    }
    let log = unsafe { &*raw };
    if log
        .state
        .compare_exchange(READY, ACTIVE, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        STATE.store(STOPPED, Ordering::Release);
        return false;
    }
    let Some((numerator, denominator)) = platform::timebase() else {
        fail(log);
        return false;
    };
    log.numerator.store(numerator, Ordering::Relaxed);
    log.denominator.store(denominator, Ordering::Relaxed);
    log.base.store(platform::image_base(), Ordering::Relaxed);
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    log.primary.store(thread_id(), Ordering::Relaxed);
    LOG.store(raw, Ordering::Relaxed);
    if STATE
        .compare_exchange(INITIALIZING, RUNNING, Ordering::Release, Ordering::Relaxed)
        .is_err()
    {
        fail(log);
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
        fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64;
        fn sched_yield() -> c_int;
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
    }
    pub fn yield_cpu() {
        unsafe {
            sched_yield();
        }
    }
    extern "C" fn after_fork() {
        STATE.store(STOPPED, Ordering::Relaxed);
    }
    pub fn map() -> *mut Log {
        let path = unsafe { getenv(c"PROF_NATIVE_LOG".as_ptr()) };
        if path.is_null() || unsafe { pthread_atfork(None, None, Some(after_fork)) } != 0 {
            return ptr::null_mut();
        }
        // O_RDWR | O_CLOEXEC
        #[cfg(target_os = "macos")]
        let flags = 2 | 0x1000000;
        #[cfg(target_os = "linux")]
        let flags = 2 | 0x80000;
        unsafe {
            let fd = open(path, flags);
            if fd < 0 {
                return ptr::null_mut();
            }
            let mut view = ptr::null_mut();
            if lseek(fd, 0, 2) == BYTES as i64 {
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
        pub fn timebase() -> Option<(u64, u64)> {
            let mut scale = Timebase { numer: 0, denom: 0 };
            if unsafe { mach_timebase_info(&mut scale) } != 0
                || scale.numer == 0
                || scale.denom == 0
            {
                return None;
            }
            Some((scale.numer as u64, scale.denom as u64))
        }
        pub fn stamp() -> Option<u64> {
            Some(unsafe { mach_absolute_time() })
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
        pub fn timebase() -> Option<(u64, u64)> {
            Some((1, 1))
        }
        pub fn stamp() -> Option<u64> {
            let mut stamp = core::mem::MaybeUninit::<Timespec>::uninit();
            if unsafe { clock_gettime(1, stamp.as_mut_ptr()) } != 0 {
                return None;
            }
            // CLOCK_MONOTONIC initializes both fields on success.
            let stamp = unsafe { stamp.assume_init() };
            let ns = stamp.seconds as u64 * 1_000_000_000 + stamp.nanos as u64;
            (ns <= i64::MAX as u64).then_some(ns)
        }

        pub fn base() -> u64 {
            ptr::addr_of!(__ehdr_start) as u64
        }
    }
    pub use clock::{stamp, timebase};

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
        fn GetFileSizeEx(file: Handle, size: *mut i64) -> i32;
        fn SwitchToThread() -> i32;
        fn QueryPerformanceCounter(counter: *mut i64) -> i32;
        fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }
    pub fn yield_cpu() {
        unsafe {
            SwitchToThread();
        }
    }

    pub fn timebase() -> Option<(u64, u64)> {
        let mut hz = 0;
        if unsafe { QueryPerformanceFrequency(&mut hz) } == 0 || hz <= 0 {
            return None;
        }
        Some((1_000_000_000, hz as u64))
    }

    pub fn stamp() -> Option<u64> {
        let mut ticks = 0;
        if unsafe { QueryPerformanceCounter(&mut ticks) } == 0 || ticks < 0 {
            return None;
        }
        Some(ticks as u64)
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
            // GENERIC_READ | GENERIC_WRITE, OPEN_EXISTING, PAGE_READWRITE, FILE_MAP_WRITE.
            let file = CreateFileW(
                buffer.as_ptr(),
                0xc0000000,
                3,
                ptr::null(),
                3,
                0x80,
                ptr::null_mut(),
            );
            if file as isize == -1 {
                return ptr::null_mut();
            }
            let mut size = 0;
            if GetFileSizeEx(file, &mut size) == 0 || size != BYTES as i64 {
                CloseHandle(file);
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
