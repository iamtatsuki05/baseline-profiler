//! In-process Python call accounting. The controller owns path policy,
//! thread lifetimes and display strings. Only numeric rows cross back at close.
mod ffi;
mod recording;
use ffi::{Object, Owned, Result};
use recording::{Call, Recording};
use std::cell::{Cell, RefCell};
use std::ptr::null_mut;

const CACHE: usize = 8192;
const PROFILE_CALL: i32 = 0;
const PROFILE_RETURN: i32 = 3;
struct Entry {
    lines: [(i32, i32); 4],
    code: Owned,
    id: u64,
}

struct Trace {
    control: Owned,
    none: Owned,
    call: Owned,
    ret: Owned,
    origin: u64,
    custom_clock: Cell<bool>,
    stopped: Cell<bool>,
    codes: RefCell<Vec<Option<Entry>>>,
    recording: RefCell<Recording>,
}

fn code_slot(code: Object) -> usize {
    ((code as usize) >> 4).wrapping_mul(0x9e3779b97f4a7c15) >> (64 - CACHE.trailing_zeros())
}

impl Trace {
    fn identify(&self, code: Object) -> Result<u64> {
        let k = code_slot(code);
        if let Some(entry) = &self.codes.borrow()[k] {
            // A code address can be reused. A weak reference validates a hit
            // without pinning constants in a dynamically unloaded module.
            let live = Owned(unsafe { ffi::PyObject_CallNoArgs(entry.code.0) }).checked()?;
            if live.0 == code {
                return Ok(entry.id);
            }
        }
        let id = Owned(unsafe {
            ffi::PyObject_CallMethod(self.control.0, c"resolve".as_ptr(), c"O".as_ptr(), code)
        })
        .integer()?;
        let weak = Owned(unsafe { ffi::PyWeakref_NewRef(code, null_mut()) }).checked()?;
        self.codes.borrow_mut()[k] = Some(Entry {
            code: weak,
            id,
            lines: [(-2, 0); 4],
        });
        Ok(id)
    }

    fn detach(&self) -> Result<()> {
        Owned(unsafe {
            ffi::PyObject_CallMethod(self.control.0, c"detach".as_ptr(), ffi::NO_ARGS)
        })
        .checked()?;
        Ok(())
    }

    fn timestamp(&self) -> Result<u64> {
        if self.custom_clock.get() {
            Owned(unsafe {
                ffi::PyObject_CallMethod(self.control.0, c"tick".as_ptr(), ffi::NO_ARGS)
            })
            .integer()
        } else {
            Ok(ffi::monotonic()?.saturating_sub(self.origin))
        }
    }

    fn select(&self, tid: u64) -> Result<()> {
        if self.recording.borrow().current != tid {
            let n = Owned(unsafe {
                ffi::PyObject_CallMethod(self.control.0, c"lane".as_ptr(), ffi::NO_ARGS)
            })
            .integer()?;
            self.recording.borrow_mut().switch(tid, n);
        }
        Ok(())
    }

    fn location(&self, frame: Object) -> Result<(u64, i64)> {
        let mut caller = Owned(unsafe { ffi::PyFrame_GetBack(frame) });
        while !caller.0.is_null() {
            let code = Owned(unsafe { ffi::PyFrame_GetCode(caller.0) }).checked()?;
            let id = self.identify(code.0)?;
            if id != 0 {
                // Each entry belongs to a live code object, even if two code
                // objects share a source label and first line.
                let offset = unsafe { ffi::PyFrame_GetLasti(caller.0) };
                let mut codes = self.codes.borrow_mut();
                let entry = codes[code_slot(code.0)].as_mut().ok_or(())?;
                let slot = &mut entry.lines[(offset as usize >> 1) & 3];
                if slot.0 != offset {
                    *slot = (offset, unsafe { ffi::PyFrame_GetLineNumber(caller.0) });
                }
                return Ok((id, i64::from(slot.1)));
            }
            caller = Owned(unsafe { ffi::PyFrame_GetBack(caller.0) });
        }
        if unsafe { ffi::PyErr_Occurred() }.is_null() {
            Ok((0, 0))
        } else {
            Err(())
        }
    }

