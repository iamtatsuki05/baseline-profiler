"""Adapter for the CLI's in-process CPython trace collector."""

import sys
import time
import weakref

from . import _trace as _lib


class Trace:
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
        hook = self.hook()
        _lib.activate(hook)
        if sys.getprofile() is not hook:
            raise RuntimeError("unable to install the CPython profile hook")

    def detach(self):
        if sys.getprofile() is self.hook():
            sys.setprofile(None)

    def clear_codes(self):
        _lib.clear_codes(self.handle)

    def custom_clock(self):
        _lib.custom_clock(self.handle)

    def tick(self):
        return self.recorder.clock() - self.recorder.origin

    def lane(self):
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

    def collect(self, recorder):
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
