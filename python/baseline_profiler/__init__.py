"""Local Python capture for Baseline Profiler. No network or environment recording."""

import atexit
import contextlib
import functools
import itertools
import json
import math
import os
import re
import sys
import threading
import time
import tokenize
import weakref
from pathlib import Path

__all__ = ["configure", "profile", "span", "argument", "metric", "finish"]
_active = None
_active_lock = threading.RLock()
_PATH_MISS = object()
_INTERNAL = str(Path(__file__).resolve().parent)


def _write_capture(handle, fields):
    encoder = json.JSONEncoder(ensure_ascii=False, allow_nan=False, separators=(",", ":"))
    handle.write("{")
    for index, (key, value) in enumerate(fields.items()):
        if index:
            handle.write(",")
        handle.write(encoder.encode(key) + ":")
        if key in ("profile", "summary", "sample_summary", "span_summary"):
            _write_capture(handle, value)
        elif key in ("events", "functions"):
            # Keep encode's fast path without allocating the entire table as a string.
            handle.write("[")
            for start in range(0, len(value), 64):
                if start:
                    handle.write(",")
                handle.write(encoder.encode(value[start : start + 64])[1:-1])
            handle.write("]")
        else:
            chunks = encoder.iterencode(value)
            while block := "".join(itertools.islice(chunks, 1024)):
                handle.write(block)
    handle.write("}")


def _source_location(row, file_key="file", line_key="line"):
    line = row[line_key]
    if line is None or line <= 0:
        # A normalized relative source path cannot contain a double slash.
        label = f"<unavailable:{line}>//{row[file_key]}"
        if len(label.encode()) > 4096:
            import hashlib

            label = f"<unavailable://{hashlib.sha256(label.encode()).hexdigest()}>"
        row[file_key] = label
        row[line_key] = 1
    return row


def _relative_label(path, base):
    # Imports check several roots per file. Compare resolved components once
    # without building intermediate paths or exceptions for unrelated roots.
    if os.name == "posix":
        parts = path.parts
        root = base.parts
        if parts[: len(root)] != root:
            return None
        return "/".join(parts[len(root) :]) or "."
    try:
        return path.relative_to(base).as_posix()
    except ValueError:
        return None


def _supports_native_trace(arch):
    if (
        not arch
        or sys.implementation.name != "cpython"
        or not (3, 11) <= sys.version_info < (3, 16)
        or sys.maxsize <= 2**32
        or "t" in sys.abiflags
        or hasattr(sys, "getobjects")
        or os.uname().machine != arch
    ):
        return False
    if sys.platform == "linux" and os.statvfs(_INTERNAL).f_flag & os.ST_NOEXEC:
        print("prof: using Python tracing on a noexec temporary filesystem", file=sys.stderr)
        return False
    return True


class _ThreadIdentity:
    def __init__(self, lane):
        self.lane = lane
        self.stack = None


