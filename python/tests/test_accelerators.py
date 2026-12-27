import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from baseline_profiler import Recorder
from baseline_profiler._accelerators import AcceleratorSampler, _mps_readings

PACKAGE = str(Path(__file__).resolve().parents[1])


class AcceleratorTest(unittest.TestCase):
    def sampler(self, backend="mps", max_points=4):
        ticks = iter(range(1000))
        return AcceleratorSampler(backend, lambda: next(ticks), 0, max_points)

    def test_mps_does_not_import_framework(self):
        with patch.dict(sys.modules, {"torch": None}):
            self.assertEqual(list(_mps_readings(self.fail, lambda: False)), [])

    def test_mps_partial_and_zero_values(self):
        mps = SimpleNamespace(is_available=lambda: True, current_allocated_memory=lambda: 0)
        with patch.dict(sys.modules, {"torch": SimpleNamespace(mps=mps)}):
            self.assertEqual(
                list(_mps_readings(self.fail, lambda: False)),
                [("MPS tensor memory", "bytes", "mps:0", 0)],
            )

    def test_mps_unavailable_does_not_read_memory(self):
        mps = SimpleNamespace(is_available=lambda: False, current_allocated_memory=self.fail)
        with patch.dict(sys.modules, {"torch": SimpleNamespace(mps=mps)}):
            self.assertEqual(list(_mps_readings(self.fail, lambda: False)), [])

    def test_mps_failed_metric_preserves_others(self):
        def broken():
            raise RuntimeError("private runtime detail")

        errors = []
        mps = SimpleNamespace(
            is_available=lambda: True,
            current_allocated_memory=broken,
            driver_allocated_memory=lambda: 123,
            recommended_max_memory=lambda: 456,
        )
        with patch.dict(sys.modules, {"torch": SimpleNamespace(mps=mps)}):
            self.assertEqual(
                list(_mps_readings(errors.append, lambda: False)),
                [
                    ("MPS driver memory", "bytes", "mps:0", 123),
                    ("MPS recommended memory", "bytes", "mps:0", 456),
                ],
            )
        self.assertEqual(errors, ["memory reading failed (RuntimeError)"])

    def test_bounded_retention_preserves_real_latest_points(self):
        for limit in (1, 2, 3, 4):
            sampler = self.sampler(max_points=limit)
            with patch("baseline_profiler._accelerators._mps_readings") as read:
                for value in range(31):
                    read.return_value = [("memory", "bytes", "mps:0", value)]
                    sampler.poll()
            series = list(sampler.series.values())[0]
            self.assertLessEqual(len(series["points"]), limit)
            self.assertEqual(series["points"][-1], [30, 30])
            self.assertTrue(all(timestamp == value for timestamp, value in series["points"]))
            self.assertTrue(series["point_limit_reached"])
            self.assertEqual(series["sampling_interval_ns"], 250_000_000)

    def test_tpu_multiple_devices_remain_separate(self):
        readings = [("TPU memory", "bytes", f"tpu:{index}", index) for index in range(2)]
        provider = SimpleNamespace(tpu_readings=lambda warn, cancelled: readings)
        sampler = self.sampler("tpu")
        with patch.dict(sys.modules, {"baseline_profiler._tpu": provider}):
            sampler.poll()
        self.assertEqual(len(sampler.series), 2)
        self.assertEqual([s["device"] for s in sampler.series.values()], ["tpu:0", "tpu:1"])
        self.assertTrue(
            all(s["sampling_interval_ns"] == 1_000_000_000 for s in sampler.series.values())
        )

    def test_invalid_values_are_omitted_with_one_warning(self):
        sampler = self.sampler()
        readings = [("memory", "bytes", "mps:0", value) for value in (None, True, -1, float("nan"))]
        readings.append(("valid", "bytes", "mps:0", 0))
        warning = io.StringIO()
        with (
            patch("baseline_profiler._accelerators._mps_readings", return_value=readings),
            contextlib.redirect_stderr(warning),
        ):
            sampler.poll()
        self.assertEqual(list(sampler.series), [("valid", "mps:0")])
        self.assertEqual(len(warning.getvalue().splitlines()), 1)

    def test_bounded_device_metadata(self):
        sampler = self.sampler()
        readings = [("memory", "bytes", f"tpu:{index}", index) for index in range(100)]
        with (
            patch("baseline_profiler._accelerators._mps_readings", return_value=readings),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            sampler.poll()
        self.assertEqual(len(sampler.series), 64)

    def test_final_poll_can_capture_short_workload(self):
        sampler = self.sampler()
        initial = threading.Event()
        calls = []

        def read(warn, cancelled):
            calls.append(None)
            return [] if len(calls) == 1 else [("memory", "bytes", "mps:0", 12)]

        wait = sampler.stop.wait

        def waiting(timeout):
            initial.set()
            return wait(timeout)

        with (
            patch("baseline_profiler._accelerators._mps_readings", side_effect=read),
            patch.object(sampler.stop, "wait", side_effect=waiting),
        ):
            sampler.start()
            self.assertTrue(initial.wait(1))
            series = sampler.close()
        self.assertEqual(series[0]["points"], [[0, 12]])
        self.assertFalse(sampler.worker.is_alive())
        self.assertEqual(sampler.close(), series)

    def test_stuck_poll_is_not_joined_forever_or_allowed_to_mutate_snapshot(self):
        sampler = self.sampler()
        entered = threading.Event()
        release = threading.Event()

        def read(warn, cancelled):
            entered.set()
            release.wait(2)
            return [("memory", "bytes", "mps:0", 12)]

        warning = io.StringIO()
        with (
            patch("baseline_profiler._accelerators._mps_readings", side_effect=read),
            contextlib.redirect_stderr(warning),
        ):
            sampler.start()
            try:
                self.assertTrue(entered.wait(1))
                series = sampler.close()
                self.assertEqual(series, [])
                self.assertTrue(sampler.worker.is_alive())
            finally:
                release.set()
                sampler.worker.join(1)
        self.assertFalse(sampler.worker.is_alive())
        self.assertEqual(sampler.series, {})
        self.assertIn("unfinished readings omitted", warning.getvalue())

    def test_close_during_poll_keeps_result_without_polling_twice(self):
        for values in ([], [("memory", "bytes", "mps:0", 12)]):
            with self.subTest(values=values):
                self.check_close_during_poll(values)

    def check_close_during_poll(self, values):
        sampler = self.sampler()
        entered, release = threading.Event(), threading.Event()
        calls, result = [], []

        def read(*args):
            calls.append(None)
            entered.set()
            release.wait(2)
            return values

        with (
            patch("baseline_profiler._accelerators._mps_readings", side_effect=read),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            sampler.start()
            self.assertTrue(entered.wait(1))
            closer = threading.Thread(target=lambda: result.append(sampler.close()))
            closer.start()
            try:
                self.assertTrue(sampler.stop.wait(1))
            finally:
                release.set()
                closer.join(1)
                sampler.worker.join(1)
        self.assertFalse(closer.is_alive())
        self.assertEqual(len(calls), 1)
        self.assertEqual(len(result[0]), len(values))
        if values:
            self.assertEqual(result[0][0]["points"], [[0, 12]])

    def test_timeout_before_negative_mps_result_stops_subsequent_native_reads(self):
        sampler = self.sampler()
        entered, release = threading.Event(), threading.Event()
        calls = []

        def initial():
            calls.append("initial")
            entered.set()
            release.wait(2)
            return -1

        def later():
            calls.append("later")
            return 10

        mps = SimpleNamespace(
            is_available=lambda: True,
            current_allocated_memory=initial,
            driver_allocated_memory=later,
        )
        with (
            patch.dict(sys.modules, {"torch": SimpleNamespace(mps=mps)}),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            sampler.start()
            try:
                self.assertTrue(entered.wait(1))
                result = sampler.close()
                self.assertEqual(result, [])
            finally:
                release.set()
                sampler.worker.join(1)
        self.assertFalse(sampler.worker.is_alive())
        self.assertEqual(calls, ["initial"])
        self.assertEqual(sampler.series, {})

    def test_no_available_readings_reports_absence(self):
        sampler = self.sampler()
        warning = io.StringIO()
        with (
            patch.dict(sys.modules, {"torch": None}),
            contextlib.redirect_stderr(warning),
        ):
            sampler.start()
            self.assertEqual(sampler.close(), [])
        self.assertIn("no readings available", warning.getvalue())

    def test_invalid_backend_fails_before_start(self):
        with self.assertRaisesRegex(ValueError, "accelerator must be"):
            Recorder(accelerator="cuda")

    def run_capture(self, mode, accelerator):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "run.json"
            script = (
                "import sys, time\n"
                "from types import SimpleNamespace\n"
                "import baseline_profiler as bp\n"
                "def accelerator_read():\n    return 42\n"
                "sys.modules['torch'] = SimpleNamespace(mps=SimpleNamespace(\n"
                "    is_available=lambda: True, current_allocated_memory=accelerator_read))\n"
                f"bp.configure(output={str(output)!r}, mode={mode!r}, accelerator={accelerator!r},\n"
                "             no_source=True, include_dependencies=True)\n"
                "bp.metric('loss', 3)\n"
                "time.sleep(0.04)\n"
                "bp.finish()\n"
                "assert 'baseline_profiler._accelerators' in sys.modules\n"
                if accelerator
                else (
                    "import sys\nimport baseline_profiler as bp\n"
                    f"bp.configure(output={str(output)!r})\n"
                    "bp.finish()\n"
                    "assert 'baseline_profiler._accelerators' not in sys.modules\n"
                    "assert 'baseline_profiler._tpu' not in sys.modules\n"
                    "assert 'torch' not in sys.modules\n"
                )
            )
            script_path = Path(directory) / "workload.py"
            script_path.write_text(script)
            result = subprocess.run(
                [sys.executable, str(script_path)],
                cwd=directory,
                env=dict(os.environ, PYTHONPATH=PACKAGE),
                capture_output=True,
                text=True,
                timeout=10,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            return json.loads(output.read_text())

    def test_default_does_not_load_accelerator_code(self):
        run = self.run_capture("spans", None)
        self.assertEqual(run["profile"]["series"], [])

    def test_modes_have_real_timestamps_without_sampler_frames_or_application_pollution(self):
        for mode in ("spans", "trace", "sample"):
            with self.subTest(mode=mode):
                run = self.run_capture(mode, "mps")
                self.assertEqual(run["status"], "completed")
                self.assertEqual(set(run["metrics"]), {"loss", "wall_time_s"})
                series = run["profile"]["series"]
                self.assertEqual([s["name"] for s in series], ["loss", "MPS tensor memory"])
                self.assertTrue(series[1]["points"])
                self.assertTrue(
                    all(
                        0 <= timestamp <= run["profile"]["duration_ns"]
                        for timestamp, _ in series[1]["points"]
                    )
                )
                self.assertFalse(
                    any(event["name"] == "accelerator_read" for event in run["profile"]["events"])
                )


if __name__ == "__main__":
    unittest.main()
