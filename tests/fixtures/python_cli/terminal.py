"""Exercise a private controlling terminal without sending signals to the test runner."""

import contextlib
import json
import os
import pty
import select
import signal
import sys
import time
from pathlib import Path


def wait_for(predicate):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        if result := predicate():
            return result
        time.sleep(0.01)
    raise RuntimeError("terminal handshake timed out")


def target():
    def interrupted(number, frame):
        with Path("signals").open("a") as log:
            log.write(f"{number}\n")
        time.sleep(0.05)
        raise SystemExit(0)

    signal.signal(signal.SIGINT, interrupted)
    if sys.stdin.isatty():
        assert os.tcgetpgrp(0) == os.getpgrp()
        assert input() == "hello"
    else:
        with open("/dev/tty") as console:
            assert os.tcgetpgrp(console.fileno()) == os.getpgrp()
            assert console.readline() == "hello\n"
    Path("ready").touch()
    signal.pause()


def check(binary, direct, redirect=False):
    folder = Path("redirect" if redirect else "direct" if direct else "keyboard")
    folder.mkdir()
    pid, terminal = pty.fork()
    if not pid:
        os.chdir(folder)
        if redirect:
            with open(os.devnull) as empty:
                os.dup2(empty.fileno(), 0)
        os.execv(
            binary,
            [binary, "run", "--no-system", "--", sys.executable, __file__, "target"],
        )

    try:
        os.write(terminal, b"hello\n")
        wait_for((folder / "ready").exists)
        if direct:
            os.kill(pid, signal.SIGINT)
        else:
            os.write(terminal, b"\x03")

        def finished():
            if select.select([terminal], [], [], 0)[0]:
                with contextlib.suppress(OSError):
                    os.read(terminal, 4096)
            waited, status = os.waitpid(pid, os.WNOHANG)
            return (waited, status) if waited else None

        _, status = wait_for(finished)
        assert os.waitstatus_to_exitcode(status) == (130 if direct else 0)
        assert (folder / "signals").read_text().splitlines() == [str(signal.SIGINT.value)]
        assert json.loads((folder / "prof-run.json").read_text())["args"]["prof_pid"]
    finally:
        os.close(terminal)
        try:
            if not os.waitpid(pid, os.WNOHANG)[0]:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except ChildProcessError:
            pass


if __name__ == "__main__":
    if sys.argv[1] == "target":
        target()
    else:
        for direct in [True, False]:
            check(sys.argv[1], direct)
        check(sys.argv[1], direct=True, redirect=True)
