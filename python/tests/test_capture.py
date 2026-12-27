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
        self.assertEqual(p["span_summary"]["total_calls"], 8)
        self.assertEqual(p["span_summary"]["functions"][0]["recorded_count"], 8)
        series = next(s for s in p["series"] if s["name"] == "step")
        self.assertEqual(series["points"][-1][1], 7)
        self.assertLessEqual(len(series["points"]), 5)

    def test_sample_spans_keep_all_calls_when_timeline_is_compacted(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import profile, span\n"
            "@profile\ndef work():\n    pass\n"
            "for _ in range(100): work()\n"
            "unfinished = span('unfinished')\nunfinished.__enter__()\n",
            mode="sample", interval_ms=60000, max_events=2)
        self.assertEqual(result.returncode, 0, result.stderr)
        p = run["profile"]
        self.assertEqual(p["sample_summary"], {"total_frames": 0, "functions": []})
        self.assertNotIn("summary", p)
        self.assertEqual(len(p["events"]), 2)
        summary = p["span_summary"]
        self.assertEqual(summary["total_calls"], 101)
        self.assertEqual(summary["incomplete_calls"], 1)
        self.assertEqual(summary["threads"], 1)
        self.assertEqual(summary["lost_transitions"], 0)
        work, = summary["functions"]
        self.assertEqual((work["name"], work["file"], work["line"], work["recorded_count"]), ("work", "main.py", 2, 100))
        self.assertGreater(work["inclusive_ns"], 0)
        self.assertEqual(work["self_ns"], work["inclusive_ns"])
        self.assertGreater(p["dropped"], 0)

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

    def test_profile_accepts_bound_methods(self):
        for mode in ("spans", "trace"):
            with self.subTest(mode=mode):
                result, run, _ = self.run_script(
                    "from baseline_profiler import profile\n"
                    "class Service:\n    def method(self, x):\n        return x * 2\n"
                    "assert profile(Service().method)(3) == 6\n", mode=mode)
                self.assertEqual(result.returncode, 0, result.stderr)
                calls = [e for e in run["profile"]["events"]
                         if e["name"] in ("method", "Service.method")]
                self.assertEqual(len(calls), 1)
                self.assertEqual((calls[0]["definition_file"], calls[0]["definition_line"]),
                                 ("main.py", 3))
                self.assertTrue(calls[0]["complete"])

    def test_cached_decorator_preserves_hits_misses_and_source(self):
        for mode in ("spans", "trace"):
            with self.subTest(mode=mode):
                result, run, _ = self.run_script(
                    "from functools import lru_cache\n"
                    "from baseline_profiler import profile\n"
                    "calls = []\n"
                    "def child(x):\n    calls.append(x)\n    return x * 2\n"
                    "@profile\n@lru_cache(maxsize=8)\ndef cached(x):\n    return child(x)\n"
                    "assert [cached(2), cached(2), cached(3)] == [4, 4, 6]\n"
                    "assert calls == [2, 3]\n", mode=mode)
                self.assertEqual(result.returncode, 0, result.stderr)
                events = run["profile"]["events"]
                cached = [e for e in events if e["name"] == "cached"]
                self.assertEqual(len(cached), 3)
                self.assertTrue(all(e["complete"] for e in cached))
                self.assertTrue(all((e["definition_file"], e["definition_line"]) ==
                                    ("main.py", 7) for e in cached))
                row = next(f for f in run["profile"]["summary"]["functions"]
                           if f["name"] == "cached")
                self.assertEqual(row["recorded_count"], 3)
                if mode == "trace":
                    children = [e for e in events if e["name"] == "child"]
                    self.assertEqual(len(children), 2)
                    self.assertTrue(all(e["parent"] in {c["id"] for c in cached}
                                        for e in children))
                self.assertIn("def cached(x)", run["profile"]["sources"]["main.py"])

    def test_recursive_cached_decorator_trace(self):
        result, run, _ = self.run_script(
            "from functools import lru_cache\nfrom baseline_profiler import profile\n"
            "@profile\n@lru_cache(maxsize=16)\ndef fib(n):\n"
            "    return n if n < 2 else fib(n - 1) + fib(n - 2)\n"
            "assert fib(5) == 5\nassert fib(5) == 5\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        events = [e for e in run["profile"]["events"] if e["name"] == "fib"]
        self.assertEqual(len(events), 10)
        self.assertTrue(all(e["complete"] for e in events))
        self.assertEqual(run["profile"]["summary"]["incomplete_calls"], 0)

    def test_cached_decorator_exception_keeps_trace_nesting(self):
        result, run, _ = self.run_script(
            "from functools import lru_cache\nfrom baseline_profiler import profile\n"
            "@profile\n@lru_cache(maxsize=8)\ndef cached(x):\n"
            "    if x == 0: raise ValueError('original failure')\n"
            "    return x\n"
            "try:\n    cached(0)\nexcept ValueError as error:\n"
            "    assert str(error) == 'original failure'\n"
            "assert cached(1) == 1\nassert cached(1) == 1\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        cached = [e for e in run["profile"]["events"] if e["name"] == "cached"]
        self.assertEqual(len(cached), 3)
        self.assertTrue(all(e["complete"] for e in cached))
        self.assertEqual(len({e["parent"] for e in cached}), 1)
        self.assertEqual(run["profile"]["summary"]["incomplete_calls"], 0)

    def test_lazy_start_is_shared_by_concurrent_first_calls(self):
        with tempfile.TemporaryDirectory() as temporary:
            script = Path(temporary) / "main.py"
            script.write_text(
                "import threading, time\nimport baseline_profiler as bp\n"
                "start = bp.Recorder.start\n"
                "def slow_start(self):\n    time.sleep(.03)\n    start(self)\n"
                "bp.Recorder.start = slow_start\n"
                "barrier = threading.Barrier(12)\n"
                "@bp.profile\ndef work():\n    time.sleep(.001)\n"
                "def target():\n    barrier.wait()\n    work()\n"
                "threads = [threading.Thread(target=target) for _ in range(12)]\n"
                "for thread in threads: thread.start()\n"
                "for thread in threads: thread.join()\n"
                "bp.finish()\n", encoding="utf-8")
            result = subprocess.run([sys.executable, "-B", str(script)], cwd=temporary,
                                    env=dict(os.environ, PYTHONPATH=PACKAGE),
                                    capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stderr, "")
            run = json.loads((Path(temporary) / "prof-run.json").read_text())
            summary = run["profile"]["summary"]
            self.assertEqual(summary["total_calls"], 12)
            self.assertEqual(summary["incomplete_calls"], 0)
            self.assertEqual(summary["functions"][0]["recorded_count"], 12)

    def test_filename_cache_eviction_with_concurrent_lookups(self):
        from baseline_profiler import Recorder
        import threading

        with tempfile.TemporaryDirectory() as temporary:
            recorder = Recorder(root=temporary)
            filename = str(Path(temporary) / "observed.py")
            self.assertEqual(recorder.path(filename), "observed.py")
            from concurrent.futures import ThreadPoolExecutor
            barrier = threading.Barrier(5, timeout=10)
            fill = {f"excluded-{i}": None for i in range(8191)}

            def lookups():
                for _ in range(10):
                    barrier.wait()
                    for _ in range(1000):
                        self.assertEqual(recorder.path(filename), "observed.py")
                    barrier.wait()

            with ThreadPoolExecutor(max_workers=4) as pool:
                workers = [pool.submit(lookups) for _ in range(4)]
                for i in range(10):
                    # Synchronize each eviction with readers without relying on
                    # the cost of resolving thousands of directory entries.
                    recorder.path_cache.clear()
                    recorder.path_cache.update(fill)
                    self.assertEqual(recorder.path(filename), "observed.py")
                    self.assertEqual(len(recorder.path_cache), 8192)
                    barrier.wait()
                    recorder.path(str(Path(temporary).parent / f"miss-{i}.py"))
                    barrier.wait()
                    self.assertLessEqual(len(recorder.path_cache), 8192)
                for worker in workers:
                    worker.result()

    def test_new_module_survives_full_filename_cache(self):
        result, run, _ = self.run_script(
            "import baseline_profiler as bp\n"
            "recorder = bp._active\n"
            "for i in range(8200):\n"
            "    exec(compile('pass', '<generated-%d>' % i, 'exec'))\n"
            "assert len(recorder.path_cache) <= 8192\n"
            "for i in range(8192 - len(recorder.path_cache)):\n"
            "    recorder.path_cache['excluded-%d' % i] = None\n"
            "assert len(recorder.path_cache) == 8192\n"
            "from helper import child\nassert child() == 435\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        child = next(e for e in run["profile"]["events"] if e["name"] == "child")
        self.assertEqual(child["definition_file"], "helper.py")
        self.assertIn("helper.py", run["profile"]["sources"])
        row = next(f for f in run["profile"]["summary"]["functions"]
                   if f["name"] == "child")
        self.assertEqual(row["recorded_count"], 1)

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
