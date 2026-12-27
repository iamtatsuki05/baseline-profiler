import os
import sys
import unittest
from types import SimpleNamespace
from unittest.mock import patch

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
            return list(tpu_readings())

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

    def test_empty_runtime_and_unavailable_hardware(self):
        self.assertEqual(self.readings({}), [])
        self.assertEqual(self.readings({"duty_cycle_pct": ["30"]}, visible=False), [])
        with (
            patch.dict(sys.modules, {"libtpu": None}),
            patch.dict(os.environ, {"TPU_LIBRARY_PATH": ""}),
            patch("baseline_profiler._tpu._has_device", side_effect=AssertionError()),
        ):
            self.assertEqual(list(tpu_readings()), [])

    def test_accelerator_and_vfio_nodes_gate_runtime_queries(self):
        for available, expected in [([[], []], False), ([["accel0"]], True), ([[], ["0"]], True)]:
            with patch("pathlib.Path.glob", side_effect=available):
                self.assertEqual(_has_device(), expected)
