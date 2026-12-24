"""Local Python capture for Baseline Profiler. No network or environment recording."""
import atexit
import contextlib
import functools
import inspect
import json
import math
import os
from pathlib import Path
import re
import sys
import threading
import time
import tokenize

__all__ = ["configure", "profile", "span", "argument", "metric", "finish"]
_active = None
_INTERNAL = str(Path(__file__).resolve().parent)


class Recorder:
    def __init__(self, *, output="prof-run.json", mode="spans", root=None,
                 no_source=False, include_dependencies=False, interval_ms=10,
                 max_events=20000, name=None, clock_origin=False):
        if mode not in ("spans", "sample", "trace"):
            raise ValueError("mode must be spans, sample or trace")
        if not 1 <= interval_ms <= 60000 or not 1 <= max_events <= 1000000:
            raise ValueError("interval_ms must be 1..60000; max_events must be 1..1000000")
        self.output = output
        self.clock_origin = clock_origin
        self.mode = mode
        self.root = Path(root or os.getcwd()).resolve()
        self.no_source = no_source
        self.include_dependencies = include_dependencies
        self.interval = interval_ms / 1000
        self.max_events = max_events
        self.name = name or "Python capture"
        self.origin = time.monotonic_ns()
        self.events = []
        self.args = {}
        self.metrics = {}
        self.series = {}
        self.paths = {}
        self.path_cache = {}
        self.stacks = {}
        self.dropped = 0
        self.samples = 0
        self.sample_times = []
        self.closed = False
        self.lock = threading.RLock()
        self.metric_points = 0
        self.stop = threading.Event()
        self.worker = None
        self.previous = None
        self.previous_thread = None

    def path(self, filename):
        if filename in self.path_cache:
            return self.path_cache[filename]
        # Code objects and dynamic filenames can be generated without bound.
        if len(self.path_cache) >= 8192:
            return None
        result = None
        if not filename.startswith("<"):
            path = Path(filename).resolve()
            if not str(path).startswith(_INTERNAL + os.sep):
                try:
                    result = path.relative_to(self.root).as_posix()
                except ValueError:
                    if self.include_dependencies:
                        # Dependency labels contain no machine-specific prefixes.
                        for entry in sys.path:
                            if not entry:
                                continue
                            try:
                                relative = path.relative_to(Path(entry).resolve())
                                result = "@deps/" + relative.as_posix()
                                break
                            except ValueError:
                                continue
                if result is not None:
                    existing = self.paths.get(result)
                    if existing is not None and existing != path:
                        result = None
                    else:
                        self.paths[result] = path
        self.path_cache[filename] = result
        return result

    def location(self, frame):
        while frame is not None:
            path = self.path(frame.f_code.co_filename)
            if path is not None:
                return path, frame.f_lineno
            frame = frame.f_back
        return "<unavailable>", 1

    def begin(self, name, frame, definition=None):
        with self.lock:
            if self.closed:
                return None
            if len(self.events) >= self.max_events:
                self.dropped += 1
                return None
            thread = threading.get_ident()
            stack = self.stacks.setdefault(thread, [])
            file, line = self.location(frame)
            if file == "<unavailable>" and definition is not None:
                file = self.path(definition.co_filename) or file
                line = definition.co_firstlineno
            event = {"id": len(self.events), "parent": stack[-1] if stack else None,
                     "name": str(name)[:256], "file": file, "line": line,
                     "start_ns": time.monotonic_ns() - self.origin, "duration_ns": 0,
                     "thread": thread, "kind": "span", "complete": False}
            if definition is not None:
                event["definition_file"] = self.path(definition.co_filename) or "<unavailable>"
                event["definition_line"] = definition.co_firstlineno
            self.events.append(event)
            stack.append(event["id"])
            return event["id"]

    def end(self, event_id):
        with self.lock:
            if event_id is None or self.closed:
                return
            event = self.events[event_id]
            event["duration_ns"] = max(0, time.monotonic_ns() - self.origin - event["start_ns"])
            event["complete"] = True
            stack = self.stacks.get(event["thread"], [])
            if event_id in stack:
                stack.remove(event_id)

    def start(self):
        if self.mode == "trace":
            self.previous = sys.getprofile()
            self.previous_thread = threading.getprofile() if hasattr(threading, "getprofile") else None
            if self.previous is not None or self.previous_thread is not None:
                raise RuntimeError("an existing Python profile hook is active")
            self.frames = {}
            sys.setprofile(self.trace)
            threading.setprofile(self.trace)
        elif self.mode == "sample":
            self.worker = threading.Thread(target=self.sample, name="baseline-sampler", daemon=True)
            self.worker.start()

    def trace(self, frame, event, arg):
        with self.lock:
            if self.closed:
                return
            if event == "call" and self.path(frame.f_code.co_filename) is not None:
                event_id = self.begin(frame.f_code.co_name, frame.f_back, frame.f_code)
                if event_id is not None:
                    self.events[event_id]["kind"] = "trace"
                    self.frames[id(frame)] = event_id
            elif event == "return":
                self.end(self.frames.pop(id(frame), None))

    def sample(self):
        own_thread = threading.get_ident()
        while not self.stop.wait(self.interval):
            now = time.monotonic_ns() - self.origin
            if len(self.sample_times) < self.max_events:
                self.sample_times.append(now)
            self.samples += 1
            with self.lock:
                for thread, frame in sys._current_frames().items():
                    if thread == own_thread:
                        continue
                    frames = []
                    while frame is not None:
                        filename = self.path(frame.f_code.co_filename)
                        if filename is not None:
                            frames.append((frame.f_code.co_name, filename, frame.f_lineno, frame.f_code.co_firstlineno))
                        frame = frame.f_back
                    parent = None
                    for name, filename, line, definition_line in reversed(frames):
                        if len(self.events) >= self.max_events:
                            self.dropped += 1
                            continue
                        event_id = len(self.events)
                        self.events.append({"id": event_id, "parent": parent, "name": name,
                                            "file": filename, "line": line, "start_ns": now,
                                            "duration_ns": 0, "thread": thread, "kind": "sample",
                                            "definition_file": filename, "definition_line": definition_line,
                                            "complete": True})
                        parent = event_id

    def close(self, status="completed"):
        with self.lock:
            if self.closed:
                return None
            self.closed = True
            ended = time.monotonic_ns() - self.origin
        if self.mode == "trace":
            sys.setprofile(self.previous)
            threading.setprofile(self.previous_thread)
        self.stop.set()
        if self.worker is not None:
            self.worker.join()
        for event in self.events:
            if not event["complete"]:
                event["duration_ns"] = max(0, ended - event["start_ns"])
        sources = {}
        omitted = []
        budget = 2 * 1024 * 1024
        if not self.no_source:
            for label, path in self.paths.items():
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
        profile_data = {"schema": 1, "duration_ns": ended, "mode": self.mode,
                        "events": self.events, "sources": sources,
                        "series": list(self.series.values()), "dropped": self.dropped,
                        "source_omissions": omitted,
                        "collector": "python-sys.setprofile" if self.mode == "trace" else "python-current-frames" if self.mode == "sample" else "python-explicit-spans"}
        if self.mode == "sample":
            profile_data["sampling"] = {"interval_ns": int(self.interval * 1e9),
                                        "observations": self.samples, "timestamps_ns": self.sample_times,
                                        "gil_limited": True,
                                        "semantics": "stack observations, not call counts or measured durations"}
        metrics = dict(self.metrics)
        metrics["wall_time_s"] = ended / 1e9
        result = {"name": self.name[:128], "args": self.args, "metrics": metrics,
                  "status": status, "profile": profile_data}
        if self.clock_origin:
            result["_capture_origin_ns"] = self.origin
        # Exclusive creation prevents a capture from replacing a previous run.
        fd = os.open(self.output, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            json.dump(result, handle, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
        return result


def configure(**options):
    """Start one recorder; output must not already exist. No implicit replacement."""
    global _active
    if _active is not None and not _active.closed:
        raise RuntimeError("a capture is already active")
    recorder = Recorder(**options)
    if Path(recorder.output).exists():
        raise FileExistsError(recorder.output)
    recorder.start()
    _active = recorder
    return recorder


def _recorder():
    if _active is None or _active.closed:
        return configure()
    return _active


@contextlib.contextmanager
def span(name):
    """Measure a named synchronous region, including exceptions and nested spans."""
    recorder = _recorder()
    frame = inspect.currentframe().f_back
    event_id = recorder.begin(name, frame)
    del frame
    try:
        yield
    finally:
        recorder.end(event_id)


def profile(function):
    """Measure a synchronous function. Coroutine and generator functions are rejected."""
    if inspect.iscoroutinefunction(function) or inspect.isgeneratorfunction(function) or inspect.isasyncgenfunction(function):
        raise TypeError("@profile supports synchronous non-generator functions only")

    @functools.wraps(function)
    def wrapped(*args, **kwargs):
        recorder = _recorder()
        # The active trace hook already records this call, including the definition.
        if (recorder.mode == "trace" and sys.getprofile() == recorder.trace
                and recorder.path(function.__code__.co_filename) is not None):
            return function(*args, **kwargs)
        frame = inspect.currentframe().f_back
        event_id = recorder.begin(function.__qualname__, frame, function.__code__)
        del frame
        try:
            return function(*args, **kwargs)
        finally:
            recorder.end(event_id)
    return wrapped


def _check_name(name):
    if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z][A-Za-z0-9_.\-/]{0,95}", name) or name in ("constructor", "prototype", "toString", "valueOf", "hasOwnProperty"):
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
        if name in recorder.args or len(recorder.args) >= 64:
            raise ValueError("expected at most 64 distinct arguments, each recorded once")
        recorder.args[name] = value


def metric(name, value, *, unit="", device="application"):
    """Record a finite scalar and its timestamp. Repeated names use the last value."""
    _check_name(name)
    if name == "wall_time_s":
        raise ValueError("metric name must be a non-reserved ASCII identifier")
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or abs(value) > 9007199254740991:
        raise ValueError("metric value must be finite and exactly representable in JSON's numeric range")
    if not isinstance(unit, str) or not isinstance(device, str) or len(unit) > 64 or len(device) > 128:
        raise ValueError("unit and device must be short strings")
    recorder = _recorder()
    with recorder.lock:
        if name not in recorder.metrics and len(recorder.metrics) >= 63:
            raise ValueError("at most 63 explicit metrics are supported")
        series = recorder.series.setdefault(name, {"name": name, "unit": unit, "device": device, "points": []})
        if series["unit"] != unit or series["device"] != device:
            raise ValueError("metric unit and device cannot change during a capture")
        recorder.metrics[name] = value
        if recorder.metric_points < recorder.max_events:
            recorder.metric_points += 1
            series["points"].append([time.monotonic_ns() - recorder.origin, value])
        else:
            recorder.dropped += 1

def finish(status="completed"):
    """Flush a standalone capture. Returns None when already flushed."""
    return _active.close(status) if _active is not None else None


def _finish_at_exit():
    try:
        finish()
    except Exception as error:
        print("prof: capture save failed: " + str(error), file=sys.stderr)


atexit.register(_finish_at_exit)
