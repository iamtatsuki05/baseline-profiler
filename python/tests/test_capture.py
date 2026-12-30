import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PACKAGE = str(Path(__file__).resolve().parents[1])


class CaptureTest(unittest.TestCase):
    def run_script(self, text, mode="trace", **options):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        script = root / "main.py"
        script.write_text(text, encoding="utf-8")
        (root / "helper.py").write_text(
            "def child():\n    return sum(range(30))\n", encoding="utf-8"
        )
        output = root / "run.json"
        env = dict(os.environ, PYTHONPATH=PACKAGE)
        env["BASELINE_PROFILER_CONFIG"] = json.dumps(
            dict(output=str(output), root=str(root), mode=mode, **options)
        )
        result = subprocess.run(
            [
                sys.executable,
                "-c",
                "from baseline_profiler._runner import main; main()",
                "main.py",
                "--flag",
                "a b",
            ],
            cwd=root,
            env=env,
            capture_output=True,
            text=True,
        )
        return result, json.loads(output.read_text(encoding="utf-8")), root

    def test_source_labels_respect_resolved_directory_boundaries(self):
        from baseline_profiler import Recorder

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "app"
            root.mkdir()
            rec = Recorder(root=root)
            self.assertEqual(rec.path(str(root)), ".")
            self.assertEqual(rec.path(str(root / "lib" / "入力.py")), "lib/入力.py")
            self.assertIsNone(rec.path(str(root.parent / "app2" / "private.py")))
            self.assertIsNone(rec.path(str(root / ".." / "private.py")))
            if os.name == "posix":
                (root / "alias").symlink_to(root.parent, target_is_directory=True)
                self.assertIsNone(rec.path(str(root / "alias" / "private.py")))

    def test_native_tracing_requires_compatible_python_and_executable_temp_storage(self):
        from types import SimpleNamespace
        from unittest.mock import patch

        import baseline_profiler as bp

        runtime = SimpleNamespace(
            implementation=SimpleNamespace(name="cpython"),
            version_info=(3, 12),
            maxsize=2**63 - 1,
            abiflags="",
            platform="linux",
        )
        machine = SimpleNamespace(
            uname=lambda: SimpleNamespace(machine="aarch64"),
            statvfs=lambda _: SimpleNamespace(f_flag=machine.flags),
            flags=0,
            ST_NOEXEC=8,
        )
        with patch.object(bp, "sys", runtime), patch.object(bp, "os", machine):
            self.assertTrue(bp._supports_native_trace("aarch64"))
            self.assertFalse(bp._supports_native_trace("x86_64"))
            self.assertFalse(bp._supports_native_trace(None))
            with patch.object(runtime, "abiflags", "t"):
                self.assertFalse(bp._supports_native_trace("aarch64"))
            with patch.object(runtime, "getobjects", create=True):
                self.assertFalse(bp._supports_native_trace("aarch64"))
            machine.flags = machine.ST_NOEXEC
            with patch.object(runtime, "stderr", create=True) as warning:
                self.assertFalse(bp._supports_native_trace("aarch64"))
                self.assertIn("noexec", str(warning.write.call_args_list))

    def test_large_recording_preserves_compact_utf8_json(self):
        for size in (0, 63, 64, 65, 256):
            with self.subTest(size=size):
                result, record, root = self.run_script(
                    "from baseline_profiler import argument, span\n"
                    "argument('events', '[]')\n"
                    "argument('profile', '値')\n"
                    "argument('functions', '[]')\n"
                    "argument('summary', '値')\n"
                    f"for i in range({size}):\n"
                    "    with span(f'処理 {i}'): pass\n",
                    mode="spans",
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                profile = record["profile"]
                names = [f"処理 {i}" for i in range(size)]
                self.assertEqual([e["name"] for e in profile["events"]], names)
                self.assertEqual([f["name"] for f in profile["summary"]["functions"]], names)
                expected = json.dumps(
                    record, ensure_ascii=False, allow_nan=False, separators=(",", ":")
                )
                self.assertEqual((root / "run.json").read_bytes(), expected.encode("utf-8"))

    def test_missing_line_labels_are_bounded_and_cannot_alias_a_source_path(self):
        from baseline_profiler import _source_location

        labels = set()
        for name in ("a.py", "あ" * 1364 + "a", "あ" * 1364 + "b"):
            label = _source_location({"line": 0, "file": name})["file"]
            self.assertIn("//", label)
            self.assertLessEqual(len(label.encode()), 4096)
            labels.add(label)
        self.assertEqual(len(labels), 3)

    def test_missing_lines_keep_functions_distinct_and_valid_locations_intact(self):
        from types import SimpleNamespace
        from unittest.mock import patch

        import baseline_profiler as bp

        for mode in ("spans", "sample"):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                rec = bp.Recorder(root=root, mode=mode, output=root / "out.json", no_source=True)
                caller = SimpleNamespace(
                    f_code=SimpleNamespace(co_filename=str(root / "app.py")), f_lineno=7
                )
                frames = {}
                expected = set()
                for file in ("a.py", "b.py"):
                    for line in (-1, 0, 5):
                        code = SimpleNamespace(
                            co_name="work", co_filename=str(root / file), co_firstlineno=line
                        )
                        rec.end(rec.begin("work", caller, code))
                        frames[-1 - len(frames)] = SimpleNamespace(
                            f_code=code, f_lineno=None, f_back=None
                        )
                        expected.add(
                            (file, line) if line > 0 else (f"<unavailable:{line}>//{file}", 1)
                        )
                if mode == "sample":
                    with (
                        patch.object(sys, "_current_frames", return_value=frames),
                        patch.object(rec.stop, "wait", side_effect=[False, True]),
                    ):
                        rec.sample()
                capture = rec.close()["profile"]
                summaries = ("span_summary", "sample_summary") if mode == "sample" else ("summary",)
                for key in summaries:
                    self.assertCountEqual(
                        [(f["file"], f["line"]) for f in capture[key]["functions"]], expected
                    )
                for event in capture["events"]:
                    self.assertIn((event["definition_file"], event["definition_line"]), expected)
                    if event["kind"] == "sample":
                        self.assertTrue(event["file"].startswith("<unavailable:None>//"))
                        self.assertEqual(event["line"], 1)
                    else:
                        self.assertEqual((event["file"], event["line"]), ("app.py", 7))

    def test_explicit_finish_does_not_start_a_second_recording(self):
        result, first, root = self.run_script(
            "from baseline_profiler import profile, span, metric, argument, finish, configure\n"
            "@profile\ndef run():\n"
            "    with span('job'):\n        return 3\n"
            "assert run() == 3\n"
            "finish()\n"
            "assert run() == 3\n"
            "metric('after', 1)\n"
            "argument('after', 2)\n"
            "assert finish() is None\n"
            "configure(output='second.json')\n"
            "assert run() == 3\n"
            "assert finish()['profile']['summary']['total_calls'] == 2\n",
            mode="spans",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(first["profile"]["summary"]["total_calls"], 2)
        self.assertFalse((root / "prof-run.json").exists())

    def test_trace_finish_on_another_thread_allows_restart(self):
        result, run, _ = self.run_script(
            "import sys, threading\nimport baseline_profiler as bp\n"
            "results = []\n"
            "t = threading.Thread(target=lambda: results.append(bp.finish()))\n"
            "t.start()\nt.join()\n"
            "assert results[0] is not None\n"
            "assert sys.getprofile() is None\n"
            "assert bp.finish() is None\n"
            "bp.configure(mode='trace', output='second.json', no_source=True)\n"
            "assert bp.finish() is not None\n"
            "assert sys.getprofile() is None\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(run["status"], "completed")

    def test_trace_worker_detaches_after_capture_ends(self):
        result, _, _ = self.run_script(
            "import sys, threading\nimport baseline_profiler as bp\n"
            "ready, resume = threading.Event(), threading.Event()\n"
            "hooks = []\n"
            "def worker():\n"
            "    ready.set()\n    resume.wait()\n    hooks.append(sys.getprofile())\n"
            "t = threading.Thread(target=worker)\nt.start()\nready.wait()\n"
            "bp.finish()\n"
            "second = bp.configure(mode='trace', output='second.json', no_source=True)\n"
            "resume.set()\nt.join()\n"
            "assert hooks == [None], hooks\n"
            "assert sys.getprofile() == second.trace\n"
            "bp.finish()\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_trace_finish_preserves_replacement_hooks(self):
        result, _, _ = self.run_script(
            "import sys, threading\nimport baseline_profiler as bp\n"
            "def foreign(frame, event, arg):\n    pass\n"
            "sys.setprofile(foreign)\nthreading.setprofile(foreign)\n"
            "bp.finish()\n"
            "assert sys.getprofile() is foreign\n"
            "hooks = []\n"
            "t = threading.Thread(target=lambda: hooks.append(sys.getprofile()))\n"
            "t.start()\nt.join()\nassert hooks == [foreign]\n"
            "sys.setprofile(None)\nthreading.setprofile(None)\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_trace_rejects_existing_future_thread_hook(self):
        result, _, _ = self.run_script(
            "import sys, threading\nimport baseline_profiler as bp\n"
            "bp.finish()\n"
            "def foreign(frame, event, arg):\n    pass\n"
            "threading.setprofile(foreign)\n"
            "try:\n"
            "    bp.configure(mode='trace', output='second.json', no_source=True)\n"
            "except RuntimeError as error:\n"
            "    assert str(error) == 'an existing Python profile hook is active'\n"
            "else:\n    raise AssertionError('accepted a foreign hook')\n"
            "assert sys.getprofile() is None\n"
            "hooks = []\n"
            "t = threading.Thread(target=lambda: hooks.append(sys.getprofile()))\n"
            "t.start()\nt.join()\nassert hooks == [foreign]\n"
            "threading.setprofile(None)\n",
            mode="spans",
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_short_lived_threads_do_not_share_unfinished_parents(self):
        result, run, _ = self.run_script(
            "import threading\nfrom baseline_profiler import span\n"
            "def worker():\n    span('unfinished').__enter__()\n"
            "    with span('child'): pass\n"
            "for _ in range(32):\n"
            "    thread = threading.Thread(target=worker)\n"
            "    thread.start()\n    thread.join()\n",
            mode="spans",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        events = run["profile"]["events"]
        parents = [event for event in events if event["name"] == "unfinished"]
        self.assertEqual(len(parents), 32)
        self.assertEqual(len({event["thread"] for event in parents}), 32)
        self.assertTrue(all(event["parent"] is None for event in parents))
        self.assertEqual(run["profile"]["summary"]["threads"], 32)
        for parent, child in zip(events[::2], events[1::2]):
            self.assertEqual(child["parent"], parent["id"])
            self.assertEqual(child["thread"], parent["thread"])

    def test_finished_threads_release_their_stacks_but_still_count(self):
        result, run, _ = self.run_script(
            "import gc, threading, tracemalloc\n"
            "import baseline_profiler as bp\n"
            "def work():\n    with bp.span('job'): pass\n"
            "tracemalloc.start()\n"
            "for _ in range(512):\n"
            "    t = threading.Thread(target=work)\n"
            "    t.start()\n    t.join()\n"
            "del t\ngc.collect()\n"
            "stats = tracemalloc.take_snapshot().statistics('filename')\n"
            "print(sum(s.count for s in stats if s.traceback[0].filename == bp.__file__))\n",
            mode="spans",
            max_events=1,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        retained_blocks = int(result.stdout)
        self.assertGreater(retained_blocks, 0)
        self.assertLess(retained_blocks, 512)
        summary = run["profile"]["summary"]
        self.assertEqual(summary["threads"], 512)
        self.assertEqual(summary["total_calls"], 512)
        self.assertEqual(summary["incomplete_calls"], 0)

    def test_span_can_finish_after_its_thread_exits(self):
        result, run, _ = self.run_script(
            "import threading\nfrom baseline_profiler import span\n"
            "outer, inner = span('outer'), span('inner')\n"
            "def start():\n    outer.__enter__()\n    inner.__enter__()\n"
            "worker = threading.Thread(target=start)\n"
            "worker.start()\nworker.join()\n"
            "inner.__exit__(None, None, None)\nouter.__exit__(None, None, None)\n",
            mode="spans",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        outer, inner = run["profile"]["events"]
        self.assertTrue(outer["complete"] and inner["complete"])
        self.assertEqual(inner["parent"], outer["id"])
        self.assertEqual(run["profile"]["summary"]["threads"], 1)

    def test_sample_lanes_match_spans_before_and_after_first_entry(self):
        result, run, _ = self.run_script(
            "import threading, time\nimport baseline_profiler as bp\n"
            "def worker(index):\n"
            "    time.sleep(.015)\n"
            "    with bp.span('worker-' + str(index)): time.sleep(.015)\n"
            "for index in range(12):\n"
            "    thread = threading.Thread(target=worker, args=(index,))\n"
            "    thread.start()\n    thread.join()\n",
            mode="sample",
            interval_ms=1,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        events = run["profile"]["events"]
        spans = [event for event in events if event["kind"] == "span"]
        self.assertEqual(len({event["thread"] for event in spans}), 12)
        for span in spans:
            samples = [
                event
                for event in events
                if event["kind"] == "sample"
                and event["name"] == "worker"
                and event["thread"] == span["thread"]
            ]
            self.assertTrue(any(event["start_ns"] < span["start_ns"] for event in samples))
            self.assertTrue(any(event["start_ns"] >= span["start_ns"] for event in samples))
        self.assertEqual(
            {event["thread"] for event in events if event["name"] == "worker"},
            {event["thread"] for event in spans},
        )

    def test_trace_and_explicit_spans_share_each_thread_lifetime(self):
        result, run, _ = self.run_script(
            "import threading\nfrom baseline_profiler import span\n"
            "def worker():\n    with span('inner'): pass\n"
            "for _ in range(16):\n"
            "    thread = threading.Thread(target=worker)\n"
            "    thread.start()\n    thread.join()\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        events = run["profile"]["events"]
        workers = [event for event in events if event["name"] == "worker"]
        self.assertEqual(len({event["thread"] for event in workers}), 16)
        children = {event["parent"]: event for event in events if event["name"] == "inner"}
        for worker in workers:
            self.assertIsNone(worker["parent"])
            self.assertEqual(children[worker["id"]]["thread"], worker["thread"])

    def test_native_threads_do_not_reuse_dummy_thread_lanes(self):
        result, run, _ = self.run_script(
            "import _thread, threading, time\nfrom baseline_profiler import span\n"
            "def worker(done):\n"
            "    threading.current_thread()\n"
            "    span('unfinished').__enter__()\n"
            "    with span('child'): time.sleep(.005)\n"
            "    done.set()\n"
            "for _ in range(16):\n"
            "    done = threading.Event()\n"
            "    _thread.start_new_thread(worker, (done,))\n"
            "    assert done.wait(5)\n    time.sleep(.002)\n",
            mode="sample",
            interval_ms=1,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        events = run["profile"]["events"]
        parents = [event for event in events if event["name"] == "unfinished"]
        self.assertEqual(len({event["thread"] for event in parents}), 16)
        self.assertTrue(all(event["parent"] is None for event in parents))
        lanes = {event["thread"] for event in parents}
        samples = [event for event in events if event["name"] == "worker"]
        self.assertTrue(samples)
        self.assertTrue(all(event["thread"] in lanes for event in samples))

    def test_sample_tracking_does_not_retain_finished_threads(self):
        result, _, _ = self.run_script(
            "import gc, threading, time, weakref\nfrom baseline_profiler import span\n"
            "def worker():\n    with span('work'): time.sleep(.01)\n"
            "references = []\n"
            "for _ in range(8):\n"
            "    thread = threading.Thread(target=worker)\n"
            "    references.append(weakref.ref(thread))\n"
            "    thread.start()\n    thread.join()\n"
            "del thread\ngc.collect()\n"
            "assert all(reference() is None for reference in references)\n",
            mode="sample",
            interval_ms=1,
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_unregistered_native_samples_do_not_claim_a_shared_lifetime(self):
        result, run, _ = self.run_script(
            "import _thread, threading, time\n"
            "done = threading.Event()\n"
            "def worker():\n    time.sleep(.04)\n    done.set()\n"
            "_thread.start_new_thread(worker, ())\nassert done.wait(5)\n",
            mode="sample",
            interval_ms=1,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        samples = [event for event in run["profile"]["events"] if event["name"] == "worker"]
        self.assertGreater(len(samples), 1)
        self.assertEqual(len({event["thread"] for event in samples}), len(samples))

    def test_sample_with_explicit_spans_has_unique_ids_and_nonnegative_omissions(self):
        result, run, _ = self.run_script(
            "import time\nfrom baseline_profiler import profile, metric\n"
            "@profile\ndef work():\n    time.sleep(.02)\n"
            "for i in range(8):\n    work()\n    metric('step', i)\n",
            mode="sample",
            interval_ms=1,
            max_events=5,
        )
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
        retained = sum(1 if event["kind"] == "sample" else 2 for event in p["events"])
        self.assertEqual(p["dropped"], p["sample_summary"]["total_frames"] + 16 - retained)
        series = next(s for s in p["series"] if s["name"] == "step")
        self.assertEqual(series["points"][-1][1], 7)
        self.assertLessEqual(len(series["points"]), 5)

    def test_sample_spans_keep_all_calls_when_timeline_is_compacted(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import profile, span\n"
            "@profile\ndef work():\n    pass\n"
            "for _ in range(100): work()\n"
            "unfinished = span('unfinished')\nunfinished.__enter__()\n",
            mode="sample",
            interval_ms=60000,
            max_events=2,
        )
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
        (work,) = summary["functions"]
        self.assertEqual(
            (work["name"], work["file"], work["line"], work["recorded_count"]),
            ("work", "main.py", 2, 100),
        )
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
            "with span('later'):\n    pass\n",
            mode="spans",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        summary = run["profile"]["summary"]
        self.assertEqual(summary["incomplete_calls"], 3)
        self.assertEqual([f["name"] for f in summary["functions"]], ["later"])

    def test_dependency_trace_with_explicit_regions(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import span\ndef leaf():\n    return 1\n"
            "for i in range(40):\n    with span('outer'):\n        leaf()\n",
            include_dependencies=True,
            max_events=20,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        summary = run["profile"]["summary"]
        self.assertEqual(summary["incomplete_calls"], 0)
        by_name = {row["name"]: row for row in summary["functions"]}
        for name in ("leaf", "outer"):
            self.assertEqual(by_name[name]["recorded_count"], 40)
            self.assertEqual(by_name[name]["file"], "main.py")

    def test_trace_call_tree_and_sources(self):
        result, run, _ = self.run_script(
            "from helper import child\ndef parent():\n    return child()\nprint(parent())\n"
        )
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

    def test_invalid_capture_names_are_rejected_before_start(self):
        from unittest.mock import patch

        import baseline_profiler as bp

        invalid = ["", "   ", "\u3000", "a\nb", "b\x7f", "b\x85", "実" * 43, "a" * 129, 123]
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "invalid.json"
            for name in invalid:
                with (
                    self.subTest(name=repr(name)),
                    patch.object(bp, "_active", None),
                    patch.object(bp.Recorder, "start") as start,
                ):
                    with self.assertRaises(ValueError):
                        bp.configure(output=output, name=name)
                    start.assert_not_called()
                    self.assertFalse(output.exists())

    def test_valid_capture_names_are_preserved(self):
        import baseline_profiler as bp

        with tempfile.TemporaryDirectory() as directory:
            for i, name in enumerate([None, "a" * 128, "実" * 42 + "ab", "  valid name  "]):
                recorder = bp.Recorder(output=Path(directory) / (str(i) + ".json"), name=name)
                self.assertEqual(
                    recorder.close("completed")["name"], "Python capture" if name is None else name
                )

    def test_args_cwd_exception_exit(self):
        result, run, root = self.run_script(
            "import sys, os\nprint(repr(sys.argv))\nprint(os.path.basename(os.getcwd()))\nsys.exit(7)\n"
        )
        self.assertEqual(result.returncode, 7)
        self.assertIn("['main.py', '--flag', 'a b']", result.stdout)
        self.assertIn(root.name, result.stdout)
        self.assertEqual(run["status"], "failed")
        result, run, _ = self.run_script("raise ValueError('sentinel')\n")
        self.assertEqual(result.returncode, 1)
        self.assertIn("ValueError: sentinel", result.stderr)
        self.assertEqual(run["status"], "failed")

    def test_sampling_has_observations_not_invented_durations(self):
        result, run, _ = self.run_script(
            "import time\ndef work():\n    time.sleep(.08)\nwork()\n", mode="sample", interval_ms=2
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        profile = run["profile"]
        self.assertGreater(profile["sampling"]["observations"], 0)
        self.assertTrue(profile["sampling"]["gil_limited"])
        self.assertTrue(any(e["name"] == "work" for e in profile["events"]))
        self.assertTrue(all(e["duration_ns"] == 0 for e in profile["events"]))

    def test_spans_metrics_and_decorator(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import profile, span, metric\n@profile\ndef outer():\n    with span('inner'):\n        metric('count', 3, unit='items')\nouter()\n",
            mode="spans",
        )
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
                    "assert profile(Service().method)(3) == 6\n",
                    mode=mode,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                calls = [
                    e for e in run["profile"]["events"] if e["name"] in ("method", "Service.method")
                ]
                self.assertEqual(len(calls), 1)
                self.assertEqual(
                    (calls[0]["definition_file"], calls[0]["definition_line"]), ("main.py", 3)
                )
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
                    "assert calls == [2, 3]\n",
                    mode=mode,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                events = run["profile"]["events"]
                cached = [e for e in events if e["name"] == "cached"]
                self.assertEqual(len(cached), 3)
                self.assertTrue(all(e["complete"] for e in cached))
                self.assertTrue(
                    all(
                        (e["definition_file"], e["definition_line"]) == ("main.py", 7)
                        for e in cached
                    )
                )
                row = next(
                    f for f in run["profile"]["summary"]["functions"] if f["name"] == "cached"
                )
                self.assertEqual(row["recorded_count"], 3)
                if mode == "trace":
                    children = [e for e in events if e["name"] == "child"]
                    self.assertEqual(len(children), 2)
                    self.assertTrue(all(e["parent"] in {c["id"] for c in cached} for e in children))
                self.assertIn("def cached(x)", run["profile"]["sources"]["main.py"])

    def test_recursive_cached_decorator_trace(self):
        result, run, _ = self.run_script(
            "from functools import lru_cache\nfrom baseline_profiler import profile\n"
            "@profile\n@lru_cache(maxsize=16)\ndef fib(n):\n"
            "    return n if n < 2 else fib(n - 1) + fib(n - 2)\n"
            "assert fib(5) == 5\nassert fib(5) == 5\n"
        )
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
            "assert cached(1) == 1\nassert cached(1) == 1\n"
        )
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
                "bp.finish()\n",
                encoding="utf-8",
            )
            result = subprocess.run(
                [sys.executable, "-B", str(script)],
                cwd=temporary,
                env=dict(os.environ, PYTHONPATH=PACKAGE),
                capture_output=True,
                text=True,
                timeout=10,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stderr, "")
            run = json.loads((Path(temporary) / "prof-run.json").read_text())
            summary = run["profile"]["summary"]
            self.assertEqual(summary["total_calls"], 12)
            self.assertEqual(summary["incomplete_calls"], 0)
            self.assertEqual(summary["functions"][0]["recorded_count"], 12)

    def test_filename_cache_eviction_with_concurrent_lookups(self):
        import threading

        from baseline_profiler import Recorder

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
            "from helper import child\nassert child() == 435\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        child = next(e for e in run["profile"]["events"] if e["name"] == "child")
        self.assertEqual(child["definition_file"], "helper.py")
        self.assertIn("helper.py", run["profile"]["sources"])
        row = next(f for f in run["profile"]["summary"]["functions"] if f["name"] == "child")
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
        result, run, _ = self.run_script(
            "import time\ndef final(): time.sleep(0.04)\ntime.sleep(0.04)\nfinal()\n",
            mode="sample",
            interval_ms=1,
            max_events=3,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        p = run["profile"]
        summary = p["sample_summary"]
        self.assertGreater(summary["total_frames"], len(p["events"]))
        self.assertEqual(
            sum(f["recorded_count"] for f in summary["functions"]), summary["total_frames"]
        )
        self.assertTrue(any(f["name"] == "final" for f in summary["functions"]))
        self.assertLessEqual(len(p["events"]), 3)
        self.assertTrue(all(e["duration_ns"] == 0 for e in p["events"]))

    def test_trace_reuses_the_definition_but_records_each_call_site(self):
        result, run, _ = self.run_script(
            "import baseline_profiler as bp\n"
            "def work(): pass\n"
            "work()\n"
            "bp._active.path_cache.clear()\n"
            "work()\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        profile = run["profile"]
        calls = [e for e in profile["events"] if e["name"] == "work"]
        self.assertEqual([(e["file"], e["line"]) for e in calls], [("main.py", 3), ("main.py", 5)])
        functions = [f for f in profile["summary"]["functions"] if f["name"] == "work"]
        self.assertEqual(
            [(f["file"], f["line"], f["recorded_count"]) for f in functions], [("main.py", 2, 2)]
        )

    def test_trace_keeps_exact_child_time_across_excluded_frames_and_compaction(self):
        result, run, _ = self.run_script(
            "from itertools import count\n"
            "from baseline_profiler import _active\n"
            "def leaf(): pass\n"
            "exec(compile('def bridge(): leaf()', '<outside>', 'exec'))\n"
            "def outer():\n"
            "    for _ in range(7): bridge()\n"
            "_active.clock = count(_active.clock(), 11).__next__\n"
            "outer()\n",
            max_events=3,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        profile = run["profile"]
        self.assertEqual([e["id"] for e in profile["events"]], [0, 4, 8])
        self.assertEqual(profile["events"][-1]["line"], 6)
        self.assertEqual(profile["events"][-1]["definition_line"], 3)
        summary = profile["summary"]
        self.assertEqual(summary["total_calls"], 9)
        self.assertEqual(summary["incomplete_calls"], 0)
        times = {
            f["name"]: (f["recorded_count"], f["inclusive_ns"], f["self_ns"])
            for f in summary["functions"]
        }
        self.assertEqual(times["leaf"], (7, 77, 77))
        self.assertEqual(times["outer"], (1, 165, 88))

    def test_long_trace_counts_final_calls_after_detail_compaction(self):
        result, run, _ = self.run_script(
            "def f(): pass\ndef final(): pass\nfor _ in range(50000): f()\nfinal()\n", max_events=8
        )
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
        self.assertEqual(
            sum(f["recorded_count"] for f in summary["functions"]), summary["total_calls"]
        )
        self.assertTrue(all(f["self_ns"] <= f["inclusive_ns"] for f in summary["functions"]))

    def test_no_sources_bounded_events(self):
        result, run, _ = self.run_script(
            "def f(): pass\nfor _ in range(1000): f()\n", max_events=5, no_source=True
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertLessEqual(len(run["profile"]["events"]), 5)
        self.assertGreater(run["profile"]["dropped"], 0)
        self.assertEqual(run["profile"]["sources"], {})
        self.assertTrue(
            all(e["parent"] is None or e["parent"] < e["id"] for e in run["profile"]["events"])
        )

    def test_threads_have_unique_ids(self):
        result, run, _ = self.run_script(
            "import threading\ndef f():\n    for _ in range(50): g()\ndef g(): pass\nthreads = [threading.Thread(target=f) for _ in range(4)]\nfor t in threads: t.start()\nfor t in threads: t.join()\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        events = run["profile"]["events"]
        self.assertEqual(len(events), len({e["id"] for e in events}))
        by_id = {e["id"]: e for e in events}
        for event in events:
            if event["parent"] is not None:
                self.assertEqual(event["thread"], by_id[event["parent"]]["thread"])

    def test_non_daemon_thread_finishes_before_flush(self):
        result, run, _ = self.run_script(
            "import threading, time\nfrom baseline_profiler import metric\ndef worker():\n    time.sleep(.04)\n    metric('thread_result', 9)\nthreading.Thread(target=worker).start()\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(run["metrics"]["thread_result"], 9)
        event = next(e for e in run["profile"]["events"] if e["name"] == "worker")
        self.assertTrue(event["complete"])
        self.assertGreaterEqual(
            run["profile"]["duration_ns"], event["start_ns"] + event["duration_ns"]
        )

    def test_async_decorator_rejected(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import profile\n@profile\nasync def f(): pass\n", mode="spans"
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("synchronous non-generator", result.stderr)

    def test_nonfinite_metric_rejected(self):
        result, run, _ = self.run_script(
            "from baseline_profiler import metric\nmetric('loss', float('nan'))\n", mode="spans"
        )
        self.assertEqual(result.returncode, 1)
        self.assertNotIn("loss", run["metrics"])

    def test_existing_metric_accepts_more_points_at_the_name_limit(self):
        from unittest.mock import patch

        import baseline_profiler as bp

        with tempfile.TemporaryDirectory() as directory, patch.object(bp, "_active", None):
            bp.configure(output=Path(directory) / "run.json")
            for index in range(63):
                bp.metric(f"worker/{index}", index, unit="ms", device="cpu")
            with self.assertRaises(ValueError):
                bp.metric("worker/63", 63)
            for unit, device in (("s", "cpu"), ("ms", "gpu")):
                with self.assertRaises(ValueError):
                    bp.metric("worker/0", 100, unit=unit, device=device)
            bp.metric("worker/0", 25, unit="ms", device="cpu")
            run = bp.finish()

        self.assertEqual(len(run["profile"]["series"]), 63)
        self.assertEqual(run["metrics"]["worker/0"], 25)
        self.assertNotIn("worker/63", run["metrics"])
        self.assertEqual([v for _, v in run["profile"]["series"][0]["points"]], [0, 25])

    def test_metric_compaction_keeps_uniform_history_and_latest_per_series(self):
        from unittest.mock import patch

        import baseline_profiler as bp

        for limit in (1, 2, 3, 8):
            with self.subTest(limit=limit), tempfile.TemporaryDirectory() as directory:
                recorder = bp.Recorder(output=Path(directory) / "metrics.json", max_events=limit)
                with patch.object(bp, "_active", recorder):
                    for value in range(257):
                        bp.metric("dense", value)
                        if value % 64 == 0:
                            bp.metric("sparse", value // 64)
                        for name, count in (("dense", value + 1), ("sparse", value // 64 + 1)):
                            series = recorder.series[name]
                            points = series["points"]
                            values = [point[1] for point in points]
                            self.assertLessEqual(len(points), limit)
                            self.assertEqual(values[-1], count - 1)
                            self.assertEqual(recorder.metrics[name], count - 1)
                            self.assertEqual(values, sorted(set(values)))
                            self.assertEqual(
                                series.get("point_limit_reached", False), count > limit
                            )
                            if limit > 1:
                                stride = series.get("sampling_stride", 1)
                                expected = list(range(0, count, stride))
                                if expected[-1] != count - 1:
                                    expected.append(count - 1)
                                self.assertEqual(values, expected)
                    run = recorder.close()
                self.assertEqual(run["profile"]["dropped"], 0)
                self.assertEqual(run["profile"]["summary"]["total_calls"], 0)

    def test_metric_compaction_does_not_change_call_loss(self):
        for mode in ("spans", "sample"):
            with self.subTest(mode=mode):
                result, run, _ = self.run_script(
                    "from baseline_profiler import span, metric\n"
                    "for i in range(12):\n"
                    "    with span('work'):\n"
                    "        for value in range(30): metric('step', value)\n",
                    mode=mode,
                    interval_ms=60000,
                    max_events=3,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                profile = run["profile"]
                summary = profile["span_summary" if mode == "sample" else "summary"]
                self.assertEqual(summary["total_calls"], 12)
                self.assertEqual(summary["incomplete_calls"], 0)
                self.assertEqual(summary["lost_transitions"], 0)
                self.assertEqual(profile["dropped"], 24 - 2 * len(profile["events"]))

    def test_close_freezes_paths_before_reading_sources(self):
        import threading
        from concurrent.futures import ThreadPoolExecutor
        from unittest.mock import patch

        import baseline_profiler as bp

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            initial = root / "initial.py"
            late = root / "late.py"
            initial.write_text("pass\n", encoding="utf-8")
            late.write_text("pass\n", encoding="utf-8")
            recorder = bp.Recorder(output=root / "run.json", root=root)
            self.assertEqual(recorder.path(str(initial)), "initial.py")
            resolving, resume = threading.Event(), threading.Event()
            resolve = Path.resolve
            source_open = bp.tokenize.open

            def delayed_resolve(path, *args, **kwargs):
                if path == late:
                    resolving.set()
                    self.assertTrue(resume.wait(5))
                return resolve(path, *args, **kwargs)

            def open_source(path):
                resume.set()
                worker.result(timeout=5)
                return source_open(path)

            with ThreadPoolExecutor(max_workers=1) as pool:
                with (
                    patch.object(Path, "resolve", delayed_resolve),
                    patch.object(bp.tokenize, "open", open_source),
                ):
                    worker = pool.submit(recorder.path, str(late))
                    try:
                        self.assertTrue(resolving.wait(5))
                        run = recorder.close()
                    finally:
                        resume.set()
                self.assertIsNone(worker.result(timeout=5))
            self.assertEqual(recorder.paths, {"initial.py": initial.resolve()})
            self.assertEqual(run["profile"]["sources"], {"initial.py": "pass\n"})

    def test_windows_capture_uses_high_resolution_host_clock(self):
        import ctypes
        from types import SimpleNamespace
        from unittest.mock import Mock, patch

        import baseline_profiler as bp

        for version in [(3, 9), (3, 10), (3, 11), (3, 12), (3, 13)]:
            with self.subTest(version=version), tempfile.TemporaryDirectory() as directory:
                frequency = Mock(
                    side_effect=lambda value: setattr(value._obj, "value", 10_000_000) or 1
                )
                counter = Mock(
                    side_effect=lambda value: setattr(value._obj, "value", 90_000_000) or 1
                )
                kernel = SimpleNamespace(
                    QueryPerformanceFrequency=frequency, QueryPerformanceCounter=counter
                )
                origin = 500 if version == (3, 9) else 9_000_000_000
                perf = Mock(
                    side_effect=[origin, origin + 50, origin + 100, origin + 150, origin + 200]
                )
                monotonic = Mock(
                    side_effect=[9_000_000_000 + n for n in [0, 50, 100, 150, 200]]
                    if version >= (3, 13)
                    else [600_000_000] * 5
                )
                with (
                    patch.object(sys, "platform", "win32"),
                    patch.object(sys, "version_info", version),
                    patch.object(ctypes, "WinDLL", return_value=kernel, create=True),
                    patch.object(bp.time, "perf_counter_ns", perf),
                    patch.object(bp.time, "monotonic_ns", monotonic),
                    patch.object(bp, "_active", None),
                ):
                    bp.configure(
                        output=Path(directory) / "clock.json", clock_origin=True, no_source=True
                    )
                    with bp.span("work"):
                        pass
                    bp.metric("point", 1)
                    run = bp.finish()
                self.assertEqual(run["_capture_origin_ns"], 9_000_000_000)
                event = run["profile"]["events"][0]
                self.assertEqual((event["start_ns"], event["duration_ns"]), (50, 50))
                self.assertEqual(run["profile"]["series"][0]["points"], [[150, 1]])
                self.assertEqual(run["profile"]["duration_ns"], 200)
                self.assertEqual(counter.call_count, 1 if version == (3, 9) else 0)


if __name__ == "__main__":
    unittest.main()
