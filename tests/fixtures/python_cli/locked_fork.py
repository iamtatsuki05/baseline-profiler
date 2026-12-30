"""A fork must not acquire locks owned by threads that disappear in the child."""

import os
import sys
import threading

import baseline_profiler as bp

ready = threading.Event()
release = threading.Event()
timed_out = threading.Event()


def hold():
    with bp._active.lock, bp._active_lock:
        ready.set()
        if not release.wait(5):
            timed_out.set()


def child_work():
    bp.argument("child", True)


thread = threading.Thread(target=hold)
thread.start()
assert ready.wait(5)
pid = os.fork()
if pid == 0:
    child_work()
    sys.exit(0)
release.set()
thread.join()
assert os.waitpid(pid, 0) == (pid, 0)
assert not timed_out.is_set()