class Recorder:
    def __init__(
        self,
        *,
        output="prof-run.json",
        mode="spans",
        root=None,
        no_source=False,
        include_dependencies=False,
        interval_ms=10,
        max_events=20000,
        name=None,
        clock_origin=False,
        accelerator=None,
        _capture_dependencies=False,
        _trace_arch=None,
    ):
        if accelerator not in (None, "mps", "tpu"):
            raise ValueError("accelerator must be mps or tpu")
        if mode not in ("spans", "sample", "trace"):
            raise ValueError("mode must be spans, sample or trace")
        if not 1 <= interval_ms <= 60000 or not 1 <= max_events <= 1000000:
            raise ValueError("interval_ms must be 1..60000; max_events must be 1..1000000")
        if name is not None and (
            not isinstance(name, str)
            or not name.strip()
            or len(name.encode("utf-8")) > 128
            or re.search(r"[\x00-\x1f\x7f-\x9f]", name)
        ):
            raise ValueError(
                "capture name must be nonblank, at most 128 UTF-8 bytes, and contain no control characters"
            )
        self.output = output
        self.clock_origin = clock_origin
        self.mode = mode
        self.root = Path(root or os.getcwd()).resolve()
        self.no_source = no_source
        self.include_dependencies = include_dependencies
        self._capture_dependencies = _capture_dependencies
        self._trace_arch = _trace_arch
        self._native = None
        self._inline = None
        if _capture_dependencies and sys.argv:
            if sys.argv[0] == "-c":
                self._inline = "<string>"
            elif sys.argv[0] in ("-", ""):
                self._inline = "<stdin>"
        self._publish = None
        self._dependency_roots = []
        self._import_roots = {}
        if _capture_dependencies:
            import sysconfig

            paths = sysconfig.get_paths()
            for key in ("purelib", "platlib", "scripts", "stdlib", "platstdlib"):
                base = Path(paths[key]).resolve()
                if all(entry[0] != base for entry in self._dependency_roots):
                    prefix = "bin/" if key == "scripts" else ""
                    self._dependency_roots.append((base, prefix, key in ("stdlib", "platstdlib")))
            self._dependency_roots.sort(key=lambda entry: len(entry[0].parts), reverse=True)
        self.interval = interval_ms / 1000
        self.max_events = max_events
        self.name = "Python capture" if name is None else name
        # macOS Python 3.9 reports process-relative monotonic time. Only the
        # origin shared with the parent needs a system-wide clock.
        self.host_origin = (
            time.clock_gettime_ns(time.CLOCK_UPTIME_RAW)
            if clock_origin and sys.platform == "darwin"
            else None
        )
        self.clock = (
            time.perf_counter_ns
            if sys.platform == "win32" and sys.version_info < (3, 13)
            else time.monotonic_ns
        )
        if clock_origin and sys.platform == "win32" and sys.version_info < (3, 10):
            # Python 3.9's performance clock is process-relative on Windows.
            import ctypes

            kernel = ctypes.WinDLL("kernel32")
            frequency = ctypes.c_longlong()
            counter = ctypes.c_longlong()
            for query in (kernel.QueryPerformanceFrequency, kernel.QueryPerformanceCounter):
                query.argtypes = [ctypes.POINTER(ctypes.c_longlong)]
                query.restype = ctypes.c_int
            if (
                not kernel.QueryPerformanceFrequency(ctypes.byref(frequency))
                or frequency.value <= 0
            ):
                raise OSError("QueryPerformanceFrequency failed")
            if not kernel.QueryPerformanceCounter(ctypes.byref(counter)) or counter.value < 0:
                raise OSError("QueryPerformanceCounter failed")
            self.host_origin = counter.value * 1_000_000_000 // frequency.value
        self.origin = self.clock()
        self.events = []
        self.args = {}
        self.metrics = {}
        self.series = {}
        self.metric_counts = {}
        self.paths = {}
        self.path_cache = {}
        self.thread_local = threading.local()
        self.thread_lanes = weakref.WeakKeyDictionary()
        self.live_threads = weakref.WeakValueDictionary()
        self.next_thread = 0
        self.next_id = 0
        self.total_calls = 0
        self.open_events = {}
        self.totals = {}
        self.sample_totals = {}
        self.total_frames = 0
        self.thread_count = 0
        self.samples = 0
        self.sample_times = []
        self.closed = False
        self.lock = threading.RLock()
        self.interrupted = 0
        self.detail_stride = 1
        self.time_stride = 1
        self.stop = threading.Event()
        self.worker = None
        self.previous = None
        self.previous_thread = None
        self.wrapped_frames = {}
        self.accelerator = None
        if accelerator is not None:
            from ._accelerators import AcceleratorSampler

            self.accelerator = AcceleratorSampler(
                accelerator, self.clock, self.origin, self.max_events
            )

    @property
    def clock(self):
        return self._clock

    @clock.setter
    def clock(self, clock):
        self._clock = clock
        if self._native is not None:
            self._native.custom_clock()

    def path(self, filename):
        cached = self.path_cache.get(filename, _PATH_MISS)
        if cached is not _PATH_MISS:
            return cached
        if filename.startswith("<"):
            return filename if filename == self._inline else None
        result = None
        path = Path(filename).resolve()
        if str(path).startswith(_INTERNAL + os.sep):
            # Native tracing already caches these exclusions by code object.
            # Its fork callbacks must not need a lock held by a different thread.
            if self._native is not None:
                return None
        else:
            for base, prefix, standard in self._dependency_roots:
                relative = _relative_label(path, base)
                if relative is None:
                    continue
                if not standard or self.include_dependencies:
                    result = "@deps/" + prefix + relative
                break
            else:
                result = _relative_label(path, self.root)
                if result is None and (self.include_dependencies or self._capture_dependencies):
                    for entry in sys.path:
                        if not entry:
                            continue
                        base = self._import_roots.get(entry)
                        if base is None:
                            base = Path(entry).resolve()
                            self._import_roots[entry] = base
                        relative = _relative_label(path, base)
                        if relative is not None:
                            result = "@deps/" + relative
                            break
        # A wrapped call can look up a path outside the trace callback's lock.
        with self.lock:
            if self.closed:
                return None
            if result is not None:
                existing = self.paths.setdefault(result, path)
                if existing != path:
                    result = None
            if len(self.path_cache) >= 8192:
                self.path_cache.clear()
                if self._native is not None:
                    self._native.clear_codes()
            self.path_cache[filename] = result
        return result

    def location(self, frame):
        while frame is not None:
            path = self.path(frame.f_code.co_filename)
            if path is not None:
                return path, frame.f_lineno
            frame = frame.f_back
        return "<unavailable>", 1

    def new_thread_id(self):
        lane = self.next_thread
        self.next_thread += 1
        return lane

    def _current_thread(self):
        identity = getattr(self.thread_local, "identity", None)
        if identity is None:
            ident = threading.get_ident()
            thread = None
            if self.mode == "sample":
                thread = next(
                    (
                        t
                        for t in threading.enumerate()
                        if t.ident == ident and not isinstance(t, threading._DummyThread)
                    ),
                    None,
                )
            lane = self.thread_lanes.get(thread) if thread is not None else None
            if lane is None:
                lane = self.new_thread_id()
            if thread is not None:
                self.thread_lanes[thread] = lane
            identity = _ThreadIdentity(lane)
            self.thread_local.identity = identity
            self.live_threads[ident] = identity
        return identity

    def thread_id(self):
        return self._current_thread().lane

    def sample_thread_id(self, ident, thread_ref):
        identity = self.live_threads.get(ident)
        if identity is not None:
            return identity.lane
        thread = thread_ref() if thread_ref is not None else None
        if thread is None or not thread.is_alive():
            # _current_frames exposes reused handles, not native thread lifetimes.
            # Without an explicit entry or a live Thread, do not join observations.
            return self.new_thread_id()
        lane = self.thread_lanes.get(thread)
        if lane is None:
            lane = self.new_thread_id()
            self.thread_lanes[thread] = lane
        return lane

    def begin(self, name, frame, definition=None, *, suppress=False):
        with self.lock:
            return self._begin_locked(name, frame, definition, suppress=suppress)

    def _begin_locked(self, name, frame, definition, trace_file=None, suppress=False):
        if self.closed:
            return None
        thread = self._current_thread()
        if (
            trace_file is not None
            and frame is not None
            and frame.f_code.co_filename == definition.co_filename
        ):
            file, line = trace_file, frame.f_lineno
        else:
            file, line = self.location(frame)
        if file == "<unavailable>" and definition is not None:
            file = trace_file or self.path(definition.co_filename) or file
            line = definition.co_firstlineno
        if self._native is not None:
            return self._native.begin(name, file, line, definition, suppress)
        event_id = self.next_id
        event = {
            "id": event_id,
            "parent": thread.stack[-1] if thread.stack else None,
            "name": str(name)[:256],
            "file": file,
            "line": line,
            "start_ns": self.clock() - self.origin,
            "duration_ns": 0,
            "thread": thread.lane,
            "kind": "trace" if trace_file is not None else "span",
            "complete": False,
        }
        if definition is not None:
            event["definition_file"] = (
                trace_file or self.path(definition.co_filename) or "<unavailable>"
            )
            event["definition_line"] = definition.co_firstlineno
        self.next_id += 1
        self.total_calls += 1
        if thread.stack is None:
            thread.stack = []
            self.thread_count += 1
        self.open_events[event_id] = [event, 0, thread.stack]
        self.retain(event)
        thread.stack.append(event_id)
        return event_id

    def retain(self, event):
        # Only the latest slot is provisional between stride boundaries.
        if self.events and self.events[-1]["id"] % self.detail_stride:
            self.events[-1] = event
            return
        if len(self.events) == self.max_events:
            self.events[:] = self.events[::2] if self.max_events > 1 else []
            if self.max_events > 1:
                self.detail_stride *= 2
        self.events.append(event)

    def end(self, event_id):
        with self.lock:
            self._end_locked(event_id)

    def _end_locked(self, event_id):
        if event_id is None or self.closed:
            return
        if self._native is not None:
            self._native.end(event_id)
            return
        item = self.open_events.pop(event_id, None)
        if item is None:
            return
        event, children, stack = item
        duration = self.clock() - self.origin - event["start_ns"]
        if duration < 0:
            duration = 0
        event["duration_ns"] = duration
        event["complete"] = True
        if not stack or stack[-1] != event_id:
            # A synchronous region can straddle a coroutine suspension.
            # Ancestor self time is also unknown once the stack crosses.
            while stack:
                orphan = stack.pop()
                if orphan != event_id:
                    self.open_events.pop(orphan, None)
                    self.interrupted += 1
            event["complete"] = False
            self.interrupted += 1
            return
        stack.pop()
        if stack:
            parent = self.open_events[stack[-1]]
            parent[1] += duration
        if "definition_file" in event:
            key = event["name"], event["definition_file"], event["definition_line"]
        else:
            key = event["name"], event["file"], event["line"]
        stat = self.totals.get(key)
        if stat is None:
            stat = self.totals.setdefault(key, [0, 0, 0])
        stat[0] += 1
        stat[1] += duration
        if duration > children:
            stat[2] += duration - children

    @property
    def _monitoring(self):
        return self._native is not None and self._native.monitoring

    def start(self):
        if self.mode == "trace":
            self.previous = sys.getprofile()
            # Python 3.9 has setprofile but no public getter.
            self.previous_thread = (
                threading.getprofile()
                if hasattr(threading, "getprofile")
                else threading._profile_hook
            )
            if self.previous is not None or self.previous_thread is not None:
                raise RuntimeError("an existing Python profile hook is active")
            if _supports_native_trace(self._trace_arch):
                from ._native import Trace

                self._native = Trace(self)
            else:
                self.frames = {}
        if self.accelerator is not None:
            self.accelerator.start()
        if self.mode == "trace":
            try:
                if self._native is None:
                    sys.setprofile(self.trace)
                else:
                    self._native.install()
                if not self._monitoring:
                    threading.setprofile(self.trace)
            except BaseException:
                if self.accelerator is not None:
                    self.accelerator.close()
                raise
        elif self.mode == "sample":
            self.worker = threading.Thread(target=self.sample, name="baseline-sampler", daemon=True)
            self.worker.start()

    def trace(self, frame, event, arg):
        if self.closed:
            # Detach here so closing a recording leaves other threads' hooks untouched.
            if sys.getprofile() == self.trace:
                sys.setprofile(self.previous)
            return
        if event == "return":
            key = id(frame)
            # This callback keeps the frame alive, so no other call can reuse its ID.
            if key in self.frames:
                with self.lock:
                    self._end_locked(self.frames.pop(key, None))
            return
        if event != "call":
            return
        code = frame.f_code
        filename = code.co_filename
        label = self.path_cache.get(filename, _PATH_MISS)
        if label is _PATH_MISS:
            label = self.path(filename)
        if label is None:
            return
        with self.lock:
            if self.closed:
                return
            if self.wrapped_frames:
                pending = self.wrapped_frames.get(self.thread_id())
                if pending and pending[-1] is code:
                    pending[-1] = None
                    return
            event_id = self._begin_locked(code.co_name, frame.f_back, code, label)
            if event_id is not None:
                self.frames[id(frame)] = event_id

    def sample(self):
        own_thread = threading.get_ident()
        while not self.stop.wait(self.interval):
            with self.lock:
                if self.closed:
                    return
                now = self.clock() - self.origin
                if self.sample_times and (self.samples - 1) % self.time_stride:
                    self.sample_times.pop()
                if len(self.sample_times) == self.max_events:
                    self.sample_times[:] = self.sample_times[::2] if self.max_events > 1 else []
                    if self.max_events > 1:
                        self.time_stride *= 2
                self.sample_times.append(now)
                self.samples += 1
                live = {
                    thread.ident: weakref.ref(thread)
                    for thread in threading.enumerate()
                    if not isinstance(thread, threading._DummyThread)
                }
                for ident, frame in sys._current_frames().items():
                    if ident == own_thread or (
                        self.accelerator is not None and ident == self.accelerator.worker.ident
                    ):
                        continue
                    thread = self.sample_thread_id(ident, live.get(ident))
                    frames = []
                    while frame is not None:
                        filename = self.path(frame.f_code.co_filename)
                        if filename is not None:
                            frames.append(
                                (
                                    frame.f_code.co_name,
                                    filename,
                                    frame.f_lineno,
                                    frame.f_code.co_firstlineno,
                                )
                            )
                        frame = frame.f_back
                    parent = None
                    for name, filename, line, definition_line in reversed(frames):
                        key = (name, filename, definition_line)
                        self.sample_totals[key] = self.sample_totals.get(key, 0) + 1
                        event_id = self.next_id
                        self.next_id += 1
                        self.total_frames += 1
                        self.retain(
                            {
                                "id": event_id,
                                "parent": parent,
                                "name": name,
                                "file": filename,
                                "line": line,
                                "start_ns": now,
                                "duration_ns": 0,
                                "thread": thread,
                                "kind": "sample",
                                "definition_file": filename,
                                "definition_line": definition_line,
                                "complete": True,
                            }
                        )
                        parent = event_id

    def close(self, status="completed"):
        if self._publish is not None:
            return self._publish(self, status)
        return self._save(status)

    def _save(self, status):
        with self.lock:
            if self.closed:
                return None
            self.closed = True
            if self._native is not None:
                self._native.stop()
            ended = self.clock() - self.origin
        if self.mode == "trace" and not self._monitoring:
            if sys.getprofile() == self.trace:
                sys.setprofile(self.previous)
            thread_profile = (
                threading.getprofile()
                if hasattr(threading, "getprofile")
                else threading._profile_hook
            )
            if thread_profile == self.trace:
                threading.setprofile(self.previous_thread)
        self.stop.set()
        if self.worker is not None:
            self.worker.join()
        accelerator_series = self.accelerator.close() if self.accelerator is not None else []
        for series in accelerator_series:
            ended = max(ended, series["points"][-1][0])
        if self._native is not None:
            self._native.collect(self)
        retained = {event["id"] for event in self.events}
        for event in self.events:
            _source_location(event)
            if "definition_line" in event:
                _source_location(event, "definition_file", "definition_line")
            if event["parent"] not in retained:
                event["parent"] = None
            if not event["complete"]:
                event["duration_ns"] = max(0, ended - event["start_ns"])
        sources = {}
        omitted = []
        budget = 2 * 1024 * 1024
        if not self.no_source:
            for label, path in self.paths.items():
                if label.startswith("@deps/") and not self.include_dependencies:
                    omitted.append(label)
                    continue
                try:
                    if path.stat().st_size > min(256 * 1024, budget):
                        omitted.append(label)
                        continue
                    with tokenize.open(path) as handle:
                        body = handle.read(256 * 1024 + 1)
                    size = len(body.encode("utf-8"))
                    if size > min(256 * 1024, budget):
                        omitted.append(label)
                        continue
                    sources[label] = body
                    budget -= size
                except (OSError, UnicodeError, SyntaxError):
                    omitted.append(label)
        profile_data = {
            "schema": 1,
            "duration_ns": ended,
            "mode": self.mode,
            "events": self.events,
            "sources": sources,
            "series": list(self.series.values()) + accelerator_series,
            "dropped": 0,
            "source_omissions": omitted,
            "collector": "python-sys.monitoring"
            if self._monitoring
            else "python-sys.setprofile"
            if self.mode == "trace"
            else "python-current-frames"
            if self.mode == "sample"
            else "python-explicit-spans",
        }
        incomplete = len(self.open_events) + self.interrupted
        if self.mode != "sample" or self.total_calls:
            profile_data["span_summary" if self.mode == "sample" else "summary"] = {
                "total_calls": self.total_calls,
                "incomplete_calls": incomplete,
                "threads": self.thread_count,
                "lost_transitions": 0,
                "functions": [
                    _source_location(
                        {
                            "name": key[0],
                            "file": key[1],
                            "line": key[2],
                            "recorded_count": val[0],
                            "inclusive_ns": val[1],
                            "self_ns": val[2],
                        }
                    )
                    for key, val in self.totals.items()
                ],
            }
        if self.mode != "sample":
            profile_data["dropped"] += (
                self.total_calls * 2
                - incomplete
                - sum(1 + int(event["complete"]) for event in self.events)
            )
        else:
            total_frames = sum(self.sample_totals.values())
            profile_data["sample_summary"] = {
                "total_frames": total_frames,
                "functions": [
                    _source_location(
                        {"name": key[0], "file": key[1], "line": key[2], "recorded_count": val}
                    )
                    for key, val in self.sample_totals.items()
                ],
            }
            retained_samples = sum(e["kind"] == "sample" for e in self.events)
            retained_spans = sum(
                1 + int(e["complete"]) for e in self.events if e["kind"] != "sample"
            )
            profile_data["dropped"] += (
                total_frames - retained_samples + self.total_calls * 2 - incomplete - retained_spans
            )
        if self.mode == "sample":
            profile_data["sampling"] = {
                "interval_ns": int(self.interval * 1e9),
                "observations": self.samples,
                "timestamps_ns": self.sample_times,
                "gil_limited": True,
                "semantics": "stack observations, not call counts or measured durations",
            }
        metrics = dict(self.metrics)
        metrics["wall_time_s"] = ended / 1e9
        result = {
            "name": self.name,
            "args": self.args,
            "metrics": metrics,
            "status": status,
            "profile": profile_data,
        }
        if self.clock_origin:
            result["_capture_origin_ns"] = (
                self.origin if self.host_origin is None else self.host_origin
            )
        # Exclusive creation prevents a capture from replacing a previous run.
        fd = os.open(self.output, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            _write_capture(handle, result)
        return result


def configure(**options):
    """Start one recorder; output must not already exist. No implicit replacement."""
    global _active
    with _active_lock:
        if _active is not None and not _active.closed:
            raise RuntimeError("a capture is already active")
        recorder = Recorder(**options)
        if Path(recorder.output).exists():
            raise FileExistsError(recorder.output)
        recorder.start()
        _active = recorder
        return recorder


def _recorder():
    recorder = _active
    if recorder is None:
        with _active_lock:
            return configure() if _active is None else _active
    return recorder


class span(contextlib.ContextDecorator):
    """Measure a synchronous block. Keep entry and exit in the profiler module."""

    def __init__(self, name):
        self.name = name

    def _recreate_cm(self):
        return type(self)(self.name)

    def __enter__(self):
        self.recorder = _recorder()
        self.event_id = self.recorder.begin(self.name, sys._getframe(1))

    def __exit__(self, exc_type, exc, tb):
        self.recorder.end(self.event_id)


def profile(function):
    """Measure a synchronous function. Coroutine and generator functions are rejected."""
    import inspect

    native_wrapper = not hasattr(function, "__code__")
    definition = inspect.unwrap(function) if native_wrapper else function
    if not hasattr(definition, "__code__"):
        raise TypeError("@profile requires a Python function or a wrapped Python function")
    if (
        inspect.iscoroutinefunction(definition)
        or inspect.isgeneratorfunction(definition)
        or inspect.isasyncgenfunction(definition)
    ):
        raise TypeError("@profile supports synchronous non-generator functions only")
    code = definition.__code__

    @functools.wraps(function)
    def wrapped(*args, **kwargs):
        recorder = _recorder()
        if recorder.closed:
            return function(*args, **kwargs)
        tracing = (
            recorder.mode == "trace"
            and (recorder._monitoring or sys.getprofile() == recorder.trace)
            and recorder.path(code.co_filename) is not None
        )
        if tracing and not native_wrapper:
            return function(*args, **kwargs)
        frame = inspect.currentframe().f_back
        event_id = recorder.begin(function.__qualname__, frame, code, suppress=tracing)
        del frame
        pending_python_call = tracing and recorder._native is None
        if pending_python_call:
            # A native cache wrapper needs an interval even on a cache hit.
            # Its first Python body call belongs to that same interval.
            with recorder.lock:
                thread = recorder.thread_id()
                pending = recorder.wrapped_frames.setdefault(thread, [])
                pending.append(code)
        try:
            return function(*args, **kwargs)
        finally:
            if pending_python_call:
                with recorder.lock:
                    pending.pop()
                    if not pending:
                        del recorder.wrapped_frames[thread]
            recorder.end(event_id)

    return wrapped


_VALID_NAME = re.compile(r"[A-Za-z][A-Za-z0-9_.\-/]{0,95}")


def _check_name(name):
    if (
        not isinstance(name, str)
        or not _VALID_NAME.fullmatch(name)
        or name in ("constructor", "prototype", "toString", "valueOf", "hasOwnProperty")
    ):
        raise ValueError("name must be a non-reserved ASCII identifier")


def argument(name, value):
    """Opt in a single scalar configuration value. Never copy argv implicitly."""
    _check_name(name)
    if isinstance(value, str):
        if len(value.encode("utf-8")) > 1024 or re.search(r"[\x00-\x1f\x7f-\x9f]", value):
            raise ValueError("argument string is too long or contains a control character")
    elif not isinstance(value, (int, float)) or not abs(value) <= 9007199254740991:
        raise ValueError("argument must be a string, boolean or finite JSON-safe number")
    recorder = _recorder()
    with recorder.lock:
        if recorder.closed:
            return
        if name in recorder.args or len(recorder.args) >= 64:
            raise ValueError("expected at most 64 distinct arguments, each recorded once")
        recorder.args[name] = value


def metric(name, value, *, unit="", device="application"):
    """Record a finite scalar and its timestamp. Repeated names use the last value."""
    _check_name(name)
    if name == "wall_time_s":
        raise ValueError("metric name must be a non-reserved ASCII identifier")
    if (
        isinstance(value, bool)
        or not isinstance(value, (int, float))
        or not math.isfinite(value)
        or abs(value) > 9007199254740991
    ):
        raise ValueError(
            "metric value must be finite and exactly representable in JSON's numeric range"
        )
    if (
        not isinstance(unit, str)
        or not isinstance(device, str)
        or len(unit) > 64
        or len(device) > 128
    ):
        raise ValueError("unit and device must be short strings")
    recorder = _recorder()
    with recorder.lock:
        if recorder.closed:
            return
        series = recorder.series.get(name)
        if series is None:
            if len(recorder.series) >= 63:
                raise ValueError("at most 63 explicit metrics are supported")
            series = {"name": name, "unit": unit, "device": device, "points": []}
            recorder.series[name] = series
        elif series["unit"] != unit or series["device"] != device:
            raise ValueError("metric unit and device cannot change during a capture")
        recorder.metrics[name] = value
        count = recorder.metric_counts.get(name, 0)
        _append_metric_point(
            series, count, recorder.max_events, recorder.clock() - recorder.origin, value
        )
        recorder.metric_counts[name] = count + 1


def _append_metric_point(series, count, limit, timestamp, value):
    points = series["points"]
    stride = series.get("sampling_stride", 1)
    if points and (count - 1) % stride:
        points.pop()
    if len(points) == limit:
        points[:] = points[::2] if limit > 1 else []
        if limit > 1:
            series["sampling_stride"] = stride * 2
        series["point_limit_reached"] = True
    points.append([timestamp, value])


def finish(status="completed"):
    """Flush a standalone capture. Returns None when already flushed."""
    return _active.close(status) if _active is not None else None


def _finish_at_exit():
    try:
        finish()
    except Exception as error:
        print("prof: capture save failed: " + str(error), file=sys.stderr)


atexit.register(_finish_at_exit)
