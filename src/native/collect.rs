//! Consume published transitions while the application runs. Only the timeline
//! is compacted. Open frames and function totals live independently of it.
use super::channel::{ACTIVE, BYTES, FAILED, Log, READY};
use memmap2::MmapRaw;
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

pub(super) struct Channel(MmapRaw);

impl Channel {
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.create_new(true).read(true).write(true).open(path)?;
        file.set_len(BYTES as u64)?;
        let channel = Self(MmapRaw::map_raw(&file)?);
        channel.log().state.store(READY, Ordering::Release);
        Ok(channel)
    }

    fn log(&self) -> &Log {
        // A newly created, zero-filled file in the private capture directory
        // has exactly this layout. Both processes use only atomic accesses.
        unsafe { &*self.0.as_ptr().cast::<Log>() }
    }

    pub fn collect(
        &self,
        origin: u64,
        limit: usize,
        done: &AtomicBool,
    ) -> Result<Capture, &'static str> {
        let log = self.log();
        let result = drain(log, origin, limit, done);
        if result.is_err() {
            log.state.store(FAILED, Ordering::Release);
        }
        result
    }
}

#[inline(always)]
fn read(log: &Log, lane: usize, index: u64) -> Option<(u64, u64, u64)> {
    let (row, thread) = log.queues[lane].slot(index, super::channel::single_writer(lane));
    let stamp = row[0].load(Ordering::Acquire);
    #[cfg(target_os = "linux")]
    let stamp = {
        if (stamp & (1 << 63)) != super::channel::phase(index) {
            return None;
        }
        stamp & !(1 << 63)
    };
    #[cfg(not(target_os = "linux"))]
    if stamp == 0 {
        return None;
    }
    let tid = match thread {
        Some(value) => value.load(Ordering::Relaxed),
        #[cfg(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        ))]
        None => log.primary.load(Ordering::Relaxed),
        #[cfg(not(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )))]
        None => unreachable!(),
    };
    let pc = row[1].load(Ordering::Relaxed);
    #[cfg(not(target_os = "linux"))]
    row[0].store(0, Ordering::Relaxed);
    Some((stamp, tid, pc))
}

fn drain(log: &Log, origin: u64, limit: usize, done: &AtomicBool) -> Result<Capture, &'static str> {
    let mut capture = Capture::new(limit);
    let mut ratio = None;
    let mut cursors = [0; super::channel::SHARDS];
    loop {
        let finished = done.load(Ordering::Acquire);
        let mut any = false;
        for (lane, (queue, at)) in log.queues.iter().zip(cursors.iter_mut()).enumerate() {
            let mut cursor = *at;
            // The phase is sufficient to discover published rows. During
            // capture, leave the producer's reservation counter in its cache.
            let end = if finished {
                queue.next.0.load(Ordering::Relaxed)
            } else {
                cursor + 1024
            };
            let from = cursor;
            let mut credited = cursor;
            while cursor < end {
                let Some((stamp, tid, pc)) = read(log, lane, cursor) else {
                    break;
                };
                // The probe publishes its scale before the first timestamp. Convert
                // absolute ticks before subtracting the origin to preserve rounding.
                let (n, d) = *ratio.get_or_insert_with(|| {
                    let n = log.numerator.load(Ordering::Relaxed);
                    let d = log.denominator.load(Ordering::Relaxed);
                    if d != 0 && n.is_multiple_of(d) {
                        (n / d, 1)
                    } else {
                        (n, d)
                    }
                });
                if n == 0 || d == 0 {
                    return Err("invalid native clock scale");
                }
                let ns = if d == 1 {
                    stamp.checked_mul(n).ok_or("native clock overflow")?
                } else {
                    super::scale::nanoseconds(stamp, n, d)
                };
                let time = ns.checked_sub(origin).ok_or("invalid native clock")?;
                debug_assert_eq!(log.shard(tid), lane);
                // Linux leaves rows intact until reuse, so a failed lookahead
                // never consumes another thread's entry or a nested call.
                #[cfg(target_os = "linux")]
                if pc != 0
                    && cursor + 1 < end
                    && n == 1
                    && d == 1
                    && let Some((exit, same, 0)) = read(log, lane, cursor + 1)
                    && same == tid
                {
                    let finish = exit.checked_sub(origin).ok_or("invalid native clock")?;
                    capture.pair(tid, pc, time, finish)?;
                    cursor += 2;
                } else {
                    capture.record(tid, pc, time)?;
                    cursor += 1;
                }
                #[cfg(not(target_os = "linux"))]
                {
                    capture.record(tid, pc, time)?;
                    cursor += 1;
                }
                if cursor - credited >= 256 {
                    credited = cursor;
                    queue.consumed.0.store(cursor, Ordering::Release);
                }
            }
            if cursor != credited {
                queue.consumed.0.store(cursor, Ordering::Release);
            }
            any |= from != cursor;
            *at = cursor;
            if finished {
                capture.lost += end - cursor;
            }
        }
        if finished {
            if log.state.load(Ordering::Acquire) != ACTIVE || capture.total == 0 {
                return Err("native trace did not start or its reader stalled");
            }
            capture.base = log.base.load(Ordering::Relaxed);

            capture.waits = log.wait_count.load(Ordering::Relaxed);
            capture.wait_ns = log.wait_ns.load(Ordering::Relaxed);
            return Ok(capture);
        }
        if !any {
            thread::park_timeout(Duration::from_micros(250));
        }
    }
}

