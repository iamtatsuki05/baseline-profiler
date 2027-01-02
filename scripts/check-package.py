"""Check release archives and exercise an installed wheel outside the checkout."""

import argparse
import email
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile
from importlib.metadata import version as package_version
from pathlib import Path, PurePosixPath


def run(command, cwd, env=None):
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(f"{command[0]} failed ({result.returncode})\n{result.stderr[-3000:]}")
    return result.stdout


def check_archives(directory):
    wheels = sorted(directory.glob("*.whl"))
    sdists = sorted(directory.glob("*.tar.gz"))
    if len(wheels) != 1 or len(sdists) != 1:
        raise ValueError("expected one native wheel and one source distribution")
    with zipfile.ZipFile(wheels[0]) as wheel:
        paths = wheel.namelist()
        (meta_path,) = (p for p in paths if p.endswith(".dist-info/METADATA"))
        meta = email.message_from_bytes(wheel.read(meta_path))
        if meta["Name"] != "baseline-profiler" or meta.get_all("Requires-Dist"):
            raise ValueError("unexpected distribution name or Python runtime dependency")
        version = meta["Version"]
        modules = {
            "baseline_profiler/__init__.py",
            "baseline_profiler/_runner.py",
            "baseline_profiler/_accelerators.py",
            "baseline_profiler/_tpu.py",
            "baseline_profiler/_torchrun.py",
            "baseline_profiler/wandb.py",
            "baseline_profiler/export.py",
            "baseline_profiler/_process.py",
            "baseline_profiler/_sitecustomize.py",
        }
        if not modules.issubset(paths):
            raise ValueError("wheel is missing the Python SDK")
        if "sitecustomize.py" in paths:
            raise ValueError("installing the wheel must not enable capture at interpreter startup")
        (binary_path,) = (p for p in paths if p.endswith(".data/scripts/prof"))
        binary = wheel.read(binary_path)
        for prefix in (
            str(Path.home()).encode(),
            b"/Users/",
            b"/home/runner/",
            b"/private/var/folders/",
        ):
            if prefix in binary:
                raise ValueError(
                    "binary contains a local build path; set RUSTFLAGS remap-path-prefix"
                )
        if not any(p.endswith("/licenses/LICENSE") for p in paths):
            raise ValueError("wheel has no MIT license")
        if not any(p.endswith("/licenses/packaging/THIRD-PARTY-NOTICES.txt") for p in paths):
            raise ValueError("wheel has no dependency notices")
        if not any(p.endswith("/licenses/packaging/RUST-STDLIB-NOTICES.html") for p in paths):
            raise ValueError("wheel has no Rust standard-library notices")
        (wheel_meta_path,) = (p for p in paths if p.endswith(".dist-info/WHEEL"))
        tags = email.message_from_bytes(wheel.read(wheel_meta_path)).get_all("Tag")
        if not tags or not all(t.startswith("py3-none-") and not t.endswith("-any") for t in tags):
            raise ValueError(f"expected Python-independent native tags, got {tags}")
    with tarfile.open(sdists[0]) as source:
        paths = [PurePosixPath(p.name) for p in source.getmembers()]
        if any(p.is_absolute() or ".." in p.parts for p in paths):
            raise ValueError("unsafe source archive path")
        roots = {p.parts[0] for p in paths}
        if len(roots) != 1:
            raise ValueError("source archive must have a single root")
        relative = {str(PurePosixPath(*p.parts[1:])) for p in paths if len(p.parts) > 1}
        required = {
            "pyproject.toml",
            "setup.py",
            "scripts/check-package.py",
            "Cargo.toml",
            "Cargo.lock",
            "build.rs",
            "LICENSE",
            "src/main.rs",
            "src/launch.rs",
            "src/python_trace/lib.rs",
            "src/python_trace/ffi.rs",
            "src/python_trace/recording.rs",
            "src/python_trace/adapter.py",
            "src/schema.sql",
            *(f"python/{module}" for module in modules),
            "web/dist/index.html",
            "packaging/README.md",
            "packaging/THIRD-PARTY-NOTICES.txt",
            "packaging/RUST-STDLIB-NOTICES.html",
        }
        if not required <= relative:
            raise ValueError(f"source archive is missing {sorted(required - relative)}")
        if any(
            any(
                part in {".git", ".agent", ".prof", "node_modules", "target", ".venv"}
                for part in PurePosixPath(p).parts
            )
            for p in relative
        ):
            raise ValueError("source archive includes local build or state directories")
        if not any(p.startswith("web/dist/assets/") and p.endswith(".js") for p in relative):
            raise ValueError("source archive is missing bundled JavaScript")
        (root,) = roots
        lock = source.extractfile(f"{root}/Cargo.lock").read()
        notices = source.extractfile(f"{root}/packaging/THIRD-PARTY-NOTICES.txt").read()
        if hashlib.sha256(lock).hexdigest().encode() not in notices:
            raise ValueError("dependency notices do not match the packaged Cargo.lock")
    return wheels[0], version


