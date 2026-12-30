"""Adapter for the CLI's in-process CPython trace collector."""

import sys
import time
import weakref

from . import _trace as _lib


class Trace:
    monitoring = sys.version_info >= (3, 12)
    tool_name = "baseline-profiler"

    def __init__(self, recorder):
        self.recorder = weakref.proxy(recorder)
        self.keys = [None]
        self.indices = {}
        hook = _lib.new_trace(
            self,
            None,
            sys.intern("call"),
            sys.intern("return"),
            recorder.origin,
            recorder.max_events,
            recorder.clock is not time.monotonic_ns,
        )
        # The C callback owns this adapter. Neither Python endpoint can
        # reference it strongly through the adapter, even after a thread exits.
        self.hook = weakref.ref(hook)
        recorder.trace = hook

    @property
    def handle(self):
        return self.hook().__self__

    def install(self):
        if self.monitoring:
            self._install_monitor()
            return
        hook = self.hook()
        _lib.activate(hook)
        if sys.getprofile() is not hook:
            raise RuntimeError("unable to install the CPython profile hook")

    def _install_monitor(self):
        m = sys.monitoring
        tool = m.PROFILER_ID
        sensor = self.recorder.accelerator
        if sensor is not None:
            self.pause(sensor.worker.ident, True)
        events = m.events
        starts = (events.PY_START, events.PY_RESUME, events.PY_THROW)
        ends = (events.PY_RETURN, events.PY_YIELD, events.PY_UNWIND)
        self.registered = {}
        try:
            m.use_tool_id(tool, self.tool_name)
        except ValueError as error:
            raise RuntimeError("the sys.monitoring profiler ID is in use") from error
        try:
            for event in starts + ends:
                callback = _lib.monitor(self.handle, event in starts)
                m.register_callback(tool, event, callback)
                self.registered[event] = weakref.ref(callback)
            m.set_events(tool, sum(self.registered))
        except BaseException:
            self.detach()
            raise

    def pause(self, ident, paused):
        _lib.pause(self.handle, ident, paused)

    def detach(self):
        if not self.monitoring:
            if sys.getprofile() is self.hook():
                sys.setprofile(None)
            return
        m = sys.monitoring
        tool = m.PROFILER_ID
        callbacks, self.registered = self.registered, None
        # A later owner may reuse both the ID and its display name.
        if callbacks is None or m.get_tool(tool) is not self.tool_name:
            return False
        active = m.get_events(tool)
        mask = sum(callbacks)
        owned = not (active & ~mask)
        # On 3.12 and 3.13, freeing an ID leaves callbacks installed.
        for event, ref in callbacks.items():
            expected = ref()
            if expected is None:
                owned = False
                continue
            # register_callback is the only way to read the current handler.
            # A replacement may still hold a reference to the original one.
            actual = m.register_callback(tool, event, None)
            if actual is not expected:
                if actual is not None:
                    m.register_callback(tool, event, actual)
                owned = False
        if owned:
            if active:
                m.set_events(tool, 0)
            m.free_tool_id(tool)
        return owned and active == mask

    def clear_codes(self):
        _lib.clear_codes(self.handle)

    def custom_clock(self):
        _lib.custom_clock(self.handle)

    def tick(self):
        return self.recorder.clock() - self.recorder.origin

    def lane(self):
        thread = getattr(self.recorder.thread_local, "identity", None)
        if thread is not None and thread.stack is not None:
            return thread.lane
        with self.recorder.lock:
            thread = self.recorder._current_thread()
            if thread.stack is None:
                thread.stack = []
                self.recorder.thread_count += 1
            return thread.lane

    def intern(self, key):
        # A GIL handoff between taking the length and appending the key
        # must not assign the same ID to two different functions.
        with self.recorder.lock:
            if self.recorder.closed:
                return 0
            index = self.indices.get(key)
            if index is None:
                index = self.indices[key] = len(self.keys)
                self.keys.append(key)
            return index

    def resolve(self, code):
        path = self.recorder.path(code.co_filename)
        if path is None:
            return 0
        return self.intern((code.co_name[:256], path, code.co_firstlineno))

    def begin(self, name, file, line, definition, suppress):
        name = str(name)[:256]
        site = self.intern((name, file, line))
        function = site
        if definition is not None:
            label = self.recorder.path(definition.co_filename) or "<unavailable>"
            function = self.intern((name, label, definition.co_firstlineno))
        return _lib.begin_span(
            self.handle,
            function,
            site,
            definition is not None,
            id(definition) if suppress else 0,
            self.tick(),
            self.lane(),
        )

    def end(self, event_id):
        _lib.end_span(self.handle, event_id, self.tick())

    def stop(self):
        # Freeze before reading the end clock. Decode only once sensor polling
        # has stopped, so a long timeline does not extend device sampling.
        self.counts = _lib.freeze(self.handle, 2)
        if self.monitoring:
            self.intact = self.detach()

    def collect(self, recorder):
        if self.monitoring and not self.intact:
            raise RuntimeError("sys.monitoring registration changed during capture")
        from struct import iter_unpack, unpack

        recorder.total_calls, recorder.interrupted = unpack("QQ", self.counts)
        events = iter_unpack("QQQQqQQQQ", _lib.freeze(self.handle, 0))
        for index, parent, key, site, line, start, elapsed, thread, flags in events:
            name, filename, first_line = self.keys[key]
            _, caller, source_line = self.keys[site or key]
            # The low bit marks completion. The other bits distinguish
            # automatic calls, plain spans, and decorated calls.
            kind = flags >> 1
            if kind == 0 and site:
                source_line = line if line >= 0 else None
            event = {
                "id": index,
                "parent": None if parent == 2**64 - 1 else parent,
                "name": name,
                "file": caller,
                "line": source_line,
                "start_ns": start,
                "duration_ns": elapsed,
                "thread": thread,
                "kind": "span" if kind else "trace",
                "complete": bool(flags & 1),
            }
            if kind != 1:
                event.update(definition_file=filename, definition_line=first_line)
            recorder.events.append(event)
        self.indices.clear()
        self.clear_codes()
        totals = enumerate(iter_unpack("QQQQ", _lib.freeze(self.handle, 1)))
        for key, (count, elapsed, own, _) in sorted(totals, key=lambda row: row[1][3]):
            if count:
                recorder.totals[self.keys[key]] = [count, elapsed, own]
        self.keys.clear()
