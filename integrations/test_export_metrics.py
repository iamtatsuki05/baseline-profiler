import contextlib
import io
import json
import os
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from python.baseline_profiler import export as adapter


class ExportTests(unittest.TestCase):
    def setUp(self):
        sdk_guard = patch.object(
            adapter.importlib, "import_module", side_effect=AssertionError("unexpected SDK import")
        )
        sdk_guard.start()
        self.addCleanup(sdk_guard.stop)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.input = Path(self.temp.name) / "run.json"
        self.input.write_text(
            json.dumps(
                {
                    "name": "private",
                    "args": {"token": "private"},
                    "profile": {"sources": {"private": "secret"}},
                    "metrics": {"latency_ms": 4.2, "accuracy": 0.9},
                }
            )
        )

    def test_selection_excludes_all_unselected_material(self):
        self.assertEqual(adapter.selected_metrics(self.input, ["latency_ms"]), {"latency_ms": 4.2})
        for names in [[], ["missing"], ["accuracy", "accuracy"]]:
            with self.assertRaises(ValueError):
                adapter.selected_metrics(self.input, names)

    def test_nonfinite_and_boolean_are_rejected(self):
        for value in [True, float("nan"), float("inf"), "4", 10**400]:
            self.input.write_text(json.dumps({"metrics": {"x": value}}))
            with self.assertRaises(ValueError):
                adapter.selected_metrics(self.input, ["x"])

    def test_dry_run_needs_no_sdk_or_output_directory(self):
        output = Path(self.temp.name) / "absent"
        block_sdk = patch.object(
            adapter.importlib, "import_module", side_effect=AssertionError("SDK loaded")
        )
        with block_sdk, contextlib.redirect_stdout(io.StringIO()) as stdout:
            adapter.main(
                [
                    "wandb",
                    "--input",
                    str(self.input),
                    "--metric",
                    "accuracy",
                    "--output-dir",
                    str(output),
                    "--name",
                    "demo",
                    "--project",
                    "demo",
                    "--dry-run",
                ]
            )
        self.assertEqual(json.loads(stdout.getvalue())["mode"], "dry_run")
        self.assertFalse(output.exists())

    def test_wandb_is_offline_and_finishes(self):
        run = Mock(id="local-id", dir="local-dir")
        sdk = Mock(run=None)
        sdk.init.return_value = run
        with patch.object(adapter.importlib, "import_module", return_value=sdk) as load:
            adapter.export_metrics("wandb", {"x": 2}, self.temp.name, "alias", "project")
        load.assert_called_once_with("wandb")
        self.assertEqual(sdk.init.call_args.kwargs["mode"], "offline")
        run.log.assert_called_once_with({"x": 2}, step=0)
        run.finish.assert_called_once()
        sdk.Settings.assert_called_once_with(
            disable_git=True,
            disable_code=True,
            x_disable_stats=True,
            x_disable_meta=True,
            disable_job_creation=True,
            console="off",
        )

    def test_mlflow_uri_is_local_and_metrics_are_exact(self):
        client = Mock()
        client.get_experiment_by_name.return_value = None
        client.create_experiment.return_value = "exp"
        client.create_run.return_value = types.SimpleNamespace(
            info=types.SimpleNamespace(run_id="run")
        )
        sdk = Mock()
        sdk.MlflowClient.return_value = client
        with patch.object(adapter.importlib, "import_module", return_value=sdk):
            adapter.export_metrics("mlflow", {"x": 2}, self.temp.name, "alias", "project")
        self.assertEqual(
            sdk.MlflowClient.call_args.kwargs["tracking_uri"],
            Path(self.temp.name).resolve().as_uri(),
        )
        client.log_metric.assert_called_once_with("run", "x", 2, step=0)
        client.set_terminated.assert_called_once_with("run", status="FINISHED")


