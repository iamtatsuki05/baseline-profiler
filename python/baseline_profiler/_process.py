"""Process boundaries for the private command-launcher session."""

import atexit
import functools
import json
import os
import re
import signal
import sys
import threading
from pathlib import Path

import baseline_profiler as sdk


class Session:
    def __init__(self, directory):
        self.directory = Path(directory)
        with (self.directory / "settings.json").open(encoding="utf-8") as handle:
            self.settings = json.load(handle)
        self.recorder = None
        self.status = "completed"
        self.flushing = False
        self.terminating = False
        self.label = "python"

    def start(self):
        if self.recorder is not None:
            return
        pid = os.getpid()
        marker = self.directory / "active" / str(pid)
        marker.touch(mode=0o600, exist_ok=False)
        output = self.directory / (str(pid) + "-" + os.urandom(8).hex() + ".partial")
        options = {key: value for key, value in self.settings.items() if key != "args"}
        self.recorder = sdk.configure(
            **options,
            output=str(output),
            name=f"{self.label} [pid {pid}]",
            _capture_dependencies=True,
        )

        # Sort workers without scanning their event payloads. Keep the absolute
        # clock reading inside the private session directory.
        start = self.recorder.host_origin
        if start is None:
            start = self.recorder.origin
        destination = self.directory / "records" / f"{start}-{output.stem}.json"

        def publish(recorder, status):
            if recorder.closed:
                return None
            self.flushing = True
            try:
                result = recorder._save(status)
                if result is not None:
                    os.replace(output, destination)
                    marker.unlink()
                return result
            finally:
                self.flushing = False
                if self.terminating:
                    self.terminating = False
                    signal.raise_signal(signal.SIGTERM)

        sdk.argument("prof_pid", pid)
        sdk.argument("prof_ppid", os.getppid())
        for name, value in self.settings["args"].items():
            sdk.argument(name, value)
        self.recorder._publish = publish

    def finish(self, status=None):
        if self.recorder is not None:
            self.recorder.close(self.status if status is None else status)

    def terminate(self, number, frame):
        # A pool may terminate a worker as soon as it receives the last task
        # result, while the worker is still publishing its private recording.
        if self.flushing:
            self.terminating = True
            return
        signal.signal(number, signal.SIG_IGN)
        try:
            self.finish("interrupted")
        finally:
            signal.signal(number, signal.SIG_DFL)
            os.kill(os.getpid(), number)

    def save_at_exit(self):
        try:
            self.finish()
        except Exception as error:
            print("prof: process capture save failed: " + str(error), file=sys.stderr)

    def reset_child(self):
        # The parent's sampler and locks cannot be used after fork.
        sdk._active = None
        sdk._active_lock = threading.RLock()
        self.recorder = None
        self.status = "completed"
        self.flushing = False
        self.terminating = False


def _interpreter_arguments():
    if hasattr(sys, "orig_argv"):
        return sys.orig_argv
    # CPython 3.9 predates sys.orig_argv. Do not read platform process listings.
    import ctypes

    count = ctypes.c_int()
    values = ctypes.POINTER(ctypes.c_wchar_p)()
    query = ctypes.pythonapi.Py_GetArgcArgv
    query.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.POINTER(type(values))]
    query.restype = None
    query(ctypes.byref(count), ctypes.byref(values))
    return [values[index] for index in range(count.value)]


def _observe_subprocesses(directory):
    from subprocess import Popen

    def observe(method):
        @functools.wraps(method)
        def waited(child, *args, **kwargs):
            code = method(child, *args, **kwargs)
            if code:
                # SystemExit bypasses sys.excepthook. Only the waiting parent
                # can distinguish an uncaught exit from one the script handled.
                path = directory / f"exit-{os.getpid()}-{child.pid}"
                try:
                    with path.open("x", encoding="ascii") as handle:
                        handle.write(str(code))
                except FileExistsError:
                    pass
                except OSError:
                    print("prof: child exit status could not be saved", file=sys.stderr)
            return code

        return waited

    Popen.wait = observe(Popen.wait)
    Popen.poll = observe(Popen.poll)


def install(directory):
    session = Session(directory)
    _observe_subprocesses(session.directory)
    entry = sys.argv[0] if sys.argv else ""
    helper = False
    if entry in ("-c", "-m"):
        arguments = _interpreter_arguments()
        target = arguments[len(arguments) - len(sys.argv)]
        if target.startswith(entry):
            target = target[2:]
        if entry == "-c":
            helper = target.startswith(
                (
                    "from multiprocessing.resource_tracker import main;",
                    "from multiprocessing.forkserver import main;",
                    "import sys; from multiprocessing.forkserver import main;",
                )
            )
        else:
            session.label = target
    else:
        session.label = os.path.basename(entry) or "python"
    session.label = re.sub(r"[^A-Za-z0-9_.-]", "_", session.label)[:64] or "python"

    # Fork children inherit this closure. Spawn uses an explicit bootstrap
    # argument. Other commands need not import multiprocessing during startup.
    installed = False

    def observe_workers():
        nonlocal installed
        if installed:
            return
        from multiprocessing.process import BaseProcess

        original_bootstrap = BaseProcess._bootstrap

        def bootstrap(process, *args, **kwargs):
            session.start()
            try:
                code = original_bootstrap(process, *args, **kwargs)
            except BaseException:
                session.finish("failed")
                raise
            session.finish("completed" if code == 0 else "failed")
            return code

        BaseProcess._bootstrap = bootstrap
        installed = True

    if sys.argv[1:2] == ["--multiprocessing-fork"]:
        observe_workers()

    if hasattr(os, "fork"):
        original_fork = os.fork
        saved_profile = None

        def before_fork():
            nonlocal saved_profile
            saved_profile = sys.getprofile()
            sys.setprofile(None)

        def parent_after_fork():
            sys.setprofile(saved_profile)

        def child_after_fork():
            recorder = session.recorder
            thread_profile = getattr(threading, "_profile_hook", None)
            if recorder is not None and thread_profile == recorder.trace:
                threading.setprofile(None)
            session.reset_child()
            if recorder is None or saved_profile != recorder.trace:
                sys.setprofile(saved_profile)

        os.register_at_fork(
            before=before_fork, after_in_parent=parent_after_fork, after_in_child=child_after_fork
        )

        def fork():
            caller = sys._getframe(1).f_globals.get("__name__")
            pid = original_fork()
            if pid == 0:
                if caller in ("multiprocessing.popen_fork", "multiprocessing.forkserver"):
                    observe_workers()
                else:
                    session.start()
            return pid

        os.fork = fork

    def wrap_exec(original):
        def execute(*args, **kwargs):
            recording = session.recorder is not None and not session.recorder.closed
            if recording:
                session.finish()
            try:
                return original(*args, **kwargs)
            except BaseException:
                if recording:
                    session.recorder = None
                    session.start()
                raise

        return execute

    os.execv = wrap_exec(os.execv)
    os.execve = wrap_exec(os.execve)

    original_excepthook = sys.excepthook

    def excepthook(kind, value, traceback):
        session.status = "interrupted" if issubclass(kind, KeyboardInterrupt) else "failed"
        original_excepthook(kind, value, traceback)

    sys.excepthook = excepthook
    if signal.getsignal(signal.SIGTERM) == signal.SIG_DFL:
        signal.signal(signal.SIGTERM, session.terminate)

    atexit.unregister(sdk._finish_at_exit)
    atexit.register(session.save_at_exit)
    if not helper:
        session.start()