#[derive(Default)]
pub(super) struct Totals {
    pub count: u64,
    pub inclusive: u64,
    pub own: u64,
}

struct Frame {
    id: u64,
    pc: u64,
    start: u64,
    children: u64,
}

pub(super) struct Call {
    pub id: u64,
    pub pc: u64,
    pub thread: usize,
    pub parent: Option<u64>,
    pub start: u64,
    pub elapsed: Option<u64>,
    own: u64,
}

// A slow worker can publish old calls after another queue has drained.
// Keep both ends by timestamp, independent of arrival and completion order.
struct Timeline {
    calls: Vec<Call>,
    keys: Vec<(u64, u64)>,
    limit: usize,
    prefix: usize,
    suffix: usize,
    block: u64,
    stride: u64,
}

impl Timeline {
    fn new(limit: usize) -> Self {
        let prefix = (limit / 8).max(1).min(limit - 1);
        let suffix = (limit / 4).max(1);
        Self {
            calls: Vec::new(),
            keys: Vec::new(),
            limit,
            prefix,
            suffix,
            block: ((limit - prefix - suffix) / 32).clamp(1, 32) as u64,
            stride: 1,
        }
    }

    fn push(&mut self, call: Call) {
        self.calls.push(call);
        if self.calls.len() >= self.limit * 2 {
            self.compact();
        }
    }

    fn compact(&mut self) {
        if self.calls.len() <= self.limit {
            return;
        }
        let stamp = |call: &Call| (call.start, call.id);
        let tail = self.calls.len() - self.suffix;
        // An ordered stream has both boundary keys in place. Nested calls
        // and multiple queues can finish out of order, even at equal times.
        let (lower, upper) = if self.calls.is_sorted_by_key(stamp) {
            (stamp(&self.calls[self.prefix]), stamp(&self.calls[tail]))
        } else {
            self.keys.clear();
            self.keys.extend(self.calls.iter().map(stamp));
            let upper = *self.keys.select_nth_unstable(tail).1;
            let lower = *self.keys[..tail].select_nth_unstable(self.prefix).1;
            (lower, upper)
        };
        let edge = |c: &Call| stamp(c) < lower || stamp(c) >= upper;
        let budget = self.limit - self.prefix - self.suffix;
        if budget == 0 {
            self.calls.retain(edge);
            return;
        }
        // The largest self-time spike survives even when its block is thinned.
        let spike = self
            .calls
            .iter()
            .filter(|c| !edge(c))
            .max_by_key(|c| (c.own, c.id))
            .unwrap()
            .id;
        let block = self.block;
        while self.calls.len() > self.limit {
            let mask = self.stride - 1;
            self.calls.retain(|c| {
                if edge(c) || c.id == spike {
                    return true;
                }
                if budget == 1 {
                    return false;
                }
                // Mix block indices to avoid aliasing with periodic workloads.
                let group = if block == 32 { c.id >> 5 } else { c.id / block };
                let mut x = group.wrapping_add(0x9e3779b97f4a7c15);
                x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
                (x ^ (x >> 31)) & mask == 0
            });
            if self.calls.len() > self.limit {
                self.stride *= 2;
            }
        }
    }

