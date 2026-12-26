//! Consume published transitions while the application runs. Only the timeline
//! is compacted. Open frames and function totals live independently of it.
use super::channel::{ACTIVE, BYTES, CAPACITY, FAILED, Log, READY};
use memmap2::MmapRaw;
use std::{
    collections::{HashMap, VecDeque},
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

fn drain(log: &Log, origin: u64, limit: usize, done: &AtomicBool) -> Result<Capture, &'static str> {
    let mut capture = Capture::new(limit);
    let mut cursor = 0;
    loop {
        let finished = done.load(Ordering::Acquire);
        let end = log.next.0.load(Ordering::Relaxed);
        let from = cursor;
        while cursor < end {
            let row = &log.rows[cursor as usize % CAPACITY];
            let stamp = row[0].load(Ordering::Acquire);
            if stamp == 0 {
                break;
            }
            let time = stamp.checked_sub(origin).ok_or("invalid native clock")?;
            let tid = row[1].load(Ordering::Relaxed);
            let pc = row[2].load(Ordering::Relaxed);
            capture.record(tid, pc, time)?;
            row[0].store(0, Ordering::Relaxed);
            cursor += 1;
            if cursor.is_multiple_of(256) {
                log.consumed.0.store(cursor, Ordering::Release);
            }
        }
        if cursor != from {
            log.consumed.0.store(cursor, Ordering::Release);
        }
        if finished {
            if log.state.load(Ordering::Acquire) != ACTIVE || cursor == 0 {
                return Err("native trace did not start or its reader stalled");
            }
            capture.base = log.base.load(Ordering::Relaxed);
            capture.lost = end - cursor;
            capture.waits = log.wait_count.load(Ordering::Relaxed);
            capture.wait_ns = log.wait_ns.load(Ordering::Relaxed);
            return Ok(capture);
        }
        if cursor == from {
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
}

// Keep the first and most recent ranges at full resolution. As older calls
// leave the tail, retain progressively sparser blocks of adjacent entries.
struct Timeline {
    head: Vec<Call>,
    middle: Vec<Call>,
    tail: VecDeque<Call>,
    prefix: usize,
    budget: usize,
    suffix: usize,
    stride: u64,
    block: u64,
    longest: Option<(u64, Call)>,
}
impl Timeline {
    fn new(limit: usize) -> Self {
        let prefix = (limit / 8).max(1).min(limit - 1);
        let suffix = (limit / 4).max(1);
        let budget = limit - prefix - suffix;
        Self {
            head: Vec::new(),
            middle: Vec::new(),
            tail: VecDeque::new(),
            prefix,
            budget,
            suffix,
            stride: 1,
            longest: None,
            block: (budget / 32).clamp(1, 32) as u64,
        }
    }

    fn push(&mut self, call: Call) {
        if self.head.len() < self.prefix {
            self.head.push(call);
            return;
        }
        self.tail.push_back(call);
        if self.tail.len() <= self.suffix {
            return;
        }
        let old = self.tail.pop_front().unwrap();
        if self.budget == 0 {
            return;
        }
        // Mix block indices so doubling the stride cannot phase-lock to a
        // power-of-two workload period. Whole-run totals never use this selection.
        let block = |id: u64| {
            let mut x = (id - self.prefix as u64) / self.block;
            x = x.wrapping_add(0x9e3779b97f4a7c15);
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
            x ^ (x >> 31)
        };
        if !block(old.id).is_multiple_of(self.stride) {
            return;
        }
        while self.middle.len() >= self.budget {
            self.stride *= 2;
            self.middle
                .retain(|c| block(c.id).is_multiple_of(self.stride));
            if !block(old.id).is_multiple_of(self.stride) {
                return;
            }
        }
        self.middle.push(old);
    }

    fn finish(&mut self, id: u64, elapsed: u64) {
        let call = if id < self.head.len() as u64 {
            self.head.get_mut(id as usize)
        } else if let Some(first) = self.tail.front()
            && id >= first.id
        {
            self.tail.get_mut((id - first.id) as usize)
        } else {
            self.middle
                .binary_search_by_key(&id, |c| c.id)
                .ok()
                .map(|i| &mut self.middle[i])
        };
        if let Some(call) = call {
            call.elapsed = Some(elapsed);
        }
    }

    fn observe_duration(&mut self, call: Call, own: u64) {
        if call.id >= self.prefix as u64
            && self.budget > 0
            && self.longest.as_ref().is_none_or(|(time, _)| own > *time)
        {
            self.longest = Some((own, call));
        }
    }

    fn into_calls(mut self) -> Vec<Call> {
        if let Some((_, call)) = self.longest.take() {
            let present = self
                .head
                .iter()
                .chain(&self.middle)
                .chain(&self.tail)
                .any(|c| c.id == call.id);
            if !present {
                if self.middle.len() == self.budget {
                    self.middle.pop();
                }
                let at = self.middle.partition_point(|c| c.id < call.id);
                self.middle.insert(at, call);
            }
        }
        self.head.append(&mut self.middle);
        self.head.extend(self.tail);
        self.head
    }
}

pub(super) struct Capture {
    pub base: u64,
    pub lost: u64,
    pub waits: u64,
    pub wait_ns: u64,
    pub total: u64,
    pub totals: HashMap<u64, Totals>,
    lanes: HashMap<u64, usize>,
    stacks: Vec<Vec<Frame>>,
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
            totals: HashMap::new(),
            lanes: HashMap::new(),
            stacks: Vec::new(),
            timeline: Timeline::new(limit),
            last: 0,
        }
    }

    fn record(&mut self, tid: u64, pc: u64, time: u64) -> Result<(), &'static str> {
        self.last = self.last.max(time);
        let lane = *self.lanes.entry(tid).or_insert_with(|| {
            self.stacks.push(Vec::new());
            self.stacks.len() - 1
        });
        let stack = &mut self.stacks[lane];
        if pc != 0 {
            let id = self.total;
            self.total += 1;
            self.timeline.push(Call {
                id,
                pc,
                thread: lane + 1,
                parent: stack.last().map(|f| f.id),
                start: time,
                elapsed: None,
            });
            stack.push(Frame {
                id,
                pc,
                start: time,
                children: 0,
            });
        } else {
            let frame = stack.pop().ok_or("unpaired native return")?;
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
            } else {
                // The OS can retire this thread before another entry arrives.
                stack.shrink_to_fit();
            }
            let stat = self.totals.entry(frame.pc).or_default();
            stat.count += 1;
            stat.inclusive = stat.inclusive.checked_add(elapsed).ok_or("time overflow")?;
            stat.own += own;
            self.timeline.finish(frame.id, elapsed);
            self.timeline.observe_duration(
                Call {
                    id: frame.id,
                    pc: frame.pc,
                    thread: lane + 1,
                    parent: stack.last().map(|f| f.id),
                    start: frame.start,
                    elapsed: Some(elapsed),
                },
                own,
            );
        }
        Ok(())
    }

    pub fn threads(&self) -> usize {
        self.stacks.len()
    }
    pub fn incomplete(&self) -> usize {
        self.stacks.iter().map(Vec::len).sum()
    }
    pub fn calls(self) -> Vec<Call> {
        self.timeline.into_calls()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(c.totals[&300].count, 50_000);
            assert_eq!(c.totals[&300].own, 100_000);
            assert_eq!(c.totals[&100].own, 50_004);
            assert_eq!(c.totals[&200].inclusive, 150_001);
            let calls = c.calls();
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
    fn interrupted_publication_is_not_a_completed_call() {
        let dir = tempfile::tempdir().unwrap();
        let q = Channel::create(&dir.path().join("queue")).unwrap();
        let log = q.log();
        log.state.store(ACTIVE, Ordering::Release);
        log.next.0.store(3, Ordering::Relaxed);
        log.rows[0][2].store(101, Ordering::Relaxed);
        log.rows[0][0].store(42, Ordering::Release);
        log.rows[2][0].store(48, Ordering::Release);
        let c = q.collect(40, 100, &AtomicBool::new(true)).unwrap();
        assert_eq!(c.total, 1);
        assert_eq!(c.incomplete(), 1);
        assert_eq!(c.lost, 2);
        assert!(c.totals.is_empty());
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
        assert_eq!(c.totals[&900].count, 1);
        let calls = c.calls();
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
