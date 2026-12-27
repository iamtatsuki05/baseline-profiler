//! Runtime-independent context propagation. Context exists only during a poll or scope.
use super::{
    Cow, Event, Instant, Location, MAX_EVENTS, Recorder, Span, State, check_name, invalid,
};
use serde::Serialize;
use std::cell::{Cell, RefCell};
use std::future::{Future, poll_fn};
use std::io;
use std::marker::PhantomData;
use std::pin::pin;
use std::rc::Rc;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

pub(super) type Shared = Arc<Mutex<State>>;

#[derive(Serialize)]
pub(super) struct Task {
    id: usize,
    pub(super) parent: Option<usize>,
    name: Cow<'static, str>,
    file: &'static str,
    line: u32,
    start_ns: u64,
    duration_ns: u64,
    busy_ns: u64,
    polls: u64,
    state: &'static str,
}

#[derive(Clone)]
struct Context {
    state: Shared,
    origin: Instant,
    event: Option<usize>,
    task: Option<usize>,
}

static NEXT_LANE: AtomicU64 = AtomicU64::new(1);
thread_local! {
    static NEXT_GUARD: Cell<u64> = const { Cell::new(0) };
    static STACK: RefCell<Vec<(u64, Context)>> = const { RefCell::new(Vec::new()) };
    static LANE: u64 = NEXT_LANE.fetch_add(1, Ordering::Relaxed);
}

fn current() -> Option<Context> {
    STACK.with_borrow(|stack| stack.last().map(|(_, ctx)| ctx.clone()))
}

fn current_for(state: &Shared) -> Option<Context> {
    STACK.with_borrow(|stack| {
        stack
            .iter()
            .rev()
            .find_map(|(_, ctx)| Arc::ptr_eq(&ctx.state, state).then(|| ctx.clone()))
    })
}

fn now(origin: Instant) -> u64 {
    origin.elapsed().as_nanos() as u64
}

impl Context {
    fn for_run(run: &Recorder) -> Self {
        current_for(&run.state).unwrap_or_else(|| Self {
            state: run.state.clone(),
            origin: run.origin,
            event: None,
            task: None,
        })
    }

    fn start(
        mut self,
        name: Cow<'static, str>,
        file: &'static str,
        line: u32,
        keep_on_limit: bool,
    ) -> io::Result<Guard> {
        let mut state = self.state.lock().expect("recorder lock poisoned");
        if state.invalid_order {
            return Err(invalid("span guards were dropped out of order"));
        }
        if line == 0 || check_name(&name, 4096).is_err() {
            state.run.profile.dropped += 1;
            return Err(invalid("invalid automatic span location or name"));
        }
        let id = state.next_id();
        if state.continuous.is_none() && id >= MAX_EVENTS {
            state.run.profile.dropped += 1;
            if keep_on_limit {
                drop(state);
                return Ok(self.push(false));
            }
            return Err(invalid("recording limit of 20000 spans reached"));
        }
        let file = state
            .register_file(file)
            .inspect_err(|_| state.run.profile.dropped += 1)?;
        let event = Event {
            id,
            name,
            file,
            line,
            parent: self.event,
            task_id: self.task,
            start_ns: now(self.origin),
            duration_ns: 0,
            thread: LANE.with(|l| *l),
            kind: "span",
            complete: false,
        };
        state.add(event);
        drop(state);
        self.event = Some(id);
        Ok(self.push(true))
    }

    fn push(self, event: bool) -> Guard {
        let serial = NEXT_GUARD.with(|s| s.replace(s.get().wrapping_add(1)));
        let index = STACK.with_borrow_mut(|stack| {
            stack.push((serial, self));
            stack.len() - 1
        });
        Guard {
            serial,
            index,
            event,
            _thread: PhantomData,
        }
    }
}

// Guards are thread-affine. The executor can move the wrapped future between polls.
#[doc(hidden)]
pub struct Guard {
    serial: u64,
    index: usize,
    event: bool,
    _thread: PhantomData<Rc<()>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        STACK.with_borrow_mut(|stack| {
            if stack.get(self.index).map(|(serial, _)| *serial) != Some(self.serial) {
                return;
            }
            if self.index + 1 != stack.len() {
                for (_, c) in stack.drain(self.index..) {
                    c.state
                        .lock()
                        .expect("recorder lock poisoned")
                        .invalid_order = true;
                }
                return;
            }
            let (_, ctx) = stack.pop().unwrap();
            if self.event {
                let end = now(ctx.origin);
                let mut state = ctx.state.lock().expect("recorder lock poisoned");
                state.close(ctx.event.unwrap(), end);
            }
        });
    }
}

pub(super) fn manual<'a>(
    run: &'a Recorder,
    name: &str,
    loc: &Location<'static>,
) -> io::Result<Span<'a>> {
    Ok(Span {
        _guard: Context::for_run(run).start(
            Cow::Owned(name.to_owned()),
            loc.file(),
            loc.line(),
            false,
        )?,
        _borrow: PhantomData,
    })
}

impl Recorder {
    /// Activate automatic recording for calls made by this synchronous closure.
    /// Use [Self::task] to activate it while polling a future.
    pub fn scope<T>(&self, f: impl FnOnce() -> T) -> T {
        let _scope = Context::for_run(self).push(false);
        f()
    }

    /// Track a future from wrapping through completion, unwind or cancellation.
    /// The wrapper owns a recording handle, so it can be passed directly to an executor.
    #[track_caller]
    pub fn task<F: Future, N: Into<Cow<'static, str>>>(
        &self,
        name: N,
        future: F,
    ) -> io::Result<impl Future<Output = F::Output> + use<F, N>> {
        let name = name.into();
        let location = Location::caller();
        let task = Life::new(
            Context::for_run(self),
            name,
            location.file(),
            location.line(),
        )
        .map_err(|(_, error)| error)?;
        Ok(track(Some(Ok(task)), future))
    }
}

