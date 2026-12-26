//! Compare two reconstructions of one physical reading, outside the timing runs.
use super::{collect::Channel, service::Service};
use std::{
    sync::{Arc, atomic::AtomicU64},
    time::Duration,
};

#[derive(Default)]
struct Counts {
    points: u64,
    outside_local: u64,
    outside_common: u64,
    both_inside: u64,
    different: u64,
    over_one: u64,
    largest: u64,
    widths: u64,
}

impl Counts {
    fn compare(&mut self, lo: u64, hi: u64, local: u64, common: u64) {
        let reference = lo..=hi;
        let a = reference.contains(&local);
        let b = reference.contains(&common);
        self.points += 1;
        self.widths += hi - lo;
        self.outside_local += u64::from(!a);
        self.outside_common += u64::from(!b);
        if a && b {
            let diff = local.abs_diff(common);
            self.both_inside += 1;
            self.different += u64::from(diff != 0);
            self.over_one += u64::from(diff > 1);
            self.largest = self.largest.max(diff);
        }
    }
}

#[test]
fn same_tick() {
    let mut mask = unsafe { std::mem::zeroed::<libc::cpu_set_t>() };
    let len = std::mem::size_of_val(&mask);
    assert_eq!(unsafe { libc::sched_getaffinity(0, len, &mut mask) }, 0);
    let cpus: Vec<_> = (0..libc::CPU_SETSIZE as usize)
        .filter(|&i| unsafe { libc::CPU_ISSET(i, &mask) })
        .collect();
    assert_eq!(cpus.len(), 4);
    let dir = tempfile::tempdir().unwrap();
    let q = Arc::new(Channel::create(&dir.path().join("queue")).unwrap());
    let svc = Service::start(q.clone()).unwrap();
    let bank = &q.log().bank;
    let mut counts = [Counts::default(), Counts::default()];
    for i in 0..10_000 {
        let index = i % cpus.len();
        let mut chosen = unsafe { std::mem::zeroed::<libc::cpu_set_t>() };
        unsafe { libc::CPU_SET(cpus[index], &mut chosen) };
        assert_eq!(unsafe { libc::sched_setaffinity(0, len, &chosen) }, 0);
        for _ in 0..1024 {
            let lo = crate::capture::monotonic_ns();
            let (tick, tag) = bank.stamp().unwrap();
            let hi = crate::capture::monotonic_ns();
            assert!(lo > 0 && lo <= hi);
            let local = bank.resolve(tick, &AtomicU64::new(tag)).unwrap();
            let common = bank.common(tick).unwrap();
            counts[usize::from(index != 0)].compare(lo, hi, local, common);
        }
        std::thread::sleep(Duration::from_micros(500));
    }
    assert_eq!(unsafe { libc::sched_setaffinity(0, len, &mask) }, 0);
    svc.finish().unwrap();
    for (name, c) in ["first", "others"].into_iter().zip(counts) {
        eprintln!(
            "same_tick,{name},{},{},{},{},{},{},{},{}",
            c.points,
            c.outside_local,
            c.outside_common,
            c.both_inside,
            c.different,
            c.over_one,
            c.largest,
            c.widths
        );
    }
}
