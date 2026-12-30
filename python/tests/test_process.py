import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1] / "baseline_profiler"


class ProcessTest(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.app = self.root / "app"
        self.app.mkdir()
        self.session = self.root / "session"
        self.session.mkdir()
        for name in ("active", "records"):
            (self.session / name).mkdir()
        shutil.copyfile(PACKAGE / "_sitecustomize.py", self.session / "sitecustomize.py")
        shutil.copytree(
            PACKAGE,
            self.session / "baseline_profiler",
            ignore=shutil.ignore_patterns("__pycache__"),
        )
        self.settings = dict(
            root=str(self.app),
            mode="trace",
            clock_origin=True,
            no_source=False,
            include_dependencies=False,
            interval_ms=1,
            max_events=20000,
            accelerator=None,
            args={},
        )
        self.env = {
            "PATH": os.defpath,
            "HOME": str(self.root),
            "PYTHONNOUSERSITE": "1",
            "PYTHONDONTWRITEBYTECODE": "1",
            "PYTHONPATH": str(self.session),
        }

    def run_target(self, text, *arguments):
        (self.session / "settings.json").write_text(json.dumps(self.settings))
        (self.app / "main.py").write_text(text)
        result = subprocess.run(
            [sys.executable, "main.py", *arguments],
            cwd=self.app,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=30,
        )
        records = [
            json.loads(path.read_text()) for path in (self.session / "records").glob("*.json")
        ]
        return result, records

    def test_sdk_and_explicit_close_publish_once(self):
        result, records = self.run_target(
            "import baseline_profiler as p\n"
            "p.argument('fixture', 7)\n"
            "with p.span('explicit'): pass\n"
            "p.finish()\np.finish()\n"
            "assert p._active.close() is None\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertEqual(len(records), 1)
        self.assertEqual(records[0]["args"]["fixture"], 7)
        self.assertEqual(records[0]["name"], f"main.py [pid {records[0]['args']['prof_pid']}]")
        self.assertFalse(list((self.session / "active").iterdir()))

    def test_existing_hook_path_and_argv(self):
        hook = self.root / "hook"
        hook.mkdir()
        (hook / "sitecustomize.py").write_text(
            "import sys\nassert sys.modules['sitecustomize'].__file__ == __file__\n"
            "print('existing-hook')\n"
        )
        self.env["PYTHONPATH"] += os.pathsep + str(hook)
        result, records = self.run_target(
            f"import sys\nprint(sys.argv)\nassert {str(self.session)!r} not in sys.path\n",
            "a b",
            "--dry-run",
            "-c",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, "existing-hook\n['main.py', 'a b', '--dry-run', '-c']\n")
        self.assertEqual(len(records), 1)

    def test_dependency_frames_without_source(self):
        dependency = self.root / "packages"
        dependency.mkdir()
        (dependency / "installed.py").write_text("def work():\n    return sum(range(10))\n")
        self.env["PYTHONPATH"] += os.pathsep + str(dependency)
        result, records = self.run_target("from installed import work\nwork()\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        profile = records[0]["profile"]
        self.assertTrue(
            any(event.get("definition_file") == "@deps/installed.py" for event in profile["events"])
        )
        self.assertNotIn("@deps/installed.py", profile["sources"])
        self.assertIn("main.py", profile["sources"])
        self.assertFalse(any("threading.py" in event["file"] for event in profile["events"]))

    def test_project_venv_dependencies_do_not_expose_source(self):
        venv = self.app / ".venv"
        created = subprocess.run(
            [sys.executable, "-m", "venv", "--without-pip", str(venv)],
            env=self.env,
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(created.returncode, 0, created.stderr)
        site = (
            venv / "Lib" / "site-packages"
            if os.name == "nt"
            else next((venv / "lib").glob("python*/site-packages"))
        )
        (site / "installed.py").write_text("def work():\n    return 3\n")
        (self.app / "main.py").write_text("from installed import work\nwork()\n")
        (self.session / "settings.json").write_text(json.dumps(self.settings))
        python = venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        for include in (False, True):
            with self.subTest(include=include):
                self.settings["include_dependencies"] = include
                (self.session / "settings.json").write_text(json.dumps(self.settings))
                result = subprocess.run(
                    [str(python), "main.py"],
                    cwd=self.app,
                    env=self.env,
                    capture_output=True,
                    text=True,
                    timeout=30,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                paths = list((self.session / "records").glob("*.json"))
                self.assertEqual(len(paths), 1)
                profile = json.loads(paths[0].read_text())["profile"]
                self.assertTrue(
                    any(
                        event.get("definition_file") == "@deps/installed.py"
                        for event in profile["events"]
                    )
                )
                self.assertEqual("@deps/installed.py" in profile["sources"], include)
                self.assertIn("main.py", profile["sources"])
                paths[0].unlink()

    def test_multiprocessing_modes(self):
        import multiprocessing

        for method in multiprocessing.get_all_start_methods():
            with self.subTest(method=method):
                # A failed subtest must not leak its worker records into the next one.
                for directory in ("active", "records"):
                    for path in (self.session / directory).iterdir():
                        path.unlink()
                result, records = self.run_target(
                    "import multiprocessing as mp\n"
                    "def work(value):\n    return value + 1\n"
                    "if __name__ == '__main__':\n"
                    f"    with mp.get_context({method!r}).Pool(2, maxtasksperchild=1) as pool:\n"
                    "        assert pool.map(work, [1, 2, 3, 4]) == [2, 3, 4, 5]\n"
                    # Pool.__exit__ can terminate a worker after map returns but before it saves.
                    "        pool.close()\n"
                    "        pool.join()\n"
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                workers = [
                    record
                    for record in records
                    if any(event["name"] == "work" for event in record["profile"]["events"])
                ]
                self.assertEqual(len(workers), 4)
                if method == "forkserver":
                    helpers = {record["args"]["prof_ppid"] for record in workers}
                    captured = {record["args"]["prof_pid"] for record in records}
                    self.assertTrue(helpers.isdisjoint(captured))
                self.assertTrue(all(record["status"] == "completed" for record in workers))
                if os.name == "posix":
                    self.assertFalse(list((self.session / "active").iterdir()))

    @unittest.skipUnless(hasattr(os, "fork"), "requires fork")
    def test_fork_reinitializes_locked_sampler(self):
        self.settings["mode"] = "sample"
        result, records = self.run_target(
            "import os, threading, sys, time\nimport baseline_profiler as p\n"
            "ready = threading.Event()\nrelease = threading.Event()\n"
            "def hold():\n"
            "    with p._active.lock, p._active_lock:\n"
            "        ready.set()\n        release.wait()\n"
            "thread = threading.Thread(target=hold)\nthread.start()\nready.wait()\n"
            "pid = os.fork()\n"
            "if pid == 0:\n"
            "    p.argument('child', 1)\n    time.sleep(.03)\n    sys.exit(0)\n"
            "release.set()\nthread.join()\nos.waitpid(pid, 0)\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(records), 2)
        self.assertEqual(sum(record["args"].get("child", 0) for record in records), 1)
        self.assertFalse(list((self.session / "active").iterdir()))

    @unittest.skipUnless(os.name == "posix", "requires Unix process signals")
    def test_sigterm_during_sampler_start_publishes_before_terminating(self):
        self.settings["mode"] = "sample"
        (self.app / "sitecustomize.py").write_text(
            "import os, signal, threading\n"
            "start = threading.Thread.start\n"
            "def interrupt(thread):\n"
            "    start(thread)\n"
            "    os.kill(os.getpid(), signal.SIGTERM)\n"
            "threading.Thread.start = interrupt\n"
        )
        self.env["PYTHONPATH"] += os.pathsep + str(self.app)
        result, records = self.run_target("raise AssertionError('should not reach target')\n")
        self.assertEqual(result.returncode, -signal.SIGTERM, result.stderr)
        self.assertEqual([record["status"] for record in records], ["interrupted"])
        self.assertFalse(list((self.session / "active").iterdir()))

    @unittest.skipUnless(os.name == "posix", "requires Unix process signals")
    def test_sigterm_during_flush_publishes_before_terminating(self):
        for explicit in (False, True):
            with self.subTest(explicit=explicit):
                result, records = self.run_target(
                    "import json, os, signal\n"
                    "import baseline_profiler as sdk\n"
                    "original = json.JSONEncoder.iterencode\n"
                    "def interrupt(*args, **kwargs):\n"
                    "    os.kill(os.getpid(), signal.SIGTERM)\n"
                    "    return original(*args, **kwargs)\n"
                    "json.JSONEncoder.iterencode = interrupt\n"
                    + ("sdk.finish()\n" if explicit else "")
                )
                self.assertEqual(result.returncode, -signal.SIGTERM, result.stderr)
                self.assertEqual(len(records), 1)
                self.assertFalse(list((self.session / "active").iterdir()))
                for path in (self.session / "records").iterdir():
                    path.unlink()

    def test_broken_user_hook_is_reported_without_losing_the_target(self):
        (self.app / "sitecustomize.py").write_text("raise ValueError('user hook failure')\n")
        self.env["PYTHONPATH"] += os.pathsep + str(self.app)
        result, records = self.run_target("print('target ran')\n")
        self.assertEqual(result.returncode, 0)
        self.assertIn("user hook failure", result.stderr)
        self.assertEqual(result.stdout, "target ran\n")
        self.assertEqual(len(records), 1)

    def test_exception_and_termination(self):
        cases = [
            ("raise RuntimeError('fixture')\n", "failed"),
            ("raise KeyboardInterrupt\n", "interrupted"),
        ]
        if os.name == "posix":
            cases.append(
                ("import os, signal\nos.kill(os.getpid(), signal.SIGTERM)\n", "interrupted")
            )
        for text, status in cases:
            with self.subTest(status=status, text=text):
                result, records = self.run_target(text)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(len(records), 1)
                self.assertEqual(records[0]["status"], status)
                for path in (self.session / "records").iterdir():
                    path.unlink()

    def test_module_and_command_launch(self):
        (self.session / "settings.json").write_text(json.dumps(self.settings))
        (self.app / "modfixture.py").write_text("def work():\n    return 7\nwork()\n")
        for arguments, label in (
            (["-m", "modfixture"], "modfixture"),
            (["-c", "pass"], "python"),
            (["-cpass"], "python"),
        ):
            with self.subTest(arguments=arguments):
                result = subprocess.run(
                    [sys.executable, *arguments],
                    cwd=self.app,
                    env=self.env,
                    capture_output=True,
                    text=True,
                    timeout=30,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr, "")
                paths = list((self.session / "records").glob("*.json"))
                self.assertEqual(len(paths), 1)
                record = json.loads(paths[0].read_text())
                self.assertTrue(record["name"].startswith(label + " [pid "))
                paths[0].unlink()

    def test_invalid_metadata_leaves_incomplete_marker(self):
        self.settings["args"] = {"prof_pid": 7}
        result, records = self.run_target("pass\n")
        self.assertEqual(result.returncode, 0)
        self.assertIn("ValueError", result.stderr)
        self.assertEqual(records, [])
        self.assertEqual(len(list((self.session / "active").iterdir())), 1)

    def test_multiprocessing_failed_worker(self):
        result, records = self.run_target(
            "import multiprocessing as mp\n"
            "def work():\n    raise SystemExit(7)\n"
            "if __name__ == '__main__':\n"
            "    child = mp.get_context('spawn').Process(target=work)\n"
            "    child.start()\n    child.join()\n    assert child.exitcode == 7\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sorted(record["status"] for record in records), ["completed", "failed"])
        self.assertFalse(list((self.session / "active").iterdir()))

    def test_spawn_captures_sdk_before_bootstrap(self):
        result, records = self.run_target(
            "import atexit, multiprocessing as mp\nimport baseline_profiler as p\n"
            "p.argument('startup', 3)\n"
            "def cleanup():\n    p.argument('cleanup', 1)\n"
            "def work():\n    p.argument('worker', 1)\n    atexit.register(cleanup)\n"
            "if __name__ == '__main__':\n"
            "    child = mp.get_context('spawn').Process(target=work)\n"
            "    child.start()\n    child.join()\n    assert child.exitcode == 0\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(records), 2)
        self.assertTrue(all(record["args"]["startup"] == 3 for record in records))
        worker = next(record for record in records if "worker" in record["args"])
        self.assertEqual(worker["profile"]["summary"]["incomplete_calls"], 0)
        self.assertEqual(worker["args"]["cleanup"], 1)
        self.assertTrue(any(event["name"] == "cleanup" for event in worker["profile"]["events"]))
        self.assertFalse((self.app / "prof-run.json").exists())

    @unittest.skipUnless(hasattr(os, "fork"), "requires forkserver")
    def test_forkserver_captures_worker_imports_without_recording_the_server(self):
        sentinel = self.app / "prof-run.json"
        sentinel.write_text("existing recording")
        for preload, fail in ((False, False), (False, True), (True, False)):
            with self.subTest(preload=preload, fail=fail):
                result, records = self.run_target(
                    "import multiprocessing as mp\nimport baseline_profiler as p\n"
                    "@p.profile\ndef initialize():\n"
                    "    p.argument('startup', 3)\n    p.metric('loaded', 1)\n"
                    "initialize()\n"
                    f"if {fail} and __name__ == '__mp_main__': raise ValueError('worker import')\n"
                    "def work():\n    p.argument('worker', 1)\n"
                    "if __name__ == '__main__':\n"
                    f"    mp.set_forkserver_preload({['__main__'] if preload else []!r})\n"
                    "    child = mp.get_context('forkserver').Process(target=work)\n"
                    "    child.start()\n    child.join()\n    print(child.pid, child.exitcode)\n"
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                pid, exit_code = map(int, result.stdout.split())
                self.assertEqual(exit_code, int(fail), result.stderr)
                self.assertEqual(len(records), 2)
                worker = next(record for record in records if record["args"]["prof_pid"] == pid)
                self.assertEqual(worker["status"], "failed" if fail else "completed")
                self.assertEqual("worker" in worker["args"], not fail)
                if not preload:
                    self.assertEqual(worker["args"]["startup"], 3)
                    self.assertEqual(worker["metrics"]["loaded"], 1)
                self.assertEqual(sentinel.read_text(), "existing recording")
                self.assertFalse(list((self.session / "active").iterdir()))
                for path in (self.session / "records").iterdir():
                    path.unlink()

    @unittest.skipUnless(hasattr(os, "fork"), "requires fork")
    def test_fork_exec_reuses_pid_without_marker_collision(self):
        result, records = self.run_target(
            "import os, sys\n"
            "pid = os.fork()\n"
            "if pid == 0:\n    os.execv(sys.executable, [sys.executable, '-c', 'pass'])\n"
            "assert os.waitpid(pid, 0)[1] == 0\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertEqual(len(records), 3)
        self.assertEqual(len({record["args"]["prof_pid"] for record in records}), 2)
        self.assertFalse(list((self.session / "active").iterdir()))

    @unittest.skipUnless(os.name == "posix", "exec keeps the PID on Unix")
    def test_exec_path_search_is_one_boundary(self):
        self.env["PATH"] = os.pathsep.join(
            [str(self.app / "missing"), str(self.root), str(Path(sys.executable).parent)]
        )
        for call in ("os.execvp(exe, args)", "os.execvpe(exe, args, os.environ)"):
            with self.subTest(call=call):
                result, records = self.run_target(
                    "import os, sys\nimport baseline_profiler as p\n"
                    "p.argument('before', 1)\n"
                    "exe = os.path.basename(sys.executable)\n"
                    "args = [exe, '-c', 'import baseline_profiler as p; p.argument(\"after\", 1)']\n"
                    f"{call}\n"
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(len(records), 2)
                for key in ("before", "after"):
                    self.assertEqual(sum(record["args"].get(key, 0) for record in records), 1)
                for path in (self.session / "records").iterdir():
                    path.unlink()

    def test_failed_exec_preserves_error_and_resumes(self):
        result, records = self.run_target(
            "import os\nimport baseline_profiler as p\n"
            "p.argument('before', 1)\n"
            "try:\n    os.execve('/nonexistent-prof-fixture', ['x'], {})\n"
            "except FileNotFoundError: pass\n"
            "p.argument('after', 1)\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(records), 2)
        self.assertEqual(sum(record["args"].get("before", 0) for record in records), 1)
        self.assertEqual(sum(record["args"].get("after", 0) for record in records), 1)
        self.assertEqual(len({record["args"]["prof_pid"] for record in records}), 1)
        self.assertFalse(list((self.session / "active").iterdir()))

    def test_abrupt_exit_keeps_marker(self):
        result, records = self.run_target("import os\nos._exit(7)\n")
        self.assertEqual(result.returncode, 7)
        self.assertEqual(records, [])
        self.assertEqual(len(list((self.session / "active").iterdir())), 1)


if __name__ == "__main__":
    unittest.main()
