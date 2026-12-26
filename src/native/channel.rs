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

// The same thread must always return to its queue. Collisions share an
// atomic reservation counter and never conflate thread identities.
#[inline(always)]
pub fn shard(tid: u64) -> usize {
    (tid.wrapping_mul(0x9e3779b97f4a7c15) >> (64 - SHARDS.ilog2())) as usize
}
