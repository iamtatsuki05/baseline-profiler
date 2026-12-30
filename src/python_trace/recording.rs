use std::collections::HashMap;

// These rows cross into Python as packed integers at close. No frame or code
// pointer leaves this module in a recording.
pub type Event = [u64; 9];
pub type Total = [u64; 4];
pub const ROOT: u64 = u64::MAX;

#[derive(Default, Clone, Copy)]
pub struct Frame {
    pub address: usize,
    pub code: usize,
    pub generation: u64,
}

pub struct Call {
    pub frame: Frame,
    pub function: u64,
    pub site: u64,
    pub line: i64,
    pub flags: u64,
}

struct Open {
    frame: Frame,
    id: u64,
    function: u64,
    start: u64,
    children: u64,
}

#[derive(Default)]
struct Thread {
    number: u64,
    stack: Vec<Open>,
    // Only a cached decorator can suppress an activation. Its first cache
    // miss uses the enclosing explicit span, including when it recurses.
    wrappers: Vec<(u64, usize)>,
}

#[derive(Default)]
pub struct Recording {
    pub events: Vec<Event>,
    pub totals: Vec<Total>,
    pub calls: u64,
    pub current: u64,
    other: HashMap<u64, Thread>,
    thread: Thread,
    interrupted: u64,
    order: u64,
    limit: usize,
    shift: u32,
}

impl Recording {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    pub fn active(&self, tid: u64) -> bool {
        self.current == tid || self.other.contains_key(&tid)
    }

    pub fn switch(&mut self, tid: u64, number: u64) {
        if self.current == tid {
            return;
        }
        let next = self.other.remove(&tid).unwrap_or_else(|| Thread {
            number,
            ..Thread::default()
        });
        let old = std::mem::replace(&mut self.thread, next);
        if !old.stack.is_empty() {
            self.other.insert(self.current, old);
        }
        self.current = tid;
    }

    pub fn suppressed(&mut self, code: usize) -> bool {
        if let Some((_, target)) = self.thread.wrappers.last_mut()
            && *target == code
        {
            *target = 0;
            return true;
        }
        false
    }

    #[inline(always)]
    pub fn enter(&mut self, call: Call, now: u64, suppress: usize) -> u64 {
        let id = self.calls;
        self.calls += 1;
        let stack = &mut self.thread.stack;
        let parent = stack.last().map_or(ROOT, |p| p.id);
        stack.push(Open {
            frame: call.frame,
            id,
            function: call.function,
            start: now,
            children: 0,
        });
        if suppress != 0 {
            self.thread.wrappers.push((id, suppress));
        }

        // Keep the same power-of-two stride and most recent call as Recorder.retain.
        if self.limit == 1
            || self
                .events
                .last()
                .is_some_and(|e| e[0] & ((1 << self.shift) - 1) != 0)
        {
            self.events.pop();
        } else if self.events.len() == self.limit {
            self.shift += 1;
            self.events.retain(|e| e[0] & ((1 << self.shift) - 1) == 0);
        }
        self.events.push([
            id,
            parent,
            call.function,
            call.site,
            call.line as u64,
            now,
            0,
            self.thread.number,
            call.flags,
        ]);
        id
    }

    pub fn caller(&self, tid: u64, address: usize) -> Option<Frame> {
        self.thread
            .stack
            .last()
            .filter(|f| self.current == tid && f.frame.address == address)
            .map(|f| f.frame)
    }

    #[inline(always)]
    pub fn returning(&self, frame: usize, code: Option<usize>) -> Option<u64> {
        self.thread
            .stack
            .iter()
            .rev()
            .find(|f| f.frame.address == frame)
            .filter(|f| code.is_none_or(|c| c == f.frame.code))
            .map(|f| f.id)
    }

    #[inline(always)]
    pub fn end(&mut self, id: u64, now: u64) {
        let owner = if self.thread.stack.last().is_some_and(|e| e.id == id) {
            &mut self.thread
        } else {
            // A span may be closed by another thread, even after its owner exits.
            let Some(owner) = std::iter::once(&mut self.thread)
                .chain(self.other.values_mut())
                .find(|t| t.stack.iter().any(|e| e.id == id))
            else {
                return;
            };
            if owner.stack.last().is_none_or(|e| e.id != id) {
                self.interrupted += owner.stack.len() as u64;
                owner.stack.clear();
                owner.wrappers.clear();
                return;
            }
            owner
        };
        if owner.wrappers.last().is_some_and(|w| w.0 == id) {
            owner.wrappers.pop();
        }
        let active = owner.stack.pop().unwrap();
        let duration = now.saturating_sub(active.start);
        if let Some(parent) = owner.stack.last_mut() {
            parent.children += duration;
        }
        // The provisional last event rounds up, an evicted one fails the ID check.
        let index = if self.limit == 1 {
            0
        } else {
            id.div_ceil(1 << self.shift) as usize
        };
        if let Some(e) = self.events.get_mut(index).filter(|e| e[0] == id) {
            e[6] = duration;
            e[8] |= 1;
        }

        let key = active.function as usize;
        if key >= self.totals.len() {
            self.totals.resize(key + 1, [0; 4]);
        }
        let row = &mut self.totals[key];
        if row[0] == 0 {
            self.order += 1;
            row[3] = self.order;
        }
        row[0] += 1;
        row[1] += duration;
        row[2] += duration.saturating_sub(active.children);
    }

    pub fn end_span(&mut self, id: u64, now: u64) {
        self.end(id, now);
        // A span closed from another thread can leave an empty owner behind.
        self.other.retain(|_, owner| !owner.stack.is_empty());
    }

    pub fn incomplete(&self) -> u64 {
        self.interrupted
            + self.thread.stack.len() as u64
            + self
                .other
                .values()
                .map(|t| t.stack.len() as u64)
                .sum::<u64>()
    }
}
