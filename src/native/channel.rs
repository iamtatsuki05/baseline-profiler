//! Shared by the host and the standalone no_std probe. One writer owns a
//! reservation until it publishes the timestamp. Only the runner recycles it.
use core::sync::atomic::AtomicU64;

pub const SHARDS: usize = 8;
pub const CAPACITY: usize = 32_768;
pub const READY: u64 = 0x50524f4635;
pub const ACTIVE: u64 = READY + 1;
pub const FAILED: u64 = READY + 2;

#[repr(C, align(128))]
pub struct Counter(pub AtomicU64);

#[repr(C)]
pub struct Log {
    pub state: AtomicU64,
    pub base: AtomicU64,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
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
    pub rows: [[AtomicU64; 3]; CAPACITY],
}
pub const BYTES: usize = core::mem::size_of::<Log>();

impl Log {
    #[inline(always)]
    pub fn shard(&self, tid: u64) -> usize {
        let hash = tid.wrapping_mul(0x9e3779b97f4a7c15);
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            if self.primary.load(core::sync::atomic::Ordering::Relaxed) == tid {
                return 0;
            }
            // Reserve lane zero for the thread that initialized the probe.
            1 + (((hash >> 32) * (SHARDS as u64 - 1)) >> 32) as usize
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        {
            (hash >> (64 - SHARDS.ilog2())) as usize
        }
    }
}