    fn enter(&self, frame: Object) -> Result<()> {
        let code = Owned(unsafe { ffi::PyFrame_GetCode(frame) }).checked()?;
        let function = self.identify(code.0)?;
        if function == 0 {
            return Ok(());
        }
        let (site, line) = self.location(frame)?;
        let tid = ffi::thread();
        self.select(tid)?;
        if self.recording.borrow_mut().suppressed(code.0 as usize) {
            return Ok(());
        }
        let start = self.timestamp()?;
        if !self.stopped.get() {
            // A custom clock can release the GIL and switch the active lane.
            if self.custom_clock.get() {
                self.select(tid)?;
            }
            self.recording.borrow_mut().enter(
                Call {
                    frame: frame as usize,
                    function,
                    site,
                    line,
                    flags: 0,
                },
                start,
                0,
            );
        }
        Ok(())
    }

    fn exit(&self, frame: Object) -> Result<()> {
        let tid = ffi::thread();
        if !self.recording.borrow().active(tid) {
            return Ok(());
        }
        self.select(tid)?;
        let id = self.recording.borrow().returning(frame as usize);
        if let Some(id) = id {
            let now = self.timestamp()?;
            if !self.stopped.get() {
                self.recording.borrow_mut().end(id, now);
            }
        }
        Ok(())
    }
}

const NAME: &std::ffi::CStr = c"baseline_profiler.trace";
static mut METHOD: ffi::Method = ffi::method(c"trace", Some(callback));

unsafe extern "C" fn destroy(cap: Object) {
    let p = unsafe { ffi::PyCapsule_GetPointer(cap, NAME.as_ptr()) };
    if !p.is_null() {
        unsafe { drop(Box::from_raw(p.cast::<Trace>())) }
    }
}

fn using(cap: Object, action: impl FnOnce(&Trace) -> Result<Object>) -> Result<Object> {
    let destructor = unsafe { ffi::PyCapsule_GetDestructor(cap) }.ok_or(())?;
    if !std::ptr::fn_addr_eq(destructor, destroy as ffi::Destructor) {
        return Err(());
    }
    // Only a capsule created here has both the expected name and destructor.
    let p = unsafe { ffi::PyCapsule_GetPointer(cap, NAME.as_ptr()) };
    let trace = unsafe { p.cast::<Trace>().as_ref() }.ok_or(())?;
    action(trace)
}

// METH_FASTCALL receives the same three arguments as Recorder.trace.
unsafe extern "C" fn callback(cap: Object, args: *const Object, n: isize) -> Object {
    // A callback can detach itself when a different thread closes the recorder.
    // That can drop the last Python reference while this call is still running.
    let owner = unsafe { Owned::retain(cap) };
    ffi::protect(null_mut(), || {
        using(owner.0, |trace| {
            if trace.stopped.get() {
                trace.detach()?;
            } else if n == 3 {
                let event = unsafe { *args.add(1) };
                let call = event != trace.ret.0 && ffi::same_event(event, trace.call.0)?;
                if call || ffi::same_event(event, trace.ret.0)? {
                    let frame = unsafe { *args };
                    if frame != unsafe { ffi::PyEval_GetFrame() } {
                        return Err(());
                    }
                    if call {
                        trace.enter(frame)?
                    } else {
                        trace.exit(frame)?
                    }
                }
            }
            Ok(trace.none.new_ref())
        })
    })
}

// The initial thread can use the numeric CPython events directly. Threads
// started by threading and restored hooks receive the same callable above.
unsafe extern "C" fn profile(hook: Object, frame: Object, event: i32, _: Object) -> i32 {
    let owner = unsafe { Owned::retain(hook) };
    ffi::protect(-1, || {
        // activate() checked this same immutable builtin before installation.
        let cap = unsafe { ffi::PyCFunction_GetSelf(owner.0) };
        let ptr = unsafe { ffi::PyCapsule_GetPointer(cap, NAME.as_ptr()) };
        let trace = unsafe { ptr.cast::<Trace>().as_ref() }.ok_or(())?;
        if trace.stopped.get() {
            trace.detach()?
        } else {
            match event {
                PROFILE_CALL => trace.enter(frame)?,
                PROFILE_RETURN => trace.exit(frame)?,
                _ => {}
            }
        }
        Ok(0)
    })
}

unsafe extern "C" fn activate(_: Object, args: *const Object, n: isize) -> Object {
    ffi::protect(null_mut(), || {
        let [hook] = unsafe { ffi::arguments(args, n) }?;
        let cap = unsafe { ffi::PyCFunction_GetSelf(hook) };
        if cap.is_null() {
            return Err(());
        }
        using(cap, |trace| {
            unsafe { ffi::PyEval_SetProfile(profile, hook) };
            Ok(trace.none.new_ref())
        })
    })
}

fn number(value: Object) -> Result<u64> {
    unsafe { Owned::retain(value) }.integer()
}

