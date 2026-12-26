//! Independent checks on the running sampler, with no benchmark timings taken here.
use super::{
    bank::{Bank, DEFER},
    collect::Channel,
    service::Service,
};
use std::sync::{Arc, atomic::AtomicU64};
use std::time::Duration;

#[derive(Default)]
struct Check {
    n: u64,
    outside: u64,
    max: u64,
    reversed: u64,
    total_width: u64,
}

impl Check {
    fn check(&mut self, lo: u64, value: u64, hi: u64) {
        self.n += 1;
        self.reversed += u64::from(hi < lo);
        self.total_width += hi.saturating_sub(lo);
        let gap = lo.saturating_sub(value).max(value.saturating_sub(hi));
        self.outside += u64::from(gap != 0);
        self.max = self.max.max(gap);
    }
    fn report(&self, name: &str) {
        eprintln!(
            "check,{name},{},{},{},{},{}",
            self.n, self.outside, self.max, self.reversed, self.total_width
        );
    }
}

fn decode(bank: &Bank, (tick, tag): (u64, u64)) -> u64 {
    bank.resolve(tick, &AtomicU64::new(tag))
        .expect("unresolved generation")
}

#[test]
fn live_bounds() {
    assert!(
        std::hint::black_box(DEFER),
        "use the reader build for this audit"
    );
    let mut mask = unsafe { std::mem::zeroed::<libc::cpu_set_t>() };
    let len = std::mem::size_of_val(&mask);
    assert_eq!(unsafe { libc::sched_getaffinity(0, len, &mut mask) }, 0);
    let cpus: Vec<_> = (0..libc::CPU_SETSIZE as usize)
        .filter(|&i| unsafe { libc::CPU_ISSET(i, &mask) })
        .collect();
    assert!(cpus.len() > 1);
    let dir = tempfile::tempdir().unwrap();
    let q = Arc::new(Channel::create(&dir.path().join("queue")).unwrap());
    let svc = Service::start(q.clone()).unwrap();
    let bank = &q.log().bank;
    let (mut point, mut inverse, mut update, mut order) = (
        Check::default(),
        Check::default(),
        Check::default(),
        Check::default(),
    );
    let mut last = None;
    for i in 0..10_000 {
        let mut chosen = unsafe { std::mem::zeroed::<libc::cpu_set_t>() };
        unsafe { libc::CPU_SET(cpus[i % cpus.len()], &mut chosen) };
        assert_eq!(unsafe { libc::sched_setaffinity(0, len, &chosen) }, 0);
        for _ in 0..4096 {
            let lo = crate::capture::monotonic_ns();
            let a = bank.stamp().unwrap();
            let mid = crate::capture::monotonic_ns();
            let b = bank.stamp().unwrap();
            let hi = crate::capture::monotonic_ns();
            assert!(lo != 0 && lo <= mid && mid <= hi);
            let (x, y) = (decode(bank, a), decode(bank, b));
            point.check(lo, x, mid);
            point.check(mid, y, hi);
            inverse.check(x, mid, y);
            if a.1 >> 32 != b.1 >> 32 {
                update.check(x, mid, y);
            }
            if let Some((previous, previous_reference)) = last {
                order.check(previous, previous_reference, x);
            }
            last = Some((y, hi));
        }
        std::thread::sleep(Duration::from_micros(500));
    }
    assert_eq!(unsafe { libc::sched_setaffinity(0, len, &mask) }, 0);
    svc.finish().unwrap();
    point.report("point");
    inverse.report("inverse");
    update.report("update");
    order.report("order");
}

#[test]
fn reject_missing_cpus_and_recycled_epochs() {
    use super::fit::{Anchor, Fit};
    let dir = tempfile::tempdir().unwrap();
    let q = Channel::create(&dir.path().join("queue")).unwrap();
    let bank = &q.log().bank;
    let fit = Fit::between(Anchor { tick: 10, ns: 100 }, Anchor { tick: 20, ns: 105 }).unwrap();
    let original = AtomicU64::new((1u64 << 32) | 23);
    assert!(bank.resolve(22, &original).is_none());
    bank.publish(23, fit).unwrap();
    bank.commit();
    assert_eq!(bank.resolve(22, &original), Some(106));
    assert!(bank.resolve(19, &original).is_none());
    assert!(bank.publish(23 + 256, fit).is_err());
    assert!(
        bank.resolve(22, &AtomicU64::new((1u64 << 32) | 279))
            .is_none()
    );
    for _ in 0..64 {
        bank.publish(23, fit).unwrap();
        bank.commit();
    }
    assert!(bank.resolve(22, &original).is_none());
    assert_eq!(
        bank.resolve(22, &AtomicU64::new((65u64 << 32) | 23)),
        Some(106)
    );
}