def smoke(wheel=None, version=None, interpreter=None):
    with tempfile.TemporaryDirectory(prefix="prof-installed-") as temporary:
        root = Path(temporary)
        if wheel is not None:
            env_dir = root / "venv"
            run(["uv", "venv", "--python", interpreter, str(env_dir)], root)
            python = env_dir / "bin/python"
            binary = env_dir / "bin/prof"
            run(
                [
                    "uv",
                    "pip",
                    "install",
                    "--python",
                    str(python),
                    "--no-index",
                    "--no-deps",
                    str(wheel),
                ],
                root,
            )
        else:
            env_dir = Path(sys.prefix)
            python = Path(sys.executable)
            found = shutil.which("prof")
            if found is None:
                raise ValueError("installed prof executable not found")
            binary = Path(found)
            version = package_version("baseline-profiler")
        env = dict(os.environ)
        env.pop("PYTHONPATH", None)
        env.pop("BASELINE_PROFILER_CONFIG", None)
        if run([str(binary), "--version"], root, env).strip() != f"prof {version}":
            raise ValueError("installed executable version disagrees with package")
        sdk = run(
            [
                str(python),
                "-I",
                "-c",
                "from pathlib import Path; import baseline_profiler; print(Path(baseline_profiler.__file__).resolve())",
            ],
            root,
            env,
        ).strip()
        if not Path(sdk).is_relative_to(env_dir.resolve()):
            raise ValueError("SDK imported outside the installed environment")
        (root / "helper.py").write_text("def score():\n    return sum(range(100))\n")
        (root / "app.py").write_text(
            "from baseline_profiler import profile, argument, metric\n"
            "from helper import score\nargument('workers', 2)\n"
            "@profile\ndef work():\n    value = score()\n    metric('score', value)\n    return value\n"
            "print(work())\n"
        )
        text = run(
            [
                str(binary),
                "--trace",
                "python",
                "--python",
                str(python),
                "--no-system",
                "--output",
                "run.json",
                "app.py",
            ],
            root,
            env,
        )
        if text.strip() != "4950":
            raise ValueError("captured program changed its output")
        capture = json.loads((root / "run.json").read_text())
        if capture["args"] != {"workers": 2} or capture["metrics"]["score"] != 4950:
            raise ValueError("installed SDK did not preserve arguments and metrics")
        if "helper.py" not in capture["profile"]["sources"]:
            raise ValueError("capture omitted the imported local source")
        json.loads(run([str(binary), "hotspots", "--input", "run.json", "--json"], root, env))
        (root / "launch.py").write_text(
            "import subprocess, sys\nsubprocess.run([sys.executable, '-m', 'app'], check=True)\n"
        )
        text = run(
            [
                str(binary),
                "--trace",
                "run",
                "--no-system",
                "--output",
                "processes.json",
                "--",
                str(python),
                "-m",
                "launch",
            ],
            root,
            env,
        )
        parent, child = json.loads((root / "processes.json").read_text())
        if (
            text.strip() != "4950"
            or child["args"]["prof_ppid"] != parent["args"]["prof_pid"]
            or child["metrics"]["score"] != 4950
            or "helper.py" not in child["profile"]["sources"]
        ):
            raise ValueError("installed CLI did not preserve the child process and its source")
        preview = json.loads(
            run(
                [
                    str(binary),
                    "export",
                    "wandb",
                    "--python",
                    str(python),
                    "--input",
                    "run.json",
                    "--name",
                    "smoke",
                    "--project",
                    "offline",
                    "--metric",
                    "score",
                    "--series",
                    "score",
                    "application",
                    "--output-dir",
                    "exports",
                    "--dry-run",
                    "--json",
                ],
                root,
                env,
            )
        )
        if (
            preview["data"]["metrics"] != {"score": 4950}
            or preview["data"]["series"][0]["point_count"] != 1
            or (root / "exports").exists()
        ):
            raise ValueError("installed W&B preview did not preserve the selected readings")
        run([str(python), "-I", "-c", "from baseline_profiler.wandb import StepProfile"], root, env)
        run([str(python), "-I", "-c", "from baseline_profiler.export import log_wandb"], root, env)
        run([str(python), "app.py"], root, env)
        if not (root / "prof-run.json").is_file():
            raise ValueError("standalone SDK failed to save its run")
        with (root / "server.log").open("w+") as log:
            server = subprocess.Popen(
                [str(binary), "serve", "--port", "0", "--data-dir", str(root / "store")],
                cwd=root,
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=log,
            )
            try:
                deadline = time.monotonic() + 15
                url = None
                while time.monotonic() < deadline:
                    log.seek(0)
                    match = re.search(r"http://127\.0\.0\.1:\d+", log.read())
                    if match:
                        url = match.group()
                        break
                    if server.poll() is not None:
                        raise RuntimeError("installed server exited during startup")
                    time.sleep(0.05)
                if url is None:
                    raise TimeoutError("installed server did not become ready")
                with urllib.request.urlopen(url, timeout=5) as response:
                    html = response.read().decode()
                    if response.status != 200 or '<div id="app">' not in html:
                        raise ValueError("installed web interface is absent")
                scripts = re.findall(r'<script[^>]+src="([^"]+)"', html)
                if not scripts:
                    raise ValueError("installed interface references no JavaScript bundle")
                for path in scripts:
                    with urllib.request.urlopen(url + path, timeout=5) as response:
                        if response.status != 200 or len(response.read()) < 1000:
                            raise ValueError("installed web assets are missing")
            finally:
                if server.poll() is None:
                    server.terminate()
                    try:
                        server.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        server.kill()
                        server.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--installed", action="store_true", help="check the active environment without installing"
    )
    parser.add_argument("--dist", type=Path, default=Path("dist"))
    parser.add_argument("--python", default=sys.executable)
    args = parser.parse_args()
    if args.installed:
        smoke()
        print("Installed SDK, capture, CLI and embedded UI passed.")
        return
    wheel, version = check_archives(args.dist.resolve())
    smoke(wheel, version, args.python)
    print(f"Checked {wheel.name}, source inputs, installed SDK, capture, CLI and embedded UI.")


if __name__ == "__main__":
    main()
