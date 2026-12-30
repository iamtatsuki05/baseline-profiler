//! The command ships one dynamic library for GIL builds of CPython. Link
//! against the running interpreter's public API, never a second libpython.
use std::ffi::{c_char, c_int, c_void};
use std::ptr;

pub type Object = *mut c_void;
pub type Result<T> = std::result::Result<T, ()>;
pub type Callback = unsafe extern "C" fn(Object, *const Object, isize) -> Object;
pub type Destructor = unsafe extern "C" fn(Object);

#[repr(C)]
pub struct Method {
    pub name: *const c_char,
    pub callback: Option<Callback>,
    pub flags: c_int,
    pub doc: *const c_char,
}
#[repr(C)]
struct Timespec {
    seconds: i64,
    nanoseconds: i64,
}

unsafe extern "C" {
    pub fn PyLong_FromUnsignedLongLong(n: u64) -> Object;
    pub fn PyEval_SetProfile(
        callback: unsafe extern "C" fn(Object, Object, c_int, Object) -> c_int,
        state: Object,
    );
    pub fn PyCFunction_GetSelf(function: Object) -> Object;
    pub fn PyFrame_GetLasti(frame: Object) -> c_int;
    pub fn PyCFunction_NewEx(method: *mut Method, owner: Object, module: Object) -> Object;
    pub fn PyCapsule_New(pointer: Object, name: *const c_char, drop: Destructor) -> Object;
    pub fn PyCapsule_GetPointer(capsule: Object, name: *const c_char) -> Object;
    pub fn PyCapsule_GetDestructor(capsule: Object) -> Option<Destructor>;
    pub fn PyFrame_GetCode(frame: Object) -> Object;
    pub fn PyFrame_GetBack(frame: Object) -> Object;
    pub fn PyFrame_GetLineNumber(frame: Object) -> c_int;
    pub fn PyObject_RichCompareBool(left: Object, right: Object, op: c_int) -> c_int;
    pub fn PyEval_GetFrame() -> Object;
    pub fn PyThread_get_thread_ident() -> std::ffi::c_ulong;
    pub fn Py_IncRef(value: Object);
    fn Py_DecRef(value: Object);
    fn PyThreadState_Get() -> Object;
    fn PyThreadState_GetID(state: Object) -> u64;
    pub fn PyObject_CallMethod(
        obj: Object,
        name: *const c_char,
        format: *const c_char,
        ...
    ) -> Object;
    pub fn PyObject_CallNoArgs(obj: Object) -> Object;
    fn PyLong_AsLongLong(value: Object) -> i64;
    pub fn PyWeakref_NewRef(value: Object, callback: Object) -> Object;
    fn PyBytes_FromStringAndSize(data: *const c_char, size: isize) -> Object;
    pub fn PyErr_Occurred() -> Object;
    fn PyErr_SetString(exception: Object, message: *const c_char);
    static mut PyExc_RuntimeError: Object;
    fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
}

// All entry points are called by CPython with the GIL held.
// Drop only owned references, outside any borrow that could survive a callback.
pub struct Owned(pub Object);
impl Owned {
    pub unsafe fn retain(obj: Object) -> Self {
        unsafe { Py_IncRef(obj) };
        Self(obj)
    }
    pub fn checked(self) -> Result<Self> {
        if self.0.is_null() { Err(()) } else { Ok(self) }
    }
    pub fn integer(self) -> Result<u64> {
        let n = unsafe { PyLong_AsLongLong(self.checked()?.0) };
        u64::try_from(n).map_err(|_| ())
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { Py_DecRef(self.0) }
        }
    }
}

pub fn thread() -> u64 {
    unsafe { PyThreadState_GetID(PyThreadState_Get()) }
}

pub fn monotonic() -> Result<u64> {
    let mut t = Timespec {
        seconds: 0,
        nanoseconds: 0,
    };
    // Matches time.monotonic_ns(), including its treatment of suspended time.
    let clock = if cfg!(target_os = "macos") { 8 } else { 1 };
    if unsafe { clock_gettime(clock, &mut t) } != 0 {
        return Err(());
    }
    Ok(t.seconds as u64 * 1_000_000_000 + t.nanoseconds as u64)
}

pub fn bytes<const N: usize>(rows: &[[u64; N]]) -> Result<Object> {
    let result = unsafe {
        PyBytes_FromStringAndSize(rows.as_ptr().cast(), std::mem::size_of_val(rows) as isize)
    };
    if result.is_null() {
        Err(())
    } else {
        Ok(result)
    }
}

pub fn protect<T: Copy>(on_error: T, f: impl FnOnce() -> Result<T>) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(v)) => v,
        _ => {
            unsafe {
                if PyErr_Occurred().is_null() {
                    PyErr_SetString(PyExc_RuntimeError, c"Python trace callback failed".as_ptr());
                }
            }
            on_error
        }
    }
}
pub const NO_ARGS: *const c_char = ptr::null();

// CPython does not guarantee that event names passed to a profile hook
// have been interned. In particular, they can be distinct on 3.11.
pub fn same_event(value: Object, name: Object) -> Result<bool> {
    if value == name {
        return Ok(true);
    }
    match unsafe { PyObject_RichCompareBool(value, name, 2) } {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(()),
    }
}

impl Owned {
    pub fn new_ref(&self) -> Object {
        unsafe { Py_IncRef(self.0) };
        self.0
    }
}

pub unsafe fn arguments<const N: usize>(args: *const Object, n: isize) -> Result<[Object; N]> {
    if n != N as isize {
        return Err(());
    }
    Ok(unsafe { *args.cast::<[Object; N]>() })
}

pub const fn method(name: &'static std::ffi::CStr, callback: Option<Callback>) -> Method {
    Method {
        name: if callback.is_some() {
            name.as_ptr()
        } else {
            ptr::null()
        },
        callback,
        flags: 0x80,
        doc: ptr::null(),
    }
}

// PyModuleDef and PyModuleDef_Base from CPython's public moduleobject.h.
// The CLI enables this binary only on 64-bit GIL builds without Py_TRACE_REFS.
#[repr(C)]
struct Module {
    refcount: isize,
    ty: Object,
    init: Object,
    index: isize,
    copy: Object,
    name: *const c_char,
    doc: *const c_char,
    size: isize,
    methods: *mut Method,
    slots: *const Slot,
    traverse: Object,
    clear: Object,
    free: Object,
}
#[repr(C)]
struct Slot {
    id: c_int,
    value: Object,
}
unsafe extern "C" {
    fn PyModuleDef_Init(def: *mut Module) -> Object;
}
pub unsafe fn module(methods: *mut Method) -> Object {
    static mut SLOTS: Slot = Slot {
        id: 0,
        value: ptr::null_mut(),
    };
    static mut DEF: Module = Module {
        refcount: 1,
        ty: ptr::null_mut(),
        init: ptr::null_mut(),
        index: 0,
        copy: ptr::null_mut(),
        name: c"_trace".as_ptr(),
        doc: ptr::null(),
        size: 0,
        methods: ptr::null_mut(),
        slots: &raw const SLOTS,
        traverse: ptr::null_mut(),
        clear: ptr::null_mut(),
        free: ptr::null_mut(),
    };
    unsafe {
        DEF.methods = methods;
        PyModuleDef_Init(&raw mut DEF)
    }
}
