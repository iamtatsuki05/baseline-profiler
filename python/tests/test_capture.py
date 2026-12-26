import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

PACKAGE = str(Path(__file__).resolve().parents[1])


class CaptureTest(unittest.TestCase):
    def run_script(self, text, mode="trace", **options):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        script = root / "main.py"
        script.write_text(text, encoding="utf-8")
        (root / "helper.py").write_text("def child():\n    return sum(range(30))\n", encoding="utf-8")
        output = root / "run.json"
        env = dict(os.environ, PYTHONPATH=PACKAGE)
        env["BASELINE_PROFILER_CONFIG"] = json.dumps(dict(output=str(output), root=str(root), mode=mode, **options))
        result = subprocess.run([sys.executable, "-c", "from baseline_profiler._runner import main; main()", "main.py", "--flag", "a b"], cwd=root, env=env, capture_output=True, text=True)
        return result, json.loads(output.read_text()), root

    def test_sample_with_explicit_spans_has_unique_ids_and_nonnegative_omissions(self):
        result, run, _ = self.run_script(
            "import time\nfrom baseline_profiler import profile, metric\n"
            "@profile\ndef work():\n    time.sleep(.02)\n"
            "for i in range(8):\n    work()\n    metric('step', i)\n",
            mode="sample", interval_ms=1, max_events=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        p = run["profile"]
        ids = [e["id"] for e in p["events"]]
        self.assertEqual(len(ids), len(set(ids)))
        self.assertGreaterEqual(p["dropped"], 0)
        self.assertTrue(all(e["parent"] is None or e["parent"] in ids for e in p["events"]))
        self.assertTrue(all(e["start_ns"] <= p["duration_ns"] for e in p["events"]))
        self.assertGreater(p["sample_summary"]["total_frames"], 5)
        series = next(s for s in p["series"] if s["name"] == "step")
        self.assertEqual(series["points"][-1][1], 7)
        self.assertLessEqual(len(series["points"]), 5)

    def test_crossing_spans_never_inflate_parent_self_time(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import span\n"
            "with span('parent'):\n"
            "    a, b = span('crossing'), span('child')\n"
            "    a.__enter__()\n    b.__enter__()\n"
            "    a.__exit__(None, None, None)\n    b.__exit__(None, None, None)\n"
            "with span('later'):\n    pass\n", mode="spans")
        self.assertEqual(result.returncode, 0, result.stderr)
        summary = run["profile"]["summary"]
        self.assertEqual(summary["incomplete_calls"], 3)
        self.assertEqual([f["name"] for f in summary["functions"]], ["later"])

    def test_dependency_trace_with_explicit_regions(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import span\ndef leaf():\n    return 1\n"
            "for i in range(40):\n    with span('outer'):\n        leaf()\n",
            include_dependencies=True, max_events=20)
        self.assertEqual(result.returncode, 0, result.stderr)
        summary = run["profile"]["summary"]
        self.assertEqual(summary["incomplete_calls"], 0)
        by_name = {row["name"]: row for row in summary["functions"]}
        for name in ("leaf", "outer"):
            self.assertEqual(by_name[name]["recorded_count"], 40)
            self.assertEqual(by_name[name]["file"], "main.py")

    def test_trace_call_tree_and_sources(self):
        result, run, _ = self.run_script("from helper import child\ndef parent():\n    return child()\nprint(parent())\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, "435\n")
        events = run["profile"]["events"]
        parent = next(e for e in events if e["name"] == "parent")
        child = next(e for e in events if e["name"] == "child")
        self.assertEqual(child["parent"], parent["id"])
        self.assertEqual((child["file"], child["line"]), ("main.py", 3))
        self.assertEqual(child["definition_file"], "helper.py")
        self.assertGreater(parent["duration_ns"], child["duration_ns"])
        self.assertIn("helper.py", run["profile"]["sources"])
        self.assertTrue(all(e["complete"] for e in events))

    def test_args_cwd_exception_exit(self):
        result, run, root = self.run_script("import sys, os\nprint(repr(sys.argv))\nprint(os.path.basename(os.getcwd()))\nsys.exit(7)\n")
        self.assertEqual(result.returncode, 7)
        self.assertIn("['main.py', '--flag', 'a b']", result.stdout)
        self.assertIn(root.name, result.stdout)
        self.assertEqual(run["status"], "failed")
        result, run, _ = self.run_script("raise ValueError('sentinel')\n")
        self.assertEqual(result.returncode, 1)
        self.assertIn("ValueError: sentinel", result.stderr)
        self.assertEqual(run["status"], "failed")

    def test_sampling_has_observations_not_invented_durations(self):
        result, run, _ = self.run_script("import time\ndef work():\n    time.sleep(.08)\nwork()\n", mode="sample", interval_ms=2)
        self.assertEqual(result.returncode, 0, result.stderr)
        profile = run["profile"]
        self.assertGreater(profile["sampling"]["observations"], 0)
        self.assertTrue(profile["sampling"]["gil_limited"])
        self.assertTrue(any(e["name"] == "work" for e in profile["events"]))
        self.assertTrue(all(e["duration_ns"] == 0 for e in profile["events"]))

    def test_spans_metrics_and_decorator(self):
        result, run, _ = self.run_script("from baseline_profiler import profile, span, metric\n@profile\ndef outer():\n    with span('inner'):\n        metric('count', 3, unit='items')\nouter()\n", mode="spans")
        self.assertEqual(result.returncode, 0, result.stderr)
        outer, inner = run["profile"]["events"]
        self.assertEqual(inner["parent"], outer["id"])
        self.assertEqual(inner["file"], "main.py")
        self.assertEqual(inner["line"], 4)
        self.assertEqual(run["metrics"]["count"], 3)
        self.assertEqual(run["profile"]["series"][0]["unit"], "items")

    def test_tracing_a_decorated_call_records_it_once(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import profile, span\n"
            "@profile\ndef outer():\n    with span('inner'):\n        return 42\nouter()\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        events = run["profile"]["events"]
        calls = [event for event in events if event["name"] == "outer"]
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0]["kind"], "trace")
        self.assertEqual(next(e for e in events if e["name"] == "inner")["parent"], calls[0]["id"])

    def test_explicit_arguments_only(self):
        result, run, _ = self.run_script("""
from baseline_profiler import argument
argument('workers', 4)
argument('cache', True)
argument('codec', 'utf-8')
for name, value in [('workers', 5), ('x', []), ('x', float('nan')), ('x', 2**53),
                    ('x', '雪' * 342), ('x', chr(127)), ('constructor', 'x')]:
    try:
        argument(name, value)
    except ValueError:
        continue
    raise AssertionError(name)
""")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(run["args"], {"workers": 4, "cache": True, "codec": "utf-8"})

    def test_long_sample_counts_observations_beyond_detail_budget(self):
        result, run, _ = self.run_script("import time\ndef final(): time.sleep(0.04)\ntime.sleep(0.04)\nfinal()\n", mode="sample", interval_ms=1, max_events=3)
        self.assertEqual(result.returncode, 0, result.stderr)
        p = run["profile"]
        summary = p["sample_summary"]
        self.assertGreater(summary["total_frames"], len(p["events"]))
        self.assertEqual(sum(f["recorded_count"] for f in summary["functions"]), summary["total_frames"])
        self.assertTrue(any(f["name"] == "final" for f in summary["functions"]))
        self.assertLessEqual(len(p["events"]), 3)
        self.assertTrue(all(e["duration_ns"] == 0 for e in p["events"]))

    def test_long_trace_counts_final_calls_after_detail_compaction(self):
        result, run, _ = self.run_script("def f(): pass\ndef final(): pass\nfor _ in range(50000): f()\nfinal()\n", max_events=8)
        self.assertEqual(result.returncode, 0, result.stderr)
        profile = run["profile"]
        summary = profile["summary"]
        rows = {row["name"]: row for row in summary["functions"]}
        self.assertEqual(rows["f"]["recorded_count"], 50000)
        self.assertEqual(rows["final"]["recorded_count"], 1)
        self.assertEqual(summary["incomplete_calls"], 0)
        self.assertEqual(summary["lost_transitions"], 0)
        self.assertLessEqual(len(profile["events"]), 8)
        self.assertTrue(any(e["name"] == "final" for e in profile["events"]))
        self.assertEqual(sum(f["recorded_count"] for f in summary["functions"]), summary["total_calls"])
        self.assertTrue(all(f["self_ns"] <= f["inclusive_ns"] for f in summary["functions"]))

    def test_no_sources_bounded_events(self):
        result, run, _ = self.run_script("def f(): pass\nfor _ in range(1000): f()\n", max_events=5, no_source=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertLessEqual(len(run["profile"]["events"]), 5)
        self.assertGreater(run["profile"]["dropped"], 0)
        self.assertEqual(run["profile"]["sources"], {})
        self.assertTrue(all(e["parent"] is None or e["parent"] < e["id"] for e in run["profile"]["events"]))

    def test_threads_have_unique_ids(self):
        result, run, _ = self.run_script("import threading\ndef f():\n    for _ in range(50): g()\ndef g(): pass\nthreads = [threading.Thread(target=f) for _ in range(4)]\nfor t in threads: t.start()\nfor t in threads: t.join()\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        events = run["profile"]["events"]
        self.assertEqual(len(events), len({e["id"] for e in events}))
        by_id = {e["id"]: e for e in events}
        for event in events:
            if event["parent"] is not None:
                self.assertEqual(event["thread"], by_id[event["parent"]]["thread"])

    def test_non_daemon_thread_finishes_before_flush(self):
        result, run, _ = self.run_script("import threading, time\nfrom baseline_profiler import metric\ndef worker():\n    time.sleep(.04)\n    metric('thread_result', 9)\nthreading.Thread(target=worker).start()\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(run["metrics"]["thread_result"], 9)
        event = next(e for e in run["profile"]["events"] if e["name"] == "worker")
        self.assertTrue(event["complete"])
        self.assertGreaterEqual(run["profile"]["duration_ns"], event["start_ns"] + event["duration_ns"])

    def test_async_decorator_rejected(self):
        result, run, _ = self.run_script("from baseline_profiler import profile\n@profile\nasync def f(): pass\n", mode="spans")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("synchronous non-generator", result.stderr)

    def test_nonfinite_metric_rejected(self):
        result, run, _ = self.run_script("from baseline_profiler import metric\nmetric('loss', float('nan'))\n", mode="spans")
        self.assertEqual(result.returncode, 1)
        self.assertNotIn("loss", run["metrics"])


if __name__ == "__main__":
    unittest.main()
