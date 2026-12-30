"""Process boundaries for the private command-launcher session."""

import atexit
import contextlib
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
        self.deferring = False
        self.terminating = False
        self.label = "python"

    @contextlib.contextmanager
    def defer_termination(self):
        # A pool can retire an idle worker while its recording is being
        # registered or published. Finish that transition before handling TERM.
        self.deferring = True
        try:
            yield
        finally:
            self.deferring = False
            if self.terminating:
                self.terminating = False
                signal.raise_signal(signal.SIGTERM)

    def start(self):
        if self.recorder is None:
            with self.defer_termination():
                self._start()

    def _start(self):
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
            with self.defer_termination():
                result = recorder._save(status)
                if result is not None:
                    os.replace(output, destination)
                    marker.unlink()
                return result

        sdk.argument("prof_pid", pid)
        sdk.argument("prof_ppid", os.getppid())
        for name, value in self.settings["args"].items():
            sdk.argument(name, value)
        self.recorder._publish = publish

    def finish(self, status=None):
        if self.recorder is not None:
            self.recorder.close(self.status if status is None else status)

    def terminate(self, number, frame):
        if self.deferring:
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
        self.deferring = False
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
    spawn_pid = os.getpid() if sys.argv[1:2] == ["--multiprocessing-fork"] else None

    def worker_entry(original):
        @functools.wraps(original)
        def bootstrap(*args, **kwargs):
            session.start()
            code = 1
            try:
                code = original(*args, **kwargs)
                return code
            finally:
                session.status = "completed" if code == 0 else "failed"
                # Spawn unwinds its Python entry point and runs atexit. Fork
                # workers can bypass both, even when their parent was spawned.
                if os.getpid() != spawn_pid:
                    session.finish()

        return bootstrap

    def observe_workers():
        nonlocal installed
        if installed:
            return
        from multiprocessing.process import BaseProcess

        BaseProcess._bootstrap = worker_entry(BaseProcess._bootstrap)
        installed = True

    if spawn_pid is not None:
        observe_workers()

    if hasattr(os, "fork"):
        original_fork = os.fork
        saved_profile = None

        def fork_monitor():
            recorder = session.recorder
            if recorder is not None and recorder._monitoring and not recorder.closed:
                return recorder._native
            return None

        def before_fork():
            nonlocal saved_profile
            if monitor := fork_monitor():
                # The child must not enter a lock held by a vanished thread.
                # Disabling events globally would also silence unrelated workers.
                monitor.pause(threading.get_ident(), True)
                return
            saved_profile = sys.getprofile()
            sys.setprofile(None)

        def parent_after_fork():
            if monitor := fork_monitor():
                monitor.pause(threading.get_ident(), False)
            else:
                sys.setprofile(saved_profile)

        def child_after_fork():
            if monitor := fork_monitor():
                monitor.detach()
                session.reset_child()
                return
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
                if caller == "multiprocessing.forkserver":
                    # Unpickling may import application modules or fail before
                    # BaseProcess._bootstrap. The fork server then uses os._exit.
                    from multiprocessing import spawn

                    spawn._main = worker_entry(spawn._main)
                elif caller == "multiprocessing.popen_fork":
                    observe_workers()
                else:
                    session.start()
            return pid

        os.fork = fork

    def wrap_exec(original):
        @functools.wraps(original)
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
    # Close once before PATH lookup. Nested execv/execve attempts then see a
    # closed recorder and cannot publish a separate run for each missing file.
    os.execvp = wrap_exec(os.execvp)
    os.execvpe = wrap_exec(os.execvpe)

    original_excepthook = sys.excepthook

    def excepthook(kind, value, traceback):
        session.status = "interrupted" if issubclass(kind, KeyboardInterrupt) else "failed"
        original_excepthook(kind, value, traceback)

    sys.excepthook = excepthook
    if signal.getsignal(signal.SIGTERM) == signal.SIG_DFL:
        signal.signal(signal.SIGTERM, session.terminate)

    atexit.unregister(sdk._finish_at_exit)
    atexit.register(session.save_at_exit)
    if helper:
        # Preloaded modules can call the SDK. Keep those calls inert in the
        # server so they cannot start a standalone prof-run.json capture.
        sdk._active = sdk.Recorder()
        sdk._active.closed = True
    else:
        session.start()