    fn into_calls(mut self) -> Vec<Call> {
        self.compact();
        self.calls.sort_unstable_by_key(|c| c.id);
        self.calls
    }
}

const DIRECT_SLOTS: usize = 2048;

fn slot(pc: u64) -> usize {
    (pc.wrapping_mul(0x9e3779b97f4a7c15) >> (64 - DIRECT_SLOTS.ilog2())) as usize
}

pub(super) struct Capture {
    pub base: u64,
    pub lost: u64,
    pub waits: u64,
    pub wait_ns: u64,
    pub total: u64,
    direct: Box<[(u64, Totals)]>,
    collisions: HashMap<u64, Totals>,
    lanes: HashMap<u64, usize>,
    stacks: Vec<Vec<Frame>>,
    last_lane: Option<(u64, usize)>,
    timeline: Timeline,
    pub last: u64,
}

impl Capture {
    fn new(limit: usize) -> Self {
        Self {
            base: 0,
            lost: 0,
            waits: 0,
            wait_ns: 0,
            total: 0,
            direct: (0..DIRECT_SLOTS).map(|_| (0, Totals::default())).collect(),
            collisions: HashMap::new(),
            lanes: HashMap::new(),
            stacks: Vec::new(),
            last_lane: None,
            timeline: Timeline::new(limit),
            last: 0,
        }
    }

    #[inline(always)]
    fn lane(&mut self, tid: u64) -> usize {
        match self.last_lane {
            Some((previous, lane)) if previous == tid => lane,
            _ => {
                let lane = *self.lanes.entry(tid).or_insert_with(|| {
                    self.stacks.push(Vec::new());
                    self.stacks.len() - 1
                });
                self.last_lane = Some((tid, lane));
                lane
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[inline(always)]
    fn pair(&mut self, tid: u64, pc: u64, start: u64, finish: u64) -> Result<(), &'static str> {
        let lane = self.lane(tid);
        self.last = self.last.max(finish);
        let id = self.total;
        self.total += 1;
        self.complete(
            lane,
            Frame {
                id,
                pc,
                start,
                children: 0,
            },
            finish,
        )
    }

    fn record(&mut self, tid: u64, pc: u64, time: u64) -> Result<(), &'static str> {
        self.last = self.last.max(time);
        let lane = self.lane(tid);
        let stack = &mut self.stacks[lane];
        if pc != 0 {
            let id = self.total;
            self.total += 1;
            stack.push(Frame {
                id,
                pc,
                start: time,
                children: 0,
            });
        } else {
            let frame = stack.pop().ok_or("unpaired native return")?;
            return self.complete(lane, frame, time);
        }
        Ok(())
    }

    #[inline(always)]
    fn complete(&mut self, lane: usize, frame: Frame, time: u64) -> Result<(), &'static str> {
        let stack = &mut self.stacks[lane];
        let elapsed = time
            .checked_sub(frame.start)
            .ok_or("invalid native interval")?;
        let own = elapsed
            .checked_sub(frame.children)
            .ok_or("overlapping native intervals")?;
        if let Some(parent) = stack.last_mut() {
            parent.children = parent
                .children
                .checked_add(elapsed)
                .ok_or("time overflow")?;
        } else if stack.capacity() > 64 {
            // Reuse shallow stacks without retaining deep recursion on idle lanes.
            stack.shrink_to(64);
        }
        // A slot keeps its first nonzero address until the end of the run.
        // Colliding addresses always use the map, so totals never need merging.
        let (pc, direct) = &mut self.direct[slot(frame.pc)];
        if *pc == 0 {
            *pc = frame.pc;
        }
        let stat = if *pc == frame.pc {
            direct
        } else {
            self.collisions.entry(frame.pc).or_default()
        };
        stat.count += 1;
        stat.inclusive = stat.inclusive.checked_add(elapsed).ok_or("time overflow")?;
        stat.own += own;
        self.timeline.push(Call {
            id: frame.id,
            pc: frame.pc,
            thread: lane + 1,
            parent: stack.last().map(|f| f.id),
            start: frame.start,
            elapsed: Some(elapsed),
            own,
        });
        Ok(())
    }