class SeriesExportTests(unittest.TestCase):
    def setUp(self):
        ExportTests.setUp(self)
        self.record = json.loads(self.input.read_text())
        self.record["profile"]["duration_ns"] = 30
        self.record["profile"]["series"] = [
            {
                "name": "GPU usage",
                "device": "mps:0",
                "unit": "%",
                "points": [[10, 1], [10, 2], [20, 3]],
            },
            {
                "name": "GPU usage",
                "device": "cuda:1",
                "unit": "%",
                "points": [[10, 4], [20, 5], [30, 6]],
            },
            {"name": "private", "device": "secret", "unit": "private", "points": [[0, 999]]},
        ]
        self.write_record()

    def write_record(self):
        self.input.write_text(json.dumps(self.record))

    def select(self, selectors=None, names=None):
        return adapter.selected_data(
            self.input,
            names or [],
            selectors if selectors is not None else [["GPU usage", "mps:0"]],
        )

    def cli(self, *extra):
        return [
            "wandb",
            "--input",
            str(self.input),
            "--output-dir",
            str(Path(self.temp.name) / "absent"),
            "--name",
            "alias",
            "--project",
            "project",
            *extra,
        ]

    def test_series_only_dry_run_is_explicit_and_never_loads_sdk(self):
        with contextlib.redirect_stdout(io.StringIO()) as stdout:
            adapter.main(self.cli("--series", "GPU usage", "mps:0", "--dry-run"))
        result = json.loads(stdout.getvalue())
        self.assertEqual(result["metrics"], {})
        self.assertEqual(
            result["series"],
            [
                {
                    "name": "GPU usage",
                    "device": "mps:0",
                    "unit": "%",
                    "key": "series/GPU usage/mps:0 [%]",
                    "point_count": 3,
                    "start_ns": 10,
                    "end_ns": 20,
                }
            ],
        )
        self.assertNotIn("private", stdout.getvalue())
        self.assertNotIn(str(self.input), stdout.getvalue())
        self.assertFalse((Path(self.temp.name) / "absent").exists())

    def test_combined_export_preserves_every_point_and_custom_axis(self):
        metrics, series = self.select(
            [["GPU usage", "mps:0"], ["GPU usage", "cuda:1"]], ["accuracy"]
        )
        run = Mock(id="local-id", dir="local-dir")
        sdk = Mock(run=None)
        sdk.init.return_value = run
        with patch.object(adapter.importlib, "import_module", return_value=sdk):
            result = adapter.export_metrics(
                "wandb", metrics, self.temp.name, "alias", "project", series
            )
        expected = [
            {"accuracy": 0.9},
            {"elapsed_ns": 10, "series/GPU usage/mps:0 [%]": 1, "series/GPU usage/cuda:1 [%]": 4},
            {"elapsed_ns": 10, "series/GPU usage/mps:0 [%]": 2},
            {"elapsed_ns": 20, "series/GPU usage/mps:0 [%]": 3, "series/GPU usage/cuda:1 [%]": 5},
            {"elapsed_ns": 30, "series/GPU usage/cuda:1 [%]": 6},
        ]
        self.assertEqual([call.args[0] for call in run.log.call_args_list], expected)
        self.assertEqual([call.kwargs["step"] for call in run.log.call_args_list], list(range(5)))
        run.define_metric.assert_any_call("elapsed_ns")
        run.define_metric.assert_any_call("series/GPU usage/mps:0 [%]", step_metric="elapsed_ns")
        run.define_metric.assert_any_call("series/GPU usage/cuda:1 [%]", step_metric="elapsed_ns")
        run.summary.update.assert_called_once_with({"accuracy": 0.9})
        self.assertEqual(result["series"][0]["point_count"], 3)
        self.assertNotIn("private", str(run.mock_calls))
        self.assertNotIn("secret", str(run.mock_calls))

    def test_caller_owned_run_keeps_its_lifecycle_and_step(self):
        run = Mock()
        adapter.log_wandb(run, self.input, metrics=["accuracy"], series=[("GPU usage", "mps:0")])
        self.assertEqual(run.log.call_count, 4)
        self.assertEqual(run.log.call_args_list[0].args[0], {"profiler/accuracy": 0.9})
        self.assertEqual(
            run.log.call_args.args[0],
            {"profiler/elapsed_ns": 20, "profiler/series/GPU usage/mps:0 [%]": 3},
        )
        self.assertTrue(all("step" not in call.kwargs for call in run.log.call_args_list))
        run.define_metric.assert_any_call(
            "profiler/series/GPU usage/mps:0 [%]", step_metric="profiler/elapsed_ns"
        )
        run.finish.assert_not_called()
        self.assertNotIn("secret", str(run.mock_calls))

    def test_invalid_selections_leave_caller_run_untouched(self):
        run = Mock()
        with self.assertRaises(ValueError):
            adapter.log_wandb(run, self.input, metrics=["accuracy"], series=[("x", "nope")])
        self.assertFalse(run.mock_calls)

    def test_series_only_logs_from_step_zero(self):
        metrics, series = self.select()
        run = Mock(id="local-id", dir="local-dir")
        sdk = Mock(run=None)
        sdk.init.return_value = run
        with patch.object(adapter.importlib, "import_module", return_value=sdk):
            adapter.export_metrics("wandb", metrics, self.temp.name, "alias", "project", series)
        self.assertEqual([call.kwargs["step"] for call in run.log.call_args_list], [0, 1, 2])
        run.summary.update.assert_not_called()

    def test_missing_duplicate_and_ambiguous_selections_are_rejected(self):
        for selectors in [
            [],
            [["missing", "mps:0"]],
            [["GPU usage", "mps:1"]],
            [["GPU usage", "mps:0"], ["GPU usage", "mps:0"]],
        ]:
            with self.subTest(selectors=selectors), self.assertRaises(ValueError):
                self.select(selectors)
        self.record["profile"]["series"].append(self.record["profile"]["series"][0].copy())
        self.write_record()
        with self.assertRaises(ValueError):
            self.select()

    def test_invalid_points_are_rejected_before_writes(self):
        for points in [
            [],
            [[-1, 1]],
            [[True, 1]],
            [[1.5, 1]],
            [[2**53, 1]],
            [[20, 1], [10, 2]],
            [[31, 1]],
            [[10, True]],
            [[10, "1"]],
            [[10, float("nan")]],
            [[10, 10**400]],
            [[10, float("inf")]],
            [[10]],
            "invalid",
        ]:
            with self.subTest(points=points):
                self.record["profile"]["series"][0]["points"] = points
                self.write_record()
                with (
                    contextlib.redirect_stderr(io.StringIO()),
                    self.assertRaises(SystemExit) as error,
                ):
                    adapter.main(self.cli("--series", "GPU usage", "mps:0"))
                self.assertEqual(error.exception.code, 2)
                self.assertFalse((Path(self.temp.name) / "absent").exists())

    def test_invalid_units_are_rejected_and_empty_unit_is_retained(self):
        for unit in [None, 1, [], "bytes\n", "*"]:
            self.record["profile"]["series"][0]["unit"] = unit
            self.write_record()
            with self.subTest(unit=unit), self.assertRaises(ValueError):
                self.select()
        self.record["profile"]["series"][0]["unit"] = ""
        self.write_record()
        _, series = self.select()
        self.assertEqual(series[0]["unit"], "")
        self.assertEqual(series[0]["key"], "series/GPU usage/mps:0 []")

    def test_reserved_and_colliding_keys_are_rejected_before_sdk_import(self):
        for key in [
            "elapsed_ns",
            "_step",
            "_timestamp",
            "_runtime",
            "_wandb",
            "series/GPU usage/mps:0 [%]",
        ]:
            self.record["metrics"][key] = 1
            self.write_record()
            with (
                self.subTest(key=key),
                contextlib.redirect_stderr(io.StringIO()),
                self.assertRaises(SystemExit),
            ):
                adapter.main(self.cli("--metric", key, "--series", "GPU usage", "mps:0"))
        self.record["profile"]["series"] = [
            {"name": "a/b", "device": "c", "unit": "%", "points": [[1, 1]]},
            {"name": "a", "device": "b/c", "unit": "%", "points": [[1, 2]]},
        ]
        self.write_record()
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            adapter.main(self.cli("--series", "a/b", "c", "--series", "a", "b/c", "--dry-run"))

    def test_existing_wandb_run_is_not_reused_or_finished(self):
        sdk = Mock()
        output = Path(self.temp.name) / "absent"
        with (
            patch.object(adapter.importlib, "import_module", return_value=sdk),
            self.assertRaises(ValueError),
        ):
            adapter.export_metrics("wandb", {"x": 2}, output, "alias", "project")
        sdk.init.assert_not_called()
        sdk.run.finish.assert_not_called()
        self.assertFalse(output.exists())

    def test_wandb_failure_finishes_with_failure_and_finish_errors_propagate(self):
        for failure in ["log", "finish"]:
            run = Mock(id="local-id", dir="local-dir")
            getattr(run, failure).side_effect = RuntimeError(failure)
            sdk = Mock(run=None)
            sdk.init.return_value = run
            with (
                self.subTest(failure=failure),
                patch.object(adapter.importlib, "import_module", return_value=sdk),
                self.assertRaisesRegex(RuntimeError, failure),
            ):
                adapter.export_metrics("wandb", {"x": 2}, self.temp.name, "alias", "project")
            if failure == "log":
                run.finish.assert_called_once_with(exit_code=1)
            else:
                run.finish.assert_called_once_with()

    def test_cli_isolates_ambient_config_and_restores_it_after_failure(self):
        cwd = Path.cwd()

        def missing_sdk(name):
            self.assertNotEqual(Path.cwd(), cwd)
            self.assertNotIn("WANDB_RUN_ID", os.environ)
            self.assertEqual(os.environ["WANDB_MODE"], "offline")
            self.assertEqual(Path(os.environ["WANDB_CONFIG_DIR"]).resolve(), Path.cwd())
            raise ImportError(name)

        with (
            patch.dict(os.environ, WANDB_RUN_ID="ambient", WANDB_MODE="online"),
            patch.object(adapter.importlib, "import_module", side_effect=missing_sdk),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            with self.assertRaises(SystemExit):
                adapter.main(self.cli("--metric", "accuracy"))
            self.assertEqual(Path.cwd(), cwd)
            self.assertEqual(os.environ["WANDB_MODE"], "online")
            self.assertEqual(os.environ["WANDB_RUN_ID"], "ambient")

    def test_offline_writer_isolates_settings_for_direct_invocations(self):
        original = Path.cwd()
        run = Mock(id="local", dir="test")
        sdk = Mock(run=None)

        def init(**kwargs):
            self.assertNotIn("WANDB_RUN_ID", os.environ)
            self.assertEqual(os.environ.get("WANDB_MODE"), "offline")
            self.assertNotEqual(Path.cwd(), original)
            return run

        sdk.init.side_effect = init
        with (
            patch.dict(os.environ, WANDB_RUN_ID="ambient", WANDB_MODE="online"),
            patch.object(adapter.importlib, "import_module", return_value=sdk),
        ):
            adapter.export_metrics("wandb", {"x": 1}, self.temp.name, "demo", "demo")
            self.assertEqual(Path.cwd(), original)
            self.assertEqual(os.environ["WANDB_RUN_ID"], "ambient")
            self.assertEqual(os.environ["WANDB_MODE"], "online")

    def test_sdk_error_omits_credentials_and_tracebacks(self):
        sdk = Mock(run=None)
        sdk.init.side_effect = RuntimeError("private credential")
        stderr = io.StringIO()
        with (
            patch.object(adapter.importlib, "import_module", return_value=sdk),
            contextlib.redirect_stderr(stderr),
            self.assertRaises(SystemExit) as error,
        ):
            adapter.main(self.cli("--metric", "accuracy"))
        self.assertEqual(error.exception.code, 2)
        self.assertIn("RuntimeError", stderr.getvalue())
        self.assertNotIn("private credential", stderr.getvalue())
        self.assertNotIn("Traceback", stderr.getvalue())

    def test_sdk_stdout_does_not_corrupt_json(self):
        run = Mock(id="local-id", dir="local-dir")
        sdk = Mock(run=None)

        def init(**kwargs):
            print("SDK output")
            return run

        sdk.init.side_effect = init

        def load(name):
            print("SDK import output")
            return sdk

        with (
            patch.object(adapter.importlib, "import_module", side_effect=load),
            contextlib.redirect_stdout(io.StringIO()) as stdout,
            contextlib.redirect_stderr(io.StringIO()) as stderr,
        ):
            adapter.main(self.cli("--metric", "accuracy"))
        self.assertEqual(json.loads(stdout.getvalue())["run_id"], "local-id")
        self.assertIn("SDK output", stderr.getvalue())
        self.assertIn("SDK import output", stderr.getvalue())

    def test_mlflow_series_are_rejected_without_sdk_or_writes(self):
        argv = self.cli("--series", "GPU usage", "mps:0", "--dry-run")
        argv[0] = "mlflow"
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            adapter.main(argv)
        self.assertFalse((Path(self.temp.name) / "absent").exists())


if __name__ == "__main__":
    unittest.main()
