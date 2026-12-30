"""Compare the CLI recorder with the SDK on the same deterministic clock."""

import functools
import itertools
import os
import sys
import threading

import baseline_profiler as bp

print("ctypes" in sys.modules)


def leaf(i):
    return i + 1


def generate():
    yield leaf(0)
    try:
        yield leaf(1)
    except LookupError:
        yield leaf(2)


def caller_lines():
    for index in range(12):
        body = "\n" * index + "\n".join("    leaf(1)" for _ in range(index + 1))
        scope = {"leaf": leaf}
        exec(compile("def call():\n" + body, __file__, "exec"), scope)
        scope.pop("call")()


@bp.profile
@functools.lru_cache(maxsize=4)
def cached(i):
    return leaf(i)


def active_caller():
    leaf(0)
    if bp._active._native is not None:
        # Invalidate the current frame's cached identity between call sites.
        bp._active._native.clear_codes()
    leaf(1)


def workload():
    with bp.span("request"):
        assert list(generate()) == [1, 2]
        it = generate()
        assert next(it) == 1 and next(it) == 2
        assert it.throw(LookupError) == 3
        it.close()
        caller_lines()
        assert cached(7) == cached(7) == 8
        active_caller()
        for n in range(2, 83):
            leaf(n)
        try:
            fail()
        except LookupError:
            return bridge()


def fail():
    raise LookupError


external = {"leaf": leaf}
exec(compile("def bridge(): return leaf(8)", "<external>", "exec"), external)
bridge = external["bridge"]


def capture(arch, limit):
    cached.__wrapped__.cache_clear()
    recorder = bp.configure(
        mode="trace",
        no_source=True,
        output=f"recording-{arch}-{limit}.json",
        max_events=limit,
        _trace_arch=arch,
    )
    recorder.clock = itertools.count(recorder.origin, 11).__next__
    assert workload() == 9
    data = bp.finish()["profile"]
    expected = "python-sys.monitoring" if arch and monitored else "python-sys.setprofile"
    assert data.pop("collector") == expected
    counts = {f["name"]: f["recorded_count"] for f in data["summary"]["functions"]}
    assert counts["generate"] == 7 and counts["cached"] == 2
    if data["dropped"] == 0:
        caller = next(e for e in data["events"] if e["name"] == "active_caller")
        children = [e for e in data["events"] if e["parent"] == caller["id"]]
        assert [e["name"] for e in children] == ["leaf", "leaf"]
        assert children[0]["line"] < children[1]["line"]
    assert counts["leaf"] == 87 + 3 + sum(range(1, 13)) and counts["request"] == 1
    assert data["summary"]["incomplete_calls"] == 0
    return data


def worker():
    ready.set()
    resume.wait()
    assert leaf(0) == 1
    hooks.append(sys.getprofile())


def extension_events():
    # Model a native extension that reports a synthetic scope on this frame.
    code = leaf.__code__.replace(co_filename="<extension>")
    for event, args in ((monitor.events.PY_START, ()), (monitor.events.PY_RETURN, (None,))):
        callback = monitor.register_callback(tool, event, None)
        monitor.register_callback(tool, event, callback)
        callback(code, 0, *args)
    return leaf(1)


# The CLI has its own capture. Close it before arming either test recorder.
target = bp._active._trace_arch
monitored = bp._active._native is not None and sys.version_info >= (3, 12)
if monitored:
    monitor = sys.monitoring
    tool = monitor.PROFILER_ID
    assert sys.getprofile() is None and threading.getprofile() is None
    assert monitor.get_tool(tool) == "baseline-profiler"
if (
    sys.implementation.name == "cpython"
    and (3, 11) <= sys.version_info < (3, 16)
    and sys.maxsize > 2**32
    and "t" not in getattr(sys, "abiflags", "")
    and not hasattr(sys, "getobjects")
    and sys.platform in ("darwin", "linux")
    and target == os.uname().machine
    and not (sys.platform == "linux" and os.statvfs(bp.__file__).f_flag & os.ST_NOEXEC)
):
    assert bp._active._native is not None
