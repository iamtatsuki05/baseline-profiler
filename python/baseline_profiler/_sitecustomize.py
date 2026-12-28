"""Private startup hook copied into a capture session by the launcher."""

import importlib.util
import os
import sys


def _chain():
    shim = sys.modules.pop("sitecustomize")
    try:
        importlib.import_module("sitecustomize")
    except ImportError as error:
        if error.name != "sitecustomize":
            raise
        sys.modules["sitecustomize"] = shim


def _start(directory):
    if "baseline_profiler" in sys.modules:
        raise RuntimeError("prof: baseline_profiler was imported before the capture hook")
    spec = importlib.util.spec_from_file_location(
        "baseline_profiler", os.path.join(directory, "baseline_profiler", "__init__.py")
    )
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    from baseline_profiler._process import install

    install(directory)


_directory = os.path.dirname(os.path.abspath(__file__))
sys.path[:] = [entry for entry in sys.path if os.path.abspath(entry) != _directory]
try:
    _chain()
finally:
    # Python reports exceptions from user customization and continues startup.
    # An otherwise healthy process must still register with the supervisor.
    try:
        _start(_directory)
    except Exception:
        marker = os.path.join(_directory, "active", str(os.getpid()))
        os.close(os.open(marker, os.O_WRONLY | os.O_CREAT, 0o600))
        raise
