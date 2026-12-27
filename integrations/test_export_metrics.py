import contextlib
import io
import json
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import export_metrics as adapter


class ExportTests(unittest.TestCase):
    def setUp(self):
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
        for value in [True, float("nan"), float("inf"), "4"]:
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
        sdk = Mock()
        sdk.init.return_value = run
        with patch.object(adapter.importlib, "import_module", return_value=sdk) as load:
            adapter.export_metrics("wandb", {"x": 2}, self.temp.name, "alias", "project")
        load.assert_called_once_with("wandb")
        self.assertEqual(sdk.init.call_args.kwargs["mode"], "offline")
        run.log.assert_called_once_with({"x": 2}, step=0)
        run.finish.assert_called_once()
        sdk.Settings.assert_called_once_with(disable_git=True, disable_code=True)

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


if __name__ == "__main__":
    unittest.main()
