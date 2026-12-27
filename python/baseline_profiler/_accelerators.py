"""Opt-in accelerator observations, separate from application metrics."""

import math
import sys
import threading

from . import _append_metric_point


def _mps_readings(warn, cancelled):
    if cancelled():
        return
    torch = sys.modules.get("torch")
    mps = getattr(torch, "mps", None)
    available = getattr(mps, "is_available", None)
    if available is None or not available():
        return
    for name, method in (
        ("MPS tensor memory", "current_allocated_memory"),
        ("MPS driver memory", "driver_allocated_memory"),
        ("MPS recommended memory", "recommended_max_memory"),
    ):
        if cancelled():
            return
        read = getattr(mps, method, None)
        if read is not None:
            try:
                value = read()
            except Exception as error:
                warn("memory reading failed (" + type(error).__name__ + ")")
                continue
            yield name, "bytes", "mps:0", value


class AcceleratorSampler:
    def __init__(self, backend, clock, origin, max_points):
        self.backend = backend
        self.clock = clock
        self.origin = origin
        self.max_points = max_points
        self.interval = 0.25 if backend == "mps" else 1.0
        self.series = {}
        self.counts = {}
        self.lock = threading.RLock()
        self.ready = threading.Event()
        self.stop = threading.Event()
        self.closed = threading.Event()
        self.warned = False
        self.worker = threading.Thread(target=self.run, name="baseline-accelerator", daemon=True)

    def warn(self, message):
        with self.lock:
            if self.warned:
                return
            self.warned = True
        print("prof: " + self.backend + " monitoring: " + message, file=sys.stderr)

    def start(self):
        self.worker.start()
        # Thread.start() can return before the new thread checks the global
        # profile hook. Let it enter run() before installing our trace hook.
        self.ready.wait()

    def run(self):
        self.ready.set()
        while True:
            self.poll()
            if self.stop.is_set():
                return
            if self.stop.wait(self.interval):
                self.poll()
                return

    def poll(self):
        if self.closed.is_set():
            return
        try:
            if self.backend == "mps":
                readings = _mps_readings(self.warn, self.closed.is_set)
            else:
                from ._tpu import tpu_readings

                readings = tpu_readings(self.warn, self.closed.is_set)
            for index, (name, unit, device, value) in enumerate(readings):
                if self.closed.is_set():
                    return
                if index >= 256:
                    self.warn("reading limit reached")
                    break
                if (
                    isinstance(value, bool)
                    or not isinstance(value, (int, float))
                    or not math.isfinite(value)
                    or not 0 <= value <= 9007199254740991
                ):
                    self.warn("invalid reading omitted")
                    continue
                timestamp = self.clock() - self.origin
                with self.lock:
                    if self.closed.is_set():
                        return
                    key = name, device
                    series = self.series.get(key)
                    if series is None:
                        if len(self.series) >= 64:
                            self.warn("series limit reached")
                            continue
                        series = {
                            "name": name,
                            "unit": unit,
                            "device": device,
                            "points": [],
                            "sampling_interval_ns": int(self.interval * 1e9),
                        }
                        self.series[key] = series
                    elif series["unit"] != unit:
                        self.warn("changed metric unit omitted")
                        continue
                    count = self.counts.get(key, 0)
                    _append_metric_point(series, count, self.max_points, timestamp, value)
                    self.counts[key] = count + 1
        except Exception as error:
            self.warn("reading failed (" + type(error).__name__ + ")")

    def close(self):
        self.stop.set()
        self.worker.join(timeout=0.2)
        with self.lock:
            self.closed.set()
            series = list(self.series.values())
        if self.worker.is_alive():
            self.warn("poll did not stop promptly; unfinished readings omitted")
        elif not series:
            self.warn("no readings available; runtime may be absent or uninitialized")
        return series
