"""Private launcher embedded by the Rust CLI."""

import atexit
import json
import os
import runpy
import signal
import sys
from pathlib import Path

from . import argument, configure, finish


def main():
    options = json.loads(os.environ.pop("BASELINE_PROFILER_CONFIG"))
    script = sys.argv[1]
    sys.argv = sys.argv[1:]
    sys.path[0] = str(Path(script).resolve().parent)
    metadata_path = options.pop("metadata_args_path", None)
    metadata_args = {}
    if metadata_path is not None:
        with open(metadata_path, encoding="utf-8") as source:
            metadata_args = json.load(source)
    configure(**options)
    for name, value in metadata_args.items():
        argument(name, value)

    def terminated(signum, frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, terminated)
    status = "completed"

    def save():
        try:
            finish(status)
        except Exception as error:
            # Keep the application's exception and exit status when saving fails.
            print("prof: capture save failed: " + str(error), file=sys.stderr)

    atexit.register(save)
    try:
        runpy.run_path(script, run_name="__main__")
    except SystemExit as error:
        if error.code is not None and error.code != 0:
            status = "failed"
        raise
    except KeyboardInterrupt:
        status = "interrupted"
        raise
    except BaseException:
        status = "failed"
        raise
