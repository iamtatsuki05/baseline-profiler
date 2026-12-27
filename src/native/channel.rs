//! Shared by the host and the standalone no_std probe. One writer owns a
//! reservation until it publishes the timestamp. Only the runner recycles it.
use core::sync::atomic::AtomicU64;

pub const SHARDS: usize = 8;
pub const CAPACITY: usize = 32_768;
// The Apple Silicon header gained an owner without growing its aligned size.
// A size check alone cannot distinguish the two layouts.
pub const READY: u64 = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    0x50524f4643
} else {
    0x50524f4636
};
pub const ACTIVE: u64 = READY + 1;
pub const FAILED: u64 = READY + 2;

#[repr(C, align(128))]
pub struct Counter(pub AtomicU64);

#[repr(C)]
pub struct Log {
    pub state: AtomicU64,
    pub base: AtomicU64,
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    pub primary: AtomicU64,
    pub wait_count: AtomicU64,
    pub wait_ns: AtomicU64,
    pub numerator: AtomicU64,
    pub denominator: AtomicU64,
    pub queues: [Queue; SHARDS],
}
#[repr(C)]
pub struct Queue {
    pub next: Counter,
    pub consumed: Counter,
    rows: [[AtomicU64; 2]; CAPACITY],
    threads: [AtomicU64; CAPACITY],
}
pub const BYTES: usize = core::mem::size_of::<Log>();

impl Log {
    #[inline(always)]
    pub fn shard(&self, tid: u64) -> usize {
        let hash = tid.wrapping_mul(0x9e3779b97f4a7c15);
        #[cfg(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        ))]
        {
            if self.primary.load(core::sync::atomic::Ordering::Relaxed) == tid {
                return 0;
            }
            // Reserve lane zero for the thread that initialized the probe.
            1 + (((hash >> 32) * (SHARDS as u64 - 1)) >> 32) as usize
        }
        #[cfg(not(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )))]
        {
            (hash >> (64 - SHARDS.ilog2())) as usize
        }
    }
}

// On Linux the high bit of a non-negative ktime_t is free. The phase
// alternates every lap and starts at one so zero-filled slots are empty.
// A producer cannot lap an unconsumed row: consumed is released only after
// all its fields have been read.
#[cfg(target_os = "linux")]
#[inline(always)]
pub fn phase(index: u64) -> u64 {
    (!index << (63 - CAPACITY.ilog2())) & (1 << 63)
}

#[inline(always)]
pub fn single_writer(lane: usize) -> bool {
    cfg!(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )) && lane == 0
}

impl Queue {
    #[inline(always)]
    pub fn slot(&self, index: u64, primary: bool) -> (&[AtomicU64; 2], Option<&AtomicU64>) {
        let at = index as usize % CAPACITY;
        (&self.rows[at], (!primary).then_some(&self.threads[at]))
    }
}