/// Wrap work before handing it to an executor inside an active scope.
#[track_caller]
pub fn track_task<F: Future>(name: &'static str, future: F) -> impl Future<Output = F::Output> {
    let loc = Location::caller();
    instrument(name, loc.file(), loc.line(), future)
}

#[doc(hidden)]
pub fn enter(name: &'static str, file: &'static str, line: u32) -> Option<Guard> {
    current()?
        .start(Cow::Borrowed(name), file, line, false)
        .ok()
}

#[doc(hidden)]
pub fn instrument<F: Future>(
    name: &'static str,
    file: &'static str,
    line: u32,
    future: F,
) -> impl Future<Output = F::Output> {
    let task = current().map(|ctx| {
        Life::new(ctx, Cow::Borrowed(name), file, line).map_err(|(mut ctx, _)| {
            ctx.task = None;
            ctx.event = None;
            ctx
        })
    });
    track(task, future)
}

struct Life {
    detail: Option<Task>,
    ctx: Context,
    name: Cow<'static, str>,
    file: &'static str,
    line: u32,
    outcome: &'static str,
    polls: u64,
    busy_ns: u64,
}

impl Life {
    fn new(
        mut ctx: Context,
        name: Cow<'static, str>,
        file: &'static str,
        line: u32,
    ) -> Result<Self, (Context, io::Error)> {
        let mut state = ctx.state.lock().expect("recorder lock poisoned");
        let continuous = state.continuous.is_some();
        let profile = &mut state.run.profile;
        let id = profile.tasks.len();
        if id >= MAX_EVENTS && !continuous {
            profile.dropped += 1;
            drop(state);
            return Err((ctx, invalid("recording task limit reached")));
        }
        if line == 0 || check_name(&name, 4096).is_err() {
            profile.dropped += 1;
            drop(state);
            return Err((ctx, invalid("invalid task location or name")));
        }
        let label = match state.register_file(file) {
            Ok(label) => label,
            Err(error) => {
                state.run.profile.dropped += 1;
                drop(state);
                return Err((ctx, error));
            }
        };
        let id = if let Some(c) = &mut state.continuous {
            let id = c.task_counts[0] as usize;
            c.task_counts[0] += 1;
            id
        } else {
            id
        };
        let task = Task {
            id,
            parent: ctx.task,
            name: name.clone(),
            file: label,
            line,
            start_ns: now(ctx.origin),
            duration_ns: 0,
            busy_ns: 0,
            polls: 0,
            state: "cancelled",
        };
        let detail = if continuous {
            Some(task)
        } else {
            state.run.profile.tasks.push(task);
            None
        };
        drop(state);
        ctx.task = Some(id);
        ctx.event = None;
        Ok(Self {
            detail,
            ctx,
            name,
            file,
            line,
            outcome: "cancelled",
            polls: 0,
            busy_ns: 0,
        })
    }
}

impl Drop for Life {
    fn drop(&mut self) {
        let end = now(self.ctx.origin);
        let mut s = self.ctx.state.lock().expect("recorder lock poisoned");
        let Some(id) = self.ctx.task else {
            return;
        };
        let mut detail = self.detail.take();
        let task = match detail.as_mut() {
            Some(t) => t,
            None => &mut s.run.profile.tasks[id],
        };
        task.duration_ns = end.saturating_sub(task.start_ns);
        task.state = self.outcome;
        task.polls = self.polls;
        task.busy_ns = self.busy_ns;
        if let Some(task) = detail {
            let c = s.continuous.as_mut().unwrap();
            c.task_counts[match self.outcome {
                "completed" => 1,
                "panicked" => 3,
                _ => 2,
            }] += 1;
            c.tasks.insert(id, task);
            if c.tasks.len() > MAX_EVENTS {
                let remove = *c.tasks.range(MAX_EVENTS / 4..).next().unwrap().0;
                c.tasks.remove(&remove);
            }
        }
    }
}

struct PollGuard<'a> {
    life: &'a mut Life,
    start: u64,
}
impl Drop for PollGuard<'_> {
    fn drop(&mut self) {
        let end = now(self.life.ctx.origin);
        if std::thread::panicking() {
            self.life.outcome = "panicked";
        }
        self.life.busy_ns += end.saturating_sub(self.start);
        self.life.polls += 1;
    }
}

async fn track<F: Future>(mut life: Option<Result<Life, Context>>, future: F) -> F::Output {
    let Some(life) = life.as_mut() else {
        return future.await;
    };
    let life = match life {
        Ok(life) => life,
        Err(ctx) => {
            let mut future = pin!(future);
            return poll_fn(|cx| {
                let mut ctx = ctx.clone();
                ctx.event = current_for(&ctx.state).and_then(|parent| parent.event);
                let _frame = ctx.push(false);
                future.as_mut().poll(cx)
            })
            .await;
        }
    };
    let mut future = pin!(future);
    let out = poll_fn(|cx| {
        let mut ctx = life.ctx.clone();
        if let Some(parent) = current_for(&ctx.state) {
            ctx.event = parent.event;
        }
        let _frame = ctx
            .start(life.name.clone(), life.file, life.line, true)
            .ok();
        let _poll = PollGuard {
            start: now(life.ctx.origin),
            life,
        };
        future.as_mut().poll(cx)
    })
    .await;
    life.outcome = "completed";
    out
}
