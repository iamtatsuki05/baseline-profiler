//! Shared by the host and the standalone no_std probe. One writer owns a
//! reservation until it publishes the timestamp. Only the runner recycles it.
use core::sync::atomic::AtomicU64;

pub const CAPACITY: usize = 65536;
pub const READY: u64 = 0x50524f4633;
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
    pub next: Counter,
    pub consumed: Counter,
    pub rows: [[AtomicU64; 3]; CAPACITY],
}
pub const BYTES: usize = core::mem::size_of::<Log>();