unsafe extern "C" fn create(_: Object, args: *const Object, n: isize) -> Object {
    ffi::protect(null_mut(), || {
        let [control, none, call, ret, origin, limit, custom] = unsafe { ffi::arguments(args, n) }?;
        let origin = number(origin)?;
        let limit = number(limit)? as usize;
        let custom = number(custom)? != 0;
        if !(1..=1000000).contains(&limit) {
            return Err(());
        }
        let record = Trace {
            control: unsafe { Owned::retain(control) },
            none: unsafe { Owned::retain(none) },
            call: unsafe { Owned::retain(call) },
            ret: unsafe { Owned::retain(ret) },
            origin,
            custom_clock: Cell::new(custom),
            stopped: Cell::new(false),
            codes: RefCell::new(std::iter::repeat_with(|| None).take(CACHE).collect()),
            recording: RefCell::new(Recording::new(limit)),
        };
        let raw = Box::into_raw(Box::new(record));
        let capsule = Owned(unsafe { ffi::PyCapsule_New(raw.cast(), NAME.as_ptr(), destroy) });
        if capsule.0.is_null() {
            unsafe { drop(Box::from_raw(raw)) };
            return Err(());
        }
        let hook = unsafe { ffi::PyCFunction_NewEx(&raw mut METHOD, capsule.0, null_mut()) };
        if hook.is_null() { Err(()) } else { Ok(hook) }
    })
}

unsafe extern "C" fn clear(_: Object, args: *const Object, n: isize) -> Object {
    ffi::protect(null_mut(), || {
        let [cap] = unsafe { ffi::arguments(args, n) }?;
        using(cap, |trace| {
            trace.codes.borrow_mut().fill_with(|| None);
            Ok(trace.none.new_ref())
        })
    })
}

unsafe extern "C" fn clock(_: Object, args: *const Object, n: isize) -> Object {
    ffi::protect(null_mut(), || {
        let [cap] = unsafe { ffi::arguments(args, n) }?;
        using(cap, |trace| {
            trace.custom_clock.set(true);
            Ok(trace.none.new_ref())
        })
    })
}

unsafe extern "C" fn begin(_: Object, args: *const Object, n: isize) -> Object {
    ffi::protect(null_mut(), || {
        let [cap, function, site, defined, suppress, now, thread] =
            unsafe { ffi::arguments(args, n) }?;
        let function = number(function)?;
        let site = number(site)?;
        let flags = if number(defined)? != 0 { 4 } else { 2 };
        let suppress = number(suppress)? as usize;
        let now = number(now)?;
        let thread = number(thread)?;
        using(cap, |trace| {
            let id = {
                let mut r = trace.recording.borrow_mut();
                r.switch(ffi::thread(), thread);
                r.enter(
                    Call {
                        frame: 0,
                        function,
                        site,
                        line: 0,
                        flags,
                    },
                    now,
                    suppress,
                )
            };
            Ok(unsafe { ffi::PyLong_FromUnsignedLongLong(id) })
        })
    })
}

unsafe extern "C" fn end(_: Object, args: *const Object, n: isize) -> Object {
    ffi::protect(null_mut(), || {
        let [cap, id, now] = unsafe { ffi::arguments(args, n) }?;
        let (id, now) = (number(id)?, number(now)?);
        using(cap, |trace| {
            trace.recording.borrow_mut().end_span(id, now);
            Ok(trace.none.new_ref())
        })
    })
}

unsafe extern "C" fn freeze(_: Object, args: *const Object, n: isize) -> Object {
    ffi::protect(null_mut(), || {
        let [cap, field] = unsafe { ffi::arguments(args, n) }?;
        let field = number(field)?;
        using(cap, |trace| {
            trace.stopped.set(true);
            let mut r = trace.recording.borrow_mut();
            match field {
                0 => ffi::bytes(&std::mem::take(&mut r.events)),
                1 => ffi::bytes(&std::mem::take(&mut r.totals)),
                2 => ffi::bytes(&[[r.calls, r.incomplete()]]),
                _ => Err(()),
            }
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn PyInit__trace() -> Object {
    static mut METHODS: [ffi::Method; 8] = [
        ffi::method(c"new_trace", Some(create)),
        ffi::method(c"begin_span", Some(begin)),
        ffi::method(c"end_span", Some(end)),
        ffi::method(c"freeze", Some(freeze)),
        ffi::method(c"clear_codes", Some(clear)),
        ffi::method(c"custom_clock", Some(clock)),
        ffi::method(c"activate", Some(activate)),
        ffi::method(c"", None),
    ];
    unsafe { ffi::module((&raw mut METHODS).cast()) }
}