    pub fn threads(&self) -> usize {
        self.stacks.len()
    }
    pub fn incomplete(&self) -> usize {
        self.stacks.iter().map(Vec::len).sum()
    }
    pub fn finish(mut self) -> (HashMap<u64, Totals>, Vec<Call>) {
        for (lane, stack) in self.stacks.into_iter().enumerate() {
            let mut parent = None;
            for frame in stack {
                self.timeline.push(Call {
                    id: frame.id,
                    pc: frame.pc,
                    thread: lane + 1,
                    parent,
                    start: frame.start,
                    elapsed: None,
                    own: 0,
                });
                parent = Some(frame.id);
            }
        }
        self.collisions.extend(
            self.direct
                .into_vec()
                .into_iter()
                .filter(|(pc, _)| *pc != 0),
        );
        (self.collisions, self.timeline.into_calls())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl super::super::channel::Queue {
        fn publish(&self, lane: usize, index: u64, tid: u64, pc: u64, stamp: u64) {
            let (row, thread) = self.slot(index, super::super::channel::single_writer(lane));
            if let Some(thread) = thread {
                thread.store(tid, Ordering::Relaxed);
            }
            row[1].store(pc, Ordering::Relaxed);
            #[cfg(target_os = "linux")]
            let stamp = stamp | super::super::channel::phase(index);
            row[0].store(stamp, Ordering::Release);
        }
    }

    #[test]
    fn root_reuse_and_thread_switches_preserve_totals() {
        let mut c = Capture::new(200);
        for i in 0..100 {
            for tid in [1, 2, 1] {
                c.record(tid, 100, i * 4).unwrap();
                c.record(tid, 200, i * 4 + 1).unwrap();
                c.record(tid, 0, i * 4 + 2).unwrap();
                c.record(tid, 0, i * 4 + 3).unwrap();
            }
        }
        assert_eq!(c.threads(), 2);
        assert_eq!(c.incomplete(), 0);
        for depth in 0..256 {
            c.record(1, 300, 1000 + depth).unwrap();
        }
        for depth in 0..256 {
            c.record(1, 0, 2000 + depth).unwrap();
        }
        assert!(c.stacks.iter().all(|stack| stack.capacity() <= 64));
        assert_eq!(c.total, 856);
        let (totals, _) = c.finish();
        assert_eq!(totals[&100].count, 300);
        assert_eq!(totals[&100].inclusive, 900);
        assert_eq!(totals[&100].own, 600);
        assert_eq!(totals[&200].own, 300);
    }

    #[test]
    fn colliding_addresses_keep_distinct_totals_across_threads_and_recursion() {
        let a = 1;
        let b = (2..).find(|&pc| slot(pc) == slot(a)).unwrap();
        let mut capture = Capture::new(2);
        for i in 0..1000 {
            let t = 10 * i;
            for (thread, pc, time) in [
                (1, a, t),
                (2, b, t),
                (1, b, t + 1),
                (1, b, t + 2),
                (1, 0, t + 3),
                (1, 0, t + 4),
                (2, 0, t + 6),
                (1, 0, t + 8),
            ] {
                capture.record(thread, pc, time).unwrap();
            }
        }
        let (stats, calls) = capture.finish();
        assert_eq!(calls.len(), 2);
        assert_eq!(stats.len(), 2);
        for (pc, expected) in [(a, (1000, 8000, 5000)), (b, (3000, 10000, 9000))] {
            let s = &stats[&pc];
            assert_eq!((s.count, s.inclusive, s.own), expected);
        }
    }

    #[test]
    fn whole_run_totals_survive_compaction_and_interleaved_threads() {
        for limit in [1, 2, 3, 4, 5, 9, 16, 37, 64, 512, 1000, 2048, 20000] {
            let mut c = Capture::new(limit);
            c.record(1, 100, 1).unwrap();
            c.record(2, 200, 2).unwrap();
            for n in 0..50_000 {
                c.record(1, 300, 3 + n * 3).unwrap();
                c.record(1, 0, 5 + n * 3).unwrap();
            }
            c.record(2, 0, 150_003).unwrap();
            c.record(1, 400, 150_004).unwrap();
            c.record(1, 0, 150_005).unwrap();
            c.record(1, 0, 150_006).unwrap();
            assert_eq!(c.total, 50_003);
            assert_eq!(c.incomplete(), 0);
            let (totals, calls) = c.finish();
            assert_eq!(totals[&300].count, 50_000);
            assert_eq!(totals[&300].own, 100_000);
            assert_eq!(totals[&100].own, 50_004);
            assert_eq!(totals[&200].inclusive, 150_001);
            assert!(calls.len() <= limit);
            assert!(calls.iter().all(|call| call.elapsed.is_some()));
            assert_eq!(calls.last().unwrap().pc, 400);
            assert!(calls.windows(2).all(|w| w[0].id < w[1].id));
            if limit >= 2 {
                assert_eq!(calls[0].elapsed, Some(150_005));
            }
            if limit >= 64 {
                assert!(calls.iter().any(|c| (20_000..30_000).contains(&c.id)));
            }
        }
    }

    #[test]
    fn out_of_order_queues_keep_chronological_edges() {
        for limit in [1, 2, 3, 8, 32, 100] {
            let mut capture = Capture::new(limit);
            for i in (1..=100).rev() {
                capture.record(i, i, i * 10).unwrap();
                capture.record(i, 0, i * 10 + 1).unwrap();
            }
            let (_, mut calls) = capture.finish();
            calls.sort_by_key(|c| c.start);
            assert!(calls.len() <= limit);
            assert_eq!(calls.last().unwrap().pc, 100);
            if limit >= 2 {
                assert_eq!(calls[0].pc, 1);
            }
            if limit == 100 {
                assert_eq!(calls.len(), 100);
            }
        }
    }

    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    #[test]
    fn only_the_initial_thread_uses_the_single_writer_lane() {
        use super::super::channel::SHARDS;
        let dir = tempfile::tempdir().unwrap();
        let queue = Channel::create(&dir.path().join("queue")).unwrap();
        let log = queue.log();
        log.primary.store(0x1000, Ordering::Relaxed);
        assert_eq!(log.shard(0x1000), 0);
        let primary = &log.queues[0];
        primary.publish(0, 0, 0x1000, 123, 42);
        assert_eq!(read(log, 0, 0), Some((42, 0x1000, 123)));
        let mut occupied = [false; SHARDS];
        for tid in (0x2000..0x100000).step_by(4096) {
            let lane = log.shard(tid);
            assert!((1..SHARDS).contains(&lane));
            occupied[lane] = true;
        }
        assert!(occupied[1..].iter().all(|&used| used));
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn primary_and_worker_slots_are_cleared_before_reuse() {
        use super::super::channel::CAPACITY;
        let dir = tempfile::tempdir().unwrap();
        let channel = Channel::create(&dir.path().join("queue")).unwrap();
        let log = channel.log();
        log.primary.store(0x1000, Ordering::Relaxed);
        for tid in [0x1000, 0x2000] {
            let lane = log.shard(tid);
            let queue = &log.queues[lane];
            for lap in 0..4 {
                let start = lap * CAPACITY as u64;
                let ticks = 100 + start;
                queue.publish(lane, start + 1, tid, 0, ticks + 1);
                assert_eq!(read(log, lane, start), None);
                queue.publish(lane, start, tid, 33, ticks);
                assert_eq!(read(log, lane, start), Some((ticks, tid, 33)));
                assert_eq!(read(log, lane, start + 1), Some((ticks + 1, tid, 0)));
                assert_eq!(read(log, lane, start + 1), None);
            }
        }
    }

    #[test]
    fn colliding_threads_and_reversed_queue_order_preserve_times() {
        let dir = tempfile::tempdir().unwrap();
        let q = Channel::create(&dir.path().join("queue")).unwrap();
        let log = q.log();
        log.numerator.store(1, Ordering::Relaxed);
        log.denominator.store(1, Ordering::Relaxed);
        log.state.store(ACTIVE, Ordering::Release);
        let a = 1;
        let b = (2..100).find(|&t| log.shard(t) == log.shard(a)).unwrap();
        let c = (2..100).find(|&t| log.shard(t) > log.shard(a)).unwrap();
        for (tid, pc, stamp) in [
            (a, 100, 12),
            (b, 101, 14),
            (a, 102, 18),
            (a, 0, 20),
            (b, 0, 22),
            (a, 0, 24),
            (c, 103, 1),
            (c, 0, 10),
        ] {
            let queue = &log.queues[log.shard(tid)];
            let i = queue.next.0.fetch_add(1, Ordering::Relaxed);
            queue.publish(log.shard(tid), i, tid, pc, stamp);
        }
        let capture = q.collect(0, 2, &AtomicBool::new(true)).unwrap();
        assert_eq!(capture.threads(), 3);
        assert_eq!(capture.total, 4);
        assert_eq!(capture.incomplete(), 0);
        assert_eq!(capture.lost, 0);
        let (totals, mut calls) = capture.finish();
        assert_eq!(totals[&100].inclusive, 12);
        assert_eq!(totals[&100].own, 10);
        assert_eq!(totals[&101].own, 8);
        assert_eq!(totals[&102].own, 2);
        assert_eq!(totals[&103].own, 9);
        calls.sort_by_key(|c| c.start);
        assert_eq!(calls.iter().map(|c| c.pc).collect::<Vec<_>>(), [103, 102]);
    }

    #[test]
    fn scaling_preserves_absolute_rounding_and_zero_length_intervals() {
        for (n, d) in [(125, 3), (1, 1), (1_000_000_000, 10_000_000)] {
            let dir = tempfile::tempdir().unwrap();
            let q = Channel::create(&dir.path().join("queue")).unwrap();
            let log = q.log();
            log.numerator.store(n, Ordering::Relaxed);
            log.denominator.store(d, Ordering::Relaxed);
            log.state.store(ACTIVE, Ordering::Release);
            let queue = &log.queues[0];
            for (i, (ticks, pc)) in [(2, 100), (3, 101), (3, 0), (4, 0)].into_iter().enumerate() {
                queue.publish(0, i as u64, 0, pc, ticks);
            }
            queue.next.0.store(4, Ordering::Relaxed);
            let c = q.collect(1, 10, &AtomicBool::new(true)).unwrap();
            let (totals, calls) = c.finish();
            assert_eq!(totals[&100].own, (4 * n / d) - (2 * n / d));
            assert_eq!(totals[&101].count, 1);
            assert_eq!(totals[&101].inclusive, 0);
            assert_eq!(calls[1].parent, Some(0));
            assert_eq!(calls[0].start, 2 * n / d - 1);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn paired_read_matches_individual_transitions_with_shared_and_nested_frames() {
        let dir = tempfile::tempdir().unwrap();
        let q = Channel::create(&dir.path().join("queue")).unwrap();
        let log = q.log();
        log.numerator.store(1, Ordering::Relaxed);
        log.denominator.store(1, Ordering::Relaxed);
        log.state.store(ACTIVE, Ordering::Release);
        let a = 1;
        let lane = log.shard(a);
        let b = (2..100).find(|&tid| log.shard(tid) == lane).unwrap();
        let queue = &log.queues[lane];
        let mut reference = Capture::new(50);
        let rows = [
            (a, 1, 1),
            (b, 2, 2),
            (a, 3, 3),
            (b, 0, 4),
            (a, 4, 6),
            (a, 0, 6),
            (a, 0, 7),
            (b, 2, 9),
            (b, 0, 12),
            (a, 0, 13),
            (b, 5, 15),
        ];
        for (i, (tid, pc, stamp)) in rows.into_iter().enumerate() {
            reference.record(tid, pc, stamp).unwrap();
            queue.publish(lane, i as u64, tid, pc, stamp);
        }
        queue.next.0.store(rows.len() as u64, Ordering::Relaxed);
        let paired = q.collect(0, 50, &AtomicBool::new(true)).unwrap();
        assert_eq!(paired.incomplete(), 1);
        let (expected, calls) = reference.finish();
        let (actual, got) = paired.finish();
        assert_eq!(actual.len(), expected.len());
        for (pc, s) in expected {
            let v = &actual[&pc];
            assert_eq!((s.count, s.inclusive, s.own), (v.count, v.inclusive, v.own));
        }
        let signature = |e: &Call| (e.id, e.thread, e.pc, e.parent, e.start, e.elapsed, e.own);
        assert!(calls.iter().map(signature).eq(got.iter().map(signature)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn publication_requires_the_current_lap_even_when_reservations_arrive_out_of_order() {
        use super::super::channel::CAPACITY;
        let dir = tempfile::tempdir().unwrap();
        let q = Channel::create(&dir.path().join("queue")).unwrap();
        let log = q.log();
        let tid = 0x1234;
        let lane = log.shard(tid);
        let queue = &log.queues[lane];
        let stamp = i64::MAX as u64;
        for lap in 0..5 {
            let start = lap * CAPACITY as u64;
            assert_eq!(read(log, lane, start), None);
            queue.publish(lane, start + 1, tid, 0, stamp);
            assert_eq!(read(log, lane, start), None);
            queue.publish(lane, start, tid, u64::MAX, stamp - 1);
            assert_eq!(read(log, lane, start), Some((stamp - 1, tid, u64::MAX)));
            assert_eq!(read(log, lane, start + 1), Some((stamp, tid, 0)));
        }
    }

    #[cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
    #[test]
    fn a_hole_after_wrap_cannot_replay_an_old_call() {
        use super::super::channel::CAPACITY;
        let dir = tempfile::tempdir().unwrap();
        let q = Channel::create(&dir.path().join("queue")).unwrap();
        let log = q.log();
        log.numerator.store(1, Ordering::Relaxed);
        log.denominator.store(1, Ordering::Relaxed);
        log.state.store(ACTIVE, Ordering::Release);
        let queue = &log.queues[0];
        let done = AtomicBool::new(false);
        let capture = std::thread::scope(|scope| {
            let reader = scope.spawn(|| q.collect(0, 64, &done));
            for i in 0..CAPACITY as u64 * 3 {
                let start = std::time::Instant::now();
                while i >= queue.consumed.0.load(Ordering::Acquire) + CAPACITY as u64 {
                    if start.elapsed() > Duration::from_secs(5) {
                        done.store(true, Ordering::Release);
                        panic!("reader stalled");
                    }
                    std::thread::yield_now();
                }
                queue.next.0.store(i + 1, Ordering::Relaxed);
                queue.publish(0, i, 0, if i.is_multiple_of(2) { 123 } else { 0 }, i + 1);
            }
            // A reservation with no release store must remain a loss.
            queue
                .next
                .0
                .store(3 * CAPACITY as u64 + 1, Ordering::Relaxed);
            done.store(true, Ordering::Release);
            reader.join().unwrap().unwrap()
        });
        assert_eq!(capture.lost, 1);
        assert_eq!(capture.incomplete(), 0);
        assert_eq!(capture.total, 3 * CAPACITY as u64 / 2);
        let (stats, _) = capture.finish();
        let stat = &stats[&123];
        let count = 3 * CAPACITY as u64 / 2;
        assert_eq!(
            (stat.count, stat.own, stat.inclusive),
            (count, count, count)
        );
    }

    #[test]
    fn interrupted_publication_is_not_a_completed_call() {
        let dir = tempfile::tempdir().unwrap();
        let q = Channel::create(&dir.path().join("queue")).unwrap();
        let log = q.log();
        log.numerator.store(1, Ordering::Relaxed);
        log.denominator.store(1, Ordering::Relaxed);
        log.state.store(ACTIVE, Ordering::Release);
        log.queues[0].next.0.store(3, Ordering::Relaxed);
        log.queues[0].publish(0, 0, 0, 101, 42);
        log.queues[0].publish(0, 2, 0, 0, 48);
        let c = q.collect(40, 100, &AtomicBool::new(true)).unwrap();
        assert_eq!(c.total, 1);
        assert_eq!(c.incomplete(), 1);
        assert_eq!(c.lost, 2);
        let (totals, _) = c.finish();
        assert!(totals.is_empty());
    }

    #[test]
    fn sorted_and_shuffled_batches_keep_the_same_ties_and_spike() {
        for limit in [1, 2, 3, 9, 23, 257, 20_000] {
            let compact = |reversed: bool| {
                let mut timeline = Timeline::new(limit);
                let len = 2 * limit as u64;
                for i in 0..len {
                    let id = if reversed { len - 1 - i } else { i };
                    let own = if id == len / 2 { 1000 } else { id % 7 };
                    timeline.push(Call {
                        id,
                        pc: 1,
                        thread: 1,
                        parent: None,
                        start: id / 3,
                        elapsed: Some(own),
                        own,
                    });
                }
                if !reversed {
                    assert_eq!(timeline.keys.capacity(), 0);
                }
                timeline
                    .into_calls()
                    .into_iter()
                    .map(|c| c.id)
                    .collect::<Vec<_>>()
            };
            assert_eq!(compact(false), compact(true));
        }
    }

    #[test]
    fn compaction_preserves_tied_edges_and_middle_blocks() {
        let mut timeline = Timeline::new(23);
        for id in 0..1000 {
            let own = if id == 397 { 900 } else { id % 7 + 1 };
            timeline.push(Call {
                id,
                pc: 1,
                thread: 1,
                parent: None,
                start: (id * 179 % 1000) / 3,
                elapsed: Some(own),
                own,
            });
        }
        // Golden selection from the full-record partitioner with the same
        // timestamp ties, out-of-order arrivals and isolated self-time spike.
        let ids: Vec<_> = timeline.into_calls().into_iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [
                0, 6, 149, 155, 160, 162, 209, 275, 286, 324, 396, 397, 419, 481, 575, 581, 653,
                743, 766, 858, 905, 942
            ]
        );
    }

    #[test]
    fn middle_spike_survives_thinning_without_duplicate_intervals() {
        let mut c = Capture::new(64);
        c.record(1, 99, 0).unwrap();
        c.record(1, 100, 1).unwrap();
        let mut now = 2;
        for i in 0..10_000 {
            c.record(1, if i == 5001 { 900 } else { 200 + i % 2 }, now)
                .unwrap();
            now += if i == 5001 { 50_000 } else { 10 };
            c.record(1, 0, now).unwrap();
            now += 1;
        }
        c.record(1, 0, now).unwrap();
        c.record(1, 0, now + 1).unwrap();
        let (totals, calls) = c.finish();
        assert_eq!(totals[&900].count, 1);
        assert!(calls.len() <= 64);
        assert_eq!(calls.iter().filter(|c| c.pc == 900).count(), 1);
        assert!(calls.windows(2).all(|p| p[0].id < p[1].id));
        let middle = &calls[8..calls.len() - 16];
        assert!(middle.iter().any(|c| c.pc == 200));
        assert!(middle.iter().any(|c| c.pc == 201));
    }

    #[test]
    fn invalid_clock_and_orphan_returns_fail() {
        let mut c = Capture::new(10);
        assert!(c.record(1, 0, 5).is_err());
        c.record(1, 42, 10).unwrap();
        assert!(c.record(1, 0, 6).is_err());
    }
}
