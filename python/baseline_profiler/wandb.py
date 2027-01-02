"""One profile per measured step. Only explicitly selected timings leave the process."""

import inspect
from pathlib import Path
from time import perf_counter_ns

from . import Recorder, configure, finish


class StepProfile:
    """Trace synchronous steps under the current directory, without logging to W&B.

    Each step saves a local trace without source text. Only selected functions
    appear in rows and panels. A skipped function has zero calls for that step.
    """

    def __init__(self, folder, functions):
        self.folder = Path(folder).resolve()
        self.targets = {}
        self.rows = []
        recorder = Recorder()
        self.root = recorder.root
        for func in functions:
            if not (inspect.isfunction(func) or inspect.ismethod(func)) or (
                inspect.iscoroutinefunction(func)
                or inspect.isgeneratorfunction(func)
                or inspect.isasyncgenfunction(func)
            ):
                raise TypeError("Select synchronous Python functions or methods")
            code = func.__code__
            name = code.co_name
            file = recorder.path(code.co_filename)
            if file is None or len(name) > 256 or not name.isidentifier() or name != func.__name__:
                raise ValueError(f"Select a named, traceable function under {self.root}: {func}")
            if name in self.targets:
                raise ValueError("Choose functions with different names")
            self.targets[name] = (file, code.co_firstlineno)
        if not self.targets:
            raise ValueError("Select at least one function")
        # The selected definitions and this caller are the same on every step.
        # Resolve them before the timer and before installing the trace hook.
        recorder.path(__file__)
        self._paths = recorder.path_cache
        self._step = 0
        self.folder.mkdir(parents=True, exist_ok=True)

    def measure(self, function, /, *args, **kwargs):
        """Return (result, timing) with wall time and selected self times in ms."""
        if (
            inspect.iscoroutinefunction(function)
            or inspect.isgeneratorfunction(function)
            or inspect.isasyncgenfunction(function)
        ):
            raise TypeError("Measure a synchronous step")
        path = self.folder / f"step-{self._step + 1:03d}.json"
        recorder = configure(output=path, root=self.root, mode="trace", no_source=True)
        try:
            self._step += 1
            recorder.path_cache.update(self._paths)
            start = perf_counter_ns()
            result = function(*args, **kwargs)
            elapsed = perf_counter_ns() - start
        except BaseException as error:
            try:
                finish("failed")
            except Exception as save_error:
                raise error from save_error
            raise
        summary = finish()["profile"]["summary"]
        if summary["incomplete_calls"] or summary["lost_transitions"]:
            raise RuntimeError(f"Incomplete function summary in {path}")
        data = summary["functions"]
        measured = {(f["file"], f["line"], f["name"]): f for f in data}
        row = {"step_ms": elapsed / 1e6}
        for name, (file, line) in self.targets.items():
            stat = measured.get((file, line, name))
            row[f"profiler/{name}_ms"] = stat["self_ns"] / 1e6 if stat else 0.0
            row[f"calls/{name}"] = stat["recorded_count"] if stat else 0
        self.rows.append(row)
        return result, row.copy()

    def panels(self, *, steps=None):
        """Build optional W&B charts. The caller owns the run and step counter."""
        axis = list(range(len(self.rows))) if steps is None else list(steps)
        if not axis or len(axis) != len(self.rows):
            raise ValueError("Provide one step per measurement")
        if any(type(x) is not int or x < 0 for x in axis) or sorted(set(axis)) != axis:
            raise ValueError("Step numbers must be increasing nonnegative integers")

        names = list(self.targets)
        columns = [[r[f"profiler/{name}_ms"] for r in self.rows] for name in names]
        totals = []
        for name, values in zip(names, columns):
            count = sum(row[f"calls/{name}"] for row in self.rows)
            if not count:
                raise ValueError(f"No calls captured for {name}")
            totals.append([name, count, sum(values), max(values)])
        import wandb

        table = wandb.Table(
            columns=["function", "calls", "self_ms", "max_step_self_ms"], data=totals
        )
        return {
            "profiler/self_time": wandb.plot.bar(
                table, "function", "self_ms", title="Total self time by function (ms)"
            ),
            "profiler/breakdown": wandb.plot.line_series(
                xs=axis,
                ys=columns,
                keys=names,
                title="Self time per step (ms)",
                xname="step",
            ),
        }
