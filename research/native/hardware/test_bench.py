import csv
import json
import tempfile
import unittest
from pathlib import Path

from run import verify
from summary import summarize


def trials():
    for number, values in enumerate(((100, 130, 110), (200, 240, 225))):
        for index, name in enumerate(("plain", "baseline", "trial")):
            elapsed = values[index]
            yield {
                "case": "loop",
                "round": number,
                "mode": name,
                "system": 0,
                "body_ns": elapsed,
                "command_ns": elapsed + 80,
                "calls": 1000006,
                "threads": 1,
                "lost": 0,
                "incomplete": 0,
                "visible": 123,
                "wait_ns": 0,
            }


class PairedMeasurements(unittest.TestCase):
    def test_ratio_of_medians_and_inclusive_budget(self):
        trial = next(x for x in summarize(trials()) if x["mode"] == "trial")
        body = trial["body_ns"]
        self.assertEqual(body["within_ten_pct"], 1)
        self.assertEqual(body["faster_than_baseline"], 2)
        self.assertAlmostEqual(body["overhead_pct"], 100 * (167.5 / 150 - 1))
        self.assertAlmostEqual(body["change_pct"], 100 * (167.5 / 185 - 1))
        self.assertEqual(trial["command_ns"]["within_ten_pct"], 2)

    def test_reject_incomplete_rounds(self):
        rows = list(trials())
        reference_only = [r for r in rows if r["mode"] != "trial"]
        for damaged in (
            [],
            rows[1:],
            rows[:-1],
            rows + rows[:1],
            rows[3:],
            reference_only,
        ):
            with self.subTest(damaged=damaged), self.assertRaises(ValueError):
                summarize(damaged)

    def test_reject_invalid_capture(self):
        for key, value in (
            ("lost", 1),
            ("incomplete", 2),
            ("visible", 0),
            ("calls", 1),
            ("threads", 0),
            ("body_ns", 0),
            ("command_ns", 1),
        ):
            rows = list(trials())
            rows[-1][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                summarize(rows)

    def test_parent_checks_exercise_saved_source_and_full_counts(self):
        frame = {
            "name": "example::leaf",
            "file": "src/main.rs",
            "line": 1,
            "recorded_count": 7,
            "inclusive_ns": 9,
            "self_ns": 9,
        }
        summary = {
            "total_calls": 7,
            "threads": 1,
            "lost_transitions": 0,
            "incomplete_calls": 0,
            "functions": [frame],
        }
        root = {
            "id": 1,
            "parent": None,
            "thread": 1,
            "start_ns": 1,
            "duration_ns": 10,
            "complete": True,
        }
        child = {
            "id": 2,
            "parent": 1,
            "thread": 1,
            "start_ns": 2,
            "duration_ns": 6,
            "complete": True,
        }
        profile = {
            "summary": summary,
            "duration_ns": 20,
            "series": [],
            "collector": "rust-llvm",
            "events": [root, child],
        }
        data = {
            "status": "completed",
            "profile": profile,
            "metrics": {"native_queue_wait_ns": 0},
        }
        with tempfile.TemporaryDirectory() as path:
            report = Path(path) / "run.json"
            report.write_text(json.dumps(data))
            self.assertEqual(
                verify(report, "example", {"leaf": 7}, False),
                [7, 1, 0, 0, 0, 2, 0, "", ""],
            )
            profile["series"] = [{"points": [[6, 10], [12, 11]]}, {"points": [[3, 9]]}]
            report.write_text(json.dumps(data))
            self.assertEqual(
                verify(report, "example", {"leaf": 7}, True)[-3:], [2, 3, 6]
            )
            with self.assertRaises(ValueError):
                verify(report, "example", {"leaf": 7}, False)
            for bad in ([], [[-1, 0]], [[21, 0]]):
                profile["series"][1]["points"] = bad
                report.write_text(json.dumps(data))
                with self.assertRaises(ValueError):
                    verify(report, "example", {"leaf": 7}, True)
            profile["series"] = []
            for extra in (
                {"thread": 2},
                {"parent": 9},
                {"id": 1},
                {"duration_ns": 11},
                {"complete": False},
            ):
                profile["events"] = [root, child | extra]
                report.write_text(json.dumps(data))
                with self.subTest(extra=extra), self.assertRaises(ValueError):
                    verify(report, "example", {"leaf": 7}, False)


class PublishedMeasurements(unittest.TestCase):
    data = Path(__file__).resolve().parent / "data"

    def test_complete_rotations(self):
        for name in ("linux", "apple", "apple-release"):
            with self.subTest(name=name), (self.data / f"{name}.csv").open() as f:
                summaries = summarize(csv.DictReader(f))
                self.assertTrue(summaries)
                for result in summaries:
                    if result["pass"] in {"release", "release-monitor"}:
                        self.assertEqual(result["rounds"], 24)
                    if name == "apple-release":
                        self.assertEqual(result["rounds"], 30)

    def test_search_output_and_call_counts(self):
        digests = {}
        for source in (
            self.data / "search.csv",
            self.data.parent / "resolve/search.csv",
            self.data.parent / "launch/search.csv",
            self.data.parent / "launch/applications.csv",
            self.data.parent / "launch/wide-search.csv",
        ):
            with source.open() as f:
                for row in csv.DictReader(f):
                    tree = "deps" if row["case"] == "deps4" else "tokio"
                    self.assertEqual(len(row["digest"]), 64)
                    self.assertEqual(
                        digests.setdefault(tree, row["digest"]), row["digest"]
                    )
                    if row["mode"] == "plain":
                        continue
                    self.assertEqual(
                        int(row["anchor"]), 1698970 if tree == "deps" else 7581
                    )
                    self.assertEqual((row["lost"], row["incomplete"]), ("0", "0"))
                    self.assertGreater(int(row["calls"]), int(row["anchor"]))
                    self.assertLessEqual(int(row["main_ns"]), int(row["wall_ns"]))
        self.assertEqual(set(digests), {"deps", "tokio"})

    def test_mac_symbol_runs(self):
        directory = self.data.parent / "resolve"
        with (directory / "commands.csv").open() as f:
            results = summarize(csv.DictReader(f))
        self.assertEqual(
            {r["pass"] for r in results}, {"pilot", "stream", "repeat", "order"}
        )
        with (directory / "many.csv").open() as f:
            rows = list(csv.DictReader(f))
        expected = {
            (i, mode) for i in range(18) for mode in ("plain", "before", "after")
        }
        self.assertEqual(len(rows), len(expected))
        for row in rows:
            expected.remove((int(row["round"]), row["mode"]))
            self.assertTrue(0 < int(row["body_ns"]) <= int(row["command_ns"]))
            if row["mode"] != "plain":
                self.assertEqual(int(row["verified_sites"]), 10_000)
                self.assertGreaterEqual(int(row["calls"]), 10_000)

    def test_launch_trials_preserve_monitoring(self):
        directory = self.data.parent / "launch"
        monitored_trials = []
        for name in ("probe", "apple-probe", "commands", "blocks", "launcher", "wide"):
            with self.subTest(name=name), (directory / f"{name}.csv").open() as f:
                rows = list(csv.DictReader(f))
                self.assertTrue(summarize(rows))
                if name in ("commands", "blocks", "launcher", "wide"):
                    monitored_trials.extend(rows)
                for row in rows:
                    if row["case"] == "loop" and row["mode"] != "plain":
                        self.assertEqual(int(row["calls"]), 1_000_006)
        with (directory / "placement.csv").open() as f:
            trials = list(csv.DictReader(f))
        positions = ["12ms", "40ms", "80ms", "115ms", "150ms"]
        self.assertEqual(len(trials), 400)
        for row in trials:
            diagnostic = row["phase"] == "diagnostic" and row["mode"] != "plain"
            for field in positions:
                self.assertEqual(bool(row[field]), diagnostic)
            if row["mode"] != "plain":
                self.assertEqual(int(row["calls"]), 1_000_006)
                self.assertEqual((row["lost"], row["incomplete"]), ("0", "0"))
        for row in monitored_trials + trials:
            if row["mode"] == "plain":
                continue
            if row["mode"] == "no_system" or row.get("system") == "0":
                self.assertEqual(
                    (row["series"], row["first_ns"], row["last_first_ns"]),
                    ("0", "", ""),
                )
            else:
                self.assertEqual(row["series"], "108")
                self.assertTrue(0 <= int(row["first_ns"]) <= int(row["last_first_ns"]))

    def test_control_rounds_and_alignment(self):
        modes = {"plain", "entry", "identity", "stamp", "both"}
        seen = set()
        with (self.data / "hooks.csv").open() as f:
            for row in csv.DictReader(f):
                key = row["pass"], int(row["round"]), row["mode"]
                self.assertNotIn(key, seen)
                seen.add(key)
                self.assertGreater(int(row["body_ns"]), 0)
                if row["pass"] == "linux-aligned":
                    self.assertEqual(row["loop_mod32"], "0")
        expected = set()
        for host in ("linux", "linux-aligned", "apple"):
            cases = modes if host == "apple" else modes | {"ordered"}
            for i in range(len(cases) * 4):
                expected.update((host, i, mode) for mode in cases)
        self.assertEqual(seen, expected)