ready, resume = threading.Event(), threading.Event()
hooks = []
thread = threading.Thread(target=worker)
thread.start()
ready.wait()
bp.finish()
resume.set()
thread.join()
assert hooks == [None]
if monitored:
    assert monitor.get_tool(tool) is None
    assert monitor.get_events(tool) == 0

for cap in (1, 3, 8, 100, 20_000):
    reference = capture(None, cap)
    actual = capture(target, cap)
    assert actual == reference, (cap, actual["summary"], reference["summary"])


def record_new_definitions():
    import types

    functions = [
        types.FunctionType(leaf.__code__.replace(co_name=f"fn_{i}"), globals()) for i in range(4096)
    ]
    barrier = threading.Barrier(8)

    def work(group):
        barrier.wait(timeout=5)
        for function in group:
            function(0)

    workers = [threading.Thread(target=work, args=(functions[i::8],)) for i in range(8)]
    previous = sys.getswitchinterval()
    bp.configure(
        mode="trace", output="threads.json", max_events=3, no_source=True, _trace_arch=target
    )
    try:
        sys.setswitchinterval(1e-6)
        for worker in workers:
            worker.start()
        for worker in workers:
            worker.join()
    finally:
        sys.setswitchinterval(previous)
        summary = bp.finish()["profile"]["summary"]
    seen = {
        row["name"]: row["recorded_count"]
        for row in summary["functions"]
        if row["name"].startswith("fn_")
    }
    assert seen == {f"fn_{i}": 1 for i in range(len(functions))}
    assert summary["incomplete_calls"] == 0


record_new_definitions()


def check_monitor_ownership():
    monitor.use_tool_id(tool, "foreign")
    try:
        try:
            bp.configure(mode="trace", output="busy.json", _trace_arch=target)
        except RuntimeError as error:
            assert "monitoring" in str(error)
        else:
            raise AssertionError("overwrote an active monitoring tool")
        assert monitor.get_tool(tool) == "foreign"
    finally:
        monitor.free_tool_id(tool)

    ready.clear()
    resume.clear()
    thread = threading.Thread(target=worker)
    thread.start()
    ready.wait()
    bp.configure(mode="trace", no_source=True, output="existing.json", _trace_arch=target)
    assert extension_events() == 2
    resume.set()
    thread.join()
    data = bp.finish()["profile"]
    summary = data["summary"]
    assert sum(f["recorded_count"] for f in summary["functions"] if f["name"] == "leaf") == 2
    extension = next(e for e in data["events"] if e["name"] == "extension_events")
    assert any(e["name"] == "leaf" and e["parent"] == extension["id"] for e in data["events"])
    assert summary["incomplete_calls"] == 0
    assert monitor.get_tool(tool) is None


def check_replacement(reuse_id):
    def foreign(*args):
        pass

    bp.configure(mode="trace", no_source=True, output="replaced.json", _trace_arch=target)
    name = monitor.get_tool(tool)
    if reuse_id:
        mask = monitor.get_events(tool)
        monitor.set_events(tool, 0)
        while mask:
            event = mask & -mask
            monitor.register_callback(tool, event, None)
            mask ^= event
        monitor.free_tool_id(tool)
        monitor.use_tool_id(tool, name)
    event = monitor.events.PY_START
    original = monitor.register_callback(tool, event, foreign)
    try:
        try:
            bp.finish()
        except RuntimeError as error:
            assert "registration changed" in str(error)
        else:
            raise AssertionError("saved a capture after its callbacks were replaced")
        assert (original is None) == reuse_id
        assert monitor.get_tool(tool) is name
        assert monitor.register_callback(tool, event, None) is foreign
    finally:
        monitor.set_events(tool, 0)
        monitor.free_tool_id(tool)


if monitored:
    check_monitor_ownership()
    check_replacement(reuse_id=False)
    check_replacement(reuse_id=True)
