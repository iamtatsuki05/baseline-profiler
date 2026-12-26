use super::fit::{Anchor, Fit};
use core::sync::atomic::{AtomicU64, Ordering};

const BUCKETS: usize = 256;
const HISTORY: usize = 64;

// DEFER is baked into both sides of the isolated research build by build.sh.
pub const NAME: &str = if DEFER {
    "rdtscp-reader"
} else {
    "rdtscp-writer"
};

#[repr(C)]
struct Published {
    tick: AtomicU64,
    ns: AtomicU64,
    scale: AtomicU64,
}

impl Published {
    fn load(&self) -> Fit {
        Fit {
            base: Anchor {
                tick: self.tick.load(Ordering::Acquire),
                ns: self.ns.load(Ordering::Acquire),
            },
            scale: self.scale.load(Ordering::Acquire),
        }
    }

    fn store(&self, value: Fit) {
        self.tick.store(value.base.tick, Ordering::Release);
        self.ns.store(value.base.ns, Ordering::Release);
        self.scale.store(value.scale, Ordering::Release);
    }
}

#[repr(C)]
struct History {
    aux: AtomicU64,
    fits: [Published; HISTORY],
}

#[repr(C)]
pub struct Bank {
    epoch: AtomicU64,
    histories: [History; BUCKETS],
}

impl Bank {
    pub fn publish(&self, aux: u32, line: Fit) -> Result<(), &'static str> {
        let seq = self.epoch.load(Ordering::Relaxed);
        if seq == u64::from(u32::MAX) {
            return Err("epoch overflow");
        }
        let h = &self.histories[aux as usize % BUCKETS];
        // Zero is the initial, unassigned state. Check all AUX bits, even
        // those outside the bucket index. Never reuse a different CPU's fit.
        let key = u64::from(aux) + 1;
        let old = h.aux.load(Ordering::Relaxed);
        if old != 0 && old != key {
            return Err("AUX hash collision");
        }
        h.aux.store(key, Ordering::Relaxed);
        h.fits[(seq + 1) as usize % HISTORY].store(line);
        Ok(())
    }

    pub fn commit(&self) {
        self.epoch.fetch_add(1, Ordering::Release);
    }

    #[inline(always)]
    fn convert(&self, tick: u64, tag: u64) -> Option<u64> {
        let aux = tag as u32;
        let seq = tag >> 32;
        let h = &self.histories[aux as usize % BUCKETS];
        if seq == 0 || h.aux.load(Ordering::Relaxed) != u64::from(aux) + 1 {
            return None;
        }
        let fit = h.fits[seq as usize % HISTORY].load();
        // The sole writer may be filling the next generation. Reject a late
        // reader before any field can be used from a recycled generation.
        let newest = self.epoch.load(Ordering::Acquire);
        if newest < seq || newest - seq >= HISTORY as u64 - 1 || tick < fit.base.tick {
            return None;
        }
        fit.at(tick).filter(|&x| x <= i64::MAX as u64)
    }

    #[inline(always)]
    pub fn stamp(&self) -> Option<(u64, u64)> {
        let seq = self.epoch.load(Ordering::Acquire);
        let mut aux = 0;
        // The sampler checks RDTSCP support on every allocated CPU before launch.
        let tick = unsafe { core::arch::x86_64::__rdtscp(&mut aux) };
        unsafe { core::arch::x86_64::_mm_lfence() };
        let tag = (seq << 32) | u64::from(aux);
        if DEFER {
            (tick <= i64::MAX as u64).then_some((tick, tag))
        } else {
            self.convert(tick, tag).map(|ns| (ns, 0))
        }
    }

    #[inline(always)]
    pub fn resolve(&self, stamp: u64, tag: &AtomicU64) -> Option<u64> {
        if DEFER {
            self.convert(stamp, tag.load(Ordering::Relaxed))
        } else {
            Some(stamp)
        }
    }
}
