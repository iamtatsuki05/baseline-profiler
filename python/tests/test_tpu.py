import contextlib
import io
import os
import sys
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from baseline_profiler._accelerators import AcceleratorSampler
from baseline_profiler._tpu import _has_device, tpu_readings


class TpuTest(unittest.TestCase):
    def readings(self, metrics, visible=True):
        def get_metric(name):
            values = metrics.get(name, [])
            return SimpleNamespace(data=lambda: values)

        monitor = SimpleNamespace(get_metric=get_metric)
        modules = {"libtpu": object(), "libtpu.sdk": SimpleNamespace(tpumonitoring=monitor)}
        with (
            patch.dict(sys.modules, modules),
            patch("baseline_profiler._tpu._has_device", return_value=visible),
        ):
            return list(tpu_readings(self.fail, lambda: False))

    def test_chip_indices_do_not_shift_after_missing_samples(self):
        result = self.readings(
            {
                "duty_cycle_pct": ["0.00", "N/A", "100.00"],
                "tensorcore_util": ["50.25", "nan", "5.75"],
                "hbm_capacity_usage": ["0", None, "8388608"],
                "hbm_capacity_total": ["30000000000"] * 3,
            }
        )
        self.assertIn(("TPU duty cycle", "%", "tpu:0", 0.0), result)
        self.assertIn(("TPU duty cycle", "%", "tpu:2", 100.0), result)
        self.assertIn(("TPU TensorCore utilization", "%", "tpu:2", 5.75), result)
        self.assertIn(("TPU HBM used", "bytes", "tpu:2", 8388608), result)
        self.assertIn(("TPU HBM total", "bytes", "tpu:1", 30000000000), result)
        self.assertEqual(len(result), 9)

    def test_invalid_counters_are_not_zero_or_clipped(self):
        self.assertEqual(
            self.readings(
                {
                    "duty_cycle_pct": ["-0.1", "100.1", "inf", True],
                    "hbm_capacity_usage": ["1.9", "-1", "NaN", False, "1e20"],
                }
            ),
            [],
        )

    def test_empty_tensorcore_metric_preserves_idle_chip_and_memory(self):
        readings = self.readings(
            {
                "duty_cycle_pct": ["0.00"],
                "tensorcore_util": [],
                "hbm_capacity_usage": ["9022976"],
                "hbm_capacity_total": ["16909336064"],
            }
        )
        self.assertCountEqual(
            readings,
            [
                ("TPU duty cycle", "%", "tpu:0", 0.0),
                ("TPU HBM used", "bytes", "tpu:0", 9022976.0),
                ("TPU HBM total", "bytes", "tpu:0", 16909336064.0),
            ],
        )

    def test_empty_runtime_and_unavailable_hardware(self):
        self.assertEqual(self.readings({}), [])
        self.assertEqual(self.readings({"duty_cycle_pct": ["30"]}, visible=False), [])
        with (
            patch.dict(sys.modules, {"libtpu": None}),
            patch.dict(os.environ, {"TPU_LIBRARY_PATH": ""}),
            patch("baseline_profiler._tpu._has_device", side_effect=AssertionError()),
        ):
            self.assertEqual(list(tpu_readings(self.fail, lambda: False)), [])

    def test_accelerator_and_vfio_nodes_gate_runtime_queries(self):
        for available, expected in [([[], []], False), ([["accel0"]], True), ([[], ["0"]], True)]:
            with patch("pathlib.Path.glob", side_effect=available):
                self.assertEqual(_has_device(), expected)

    def test_failed_native_metric_keeps_later_metrics_and_warns_once(self):
        for failure in ("get", "data"):
            with self.subTest(failure=failure):

                def broken():
                    raise RuntimeError("private runtime detail")

                def get_metric(name, failure=failure):
                    if name == "duty_cycle_pct":
                        if failure == "get":
                            broken()
                        return SimpleNamespace(data=broken)
                    return SimpleNamespace(data=lambda: [23])

                modules = {
                    "libtpu": object(),
                    "libtpu.sdk": SimpleNamespace(
                        tpumonitoring=SimpleNamespace(get_metric=get_metric)
                    ),
                }
                warning = io.StringIO()
                sampler = AcceleratorSampler("tpu", lambda: 1, 0, 4)
                with (
                    patch.dict(sys.modules, modules),
                    patch("baseline_profiler._tpu._has_device", return_value=True),
                    contextlib.redirect_stderr(warning),
                ):
                    sampler.poll()
                    sampler.poll()
                self.assertEqual(len(sampler.series), 3)
                self.assertEqual(len(warning.getvalue().splitlines()), 1)
                self.assertIn("RuntimeError", warning.getvalue())
                self.assertNotIn("private runtime detail", warning.getvalue())

    def test_close_stops_queries_after_blocked_get_or_negative_data(self):
        for blocked in ("get", "data"):
            with self.subTest(blocked=blocked):
                self.check_close_stops_queries(blocked)

    def check_close_stops_queries(self, blocked):
        sampler = AcceleratorSampler("tpu", lambda: 1, 0, 4)
        entered, release = threading.Event(), threading.Event()
        calls = []

        def data():
            calls.append("data")
            if blocked == "data":
                entered.set()
                release.wait(2)
            return [-1]

        def get_metric(name):
            calls.append(name)
            if blocked == "get":
                entered.set()
                release.wait(2)
            return SimpleNamespace(data=data)

        modules = {
            "libtpu": object(),
            "libtpu.sdk": SimpleNamespace(tpumonitoring=SimpleNamespace(get_metric=get_metric)),
        }
        with (
            patch.dict(sys.modules, modules),
            patch("baseline_profiler._tpu._has_device", return_value=True),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            sampler.start()
            try:
                self.assertTrue(entered.wait(1))
                self.assertEqual(sampler.close(), [])
            finally:
                release.set()
                sampler.worker.join(1)
        self.assertFalse(sampler.worker.is_alive())
        self.assertEqual(calls, ["duty_cycle_pct"] + (["data"] if blocked == "data" else []))
        self.assertEqual(sampler.series, {})
