"""Per-chip readings from the workload's Cloud TPU runtime."""

import os
import sys
from pathlib import Path

_COUNTERS = (
    ("duty_cycle_pct", "TPU duty cycle", "%"),
    ("tensorcore_util", "TPU TensorCore utilization", "%"),
    ("hbm_capacity_usage", "TPU HBM used", "bytes"),
    ("hbm_capacity_total", "TPU HBM total", "bytes"),
)


def _has_device():
    return any(Path("/dev").glob("accel[0-9]*")) or any(Path("/dev/vfio").glob("[0-9]*"))


def tpu_readings(warn, cancelled):
    # Importing libtpu configures the application environment. A metric query
    # on a CPU-only host can also block on the cloud metadata service.
    if sys.modules.get("libtpu") is None and not os.environ.get("TPU_LIBRARY_PATH"):
        return
    if not _has_device():
        return
    from libtpu.sdk import tpumonitoring

    for key, name, unit in _COUNTERS:
        if cancelled():
            return
        try:
            metric = tpumonitoring.get_metric(key)
            if cancelled():
                return
            values = metric.data()
        except Exception as error:
            warn("metric reading failed (" + type(error).__name__ + ")")
            continue
        for index, raw in enumerate(values):
            if isinstance(raw, bool) or not isinstance(raw, (str, int, float)):
                continue
            try:
                value = float(raw)
            except (ValueError, OverflowError):
                continue
            if unit == "%":
                if not 0 <= value <= 100:
                    continue
            elif not value.is_integer() or not 0 <= value <= 9007199254740991:
                continue
            yield name, unit, f"tpu:{index}", value
