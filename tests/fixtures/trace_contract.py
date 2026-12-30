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
    yield leaf(1)


@bp.profile
@functools.lru_cache(maxsize=4)
def cached(i):
    return leaf(i)


def workload():
    with bp.span("request"):
        assert list(generate()) == [1, 2]
        assert cached(7) == cached(7) == 8
        for n in range(83):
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
    counts = {f["name"]: f["recorded_count"] for f in data["summary"]["functions"]}
    assert counts["generate"] == 3 and counts["cached"] == 2
    assert counts["leaf"] == 87 and counts["request"] == 1
    assert data["summary"]["incomplete_calls"] == 0
    return data


def worker():
    ready.set()
    resume.wait()
    assert leaf(0) == 1
    hooks.append(sys.getprofile())


# The CLI has its own capture. Close it before arming either test recorder.
target = bp._active._trace_arch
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
