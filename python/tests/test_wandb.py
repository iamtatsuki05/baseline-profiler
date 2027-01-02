import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from baseline_profiler.wandb import StepProfile


def child(x):
    return x + 1


def train_step(x):
    return child(child(x))


def save_checkpoint():
    pass


def update(x, *, save=False):
    loss = train_step(x)
    if save:
        save_checkpoint()
    return loss


class StepProfileTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)
        self.profile = StepProfile(self.folder, [train_step, save_checkpoint])

    def capture(self, number):
        return json.loads((self.folder / f"step-{number:03d}.json").read_text(encoding="utf-8"))

    def test_complete_trace_selected_fields_only(self):
        with patch.dict(sys.modules, wandb=None):
            loss, timing = self.profile.measure(update, 3, save=True)
            self.assertIsNone(sys.getprofile())
            _, skipped = self.profile.measure(update, 4)
        self.assertEqual(loss, 5)
        self.assertEqual(timing["calls/save_checkpoint"], 1)
        self.assertEqual(skipped["calls/save_checkpoint"], 0)
        self.assertEqual(skipped["profiler/save_checkpoint_ms"], 0)
        self.assertEqual(self.profile.rows, [timing, skipped])
        self.assertIsNot(timing, self.profile.rows[0])
        self.assertEqual(self.capture(2)["status"], "completed")
        trace = self.capture(1)["profile"]
        self.assertEqual(trace["mode"], "trace")
        self.assertEqual(trace["sources"], {})
        stats = {f["name"]: f for f in trace["summary"]["functions"]}
        self.assertEqual(stats["child"]["recorded_count"], 2)
        self.assertNotIn("calls/child", timing)
        self.assertNotIn("profiler/update_ms", timing)
        self.assertEqual(timing["profiler/train_step_ms"], stats["train_step"]["self_ns"] / 1e6)
        self.assertGreaterEqual(timing["step_ms"], timing["profiler/train_step_ms"])

    def test_panels_without_run_or_upload(self):
        self.profile.measure(update, 1)
        self.profile.measure(update, 2, save=True)
        wandb = Mock()
        with patch.dict(sys.modules, wandb=wandb):
            panels = self.profile.panels(steps=[10, 20])
        self.assertEqual(set(panels), {"profiler/self_time", "profiler/breakdown"})
        series = wandb.plot.line_series.call_args.kwargs
        self.assertEqual(series["xs"], [10, 20])
        self.assertEqual(series["keys"], ["train_step", "save_checkpoint"])
        self.assertEqual(series["ys"][1][0], 0.0)
        self.assertEqual(wandb.Table.call_args.kwargs["data"][0][:2], ["train_step", 2])
        wandb.init.assert_not_called()
        wandb.log.assert_not_called()

    def test_panel_validation(self):
        self.profile.measure(update, 1)
        self.profile.measure(update, 2)
        for steps in ([1], [1, 1], [2, 1], [-1, 2], [True, 2]):
            with self.subTest(steps=steps), self.assertRaisesRegex(ValueError, "step|Step"):
                self.profile.panels(steps=steps)
        with self.assertRaisesRegex(ValueError, "No calls captured for save_checkpoint"):
            self.profile.panels()

    def test_failed_step_releases_hook_and_preserves_file(self):
        def fail():
            raise RuntimeError("training failed")

        with self.assertRaisesRegex(RuntimeError, "training failed"):
            self.profile.measure(fail)
        self.assertIsNone(sys.getprofile())
        self.assertEqual(self.profile.rows, [])
        self.profile.measure(update, 1)
        self.assertEqual(self.capture(1)["status"], "failed")
        self.assertEqual(self.capture(2)["status"], "completed")
        with self.assertRaises(FileExistsError):
            StepProfile(self.folder, [train_step]).measure(update, 1)

    def test_save_failure_preserves_training_error(self):
        from baseline_profiler import finish

        def fail_save(status):
            finish(status)
            raise OSError("disk full")

        save = patch("baseline_profiler.wandb.finish", side_effect=fail_save)
        with save, self.assertRaises(ZeroDivisionError) as raised:
            self.profile.measure(lambda: 1 / 0)
        self.assertIsInstance(raised.exception.__cause__, OSError)
        self.assertIsNone(sys.getprofile())

    def test_invalid_targets(self):
        def generate():
            yield 1

        namespace = {}
        source = "def " + "a" * 257 + "(): pass"
        exec(compile(source, __file__, "exec"), namespace)
        for targets in (
            [],
            [child, child],
            [lambda: None],
            [namespace["a" * 257]],
            [generate],
            [len],
        ):
            with self.subTest(targets=targets), self.assertRaises((ValueError, TypeError)):
                StepProfile(self.folder, targets)
