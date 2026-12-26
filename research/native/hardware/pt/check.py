"""Fail-closed Intel PT call/return fixture diagnostic; no event timing claims."""

import argparse
import collections
import json
import os
import platform
import re
import shutil
import signal
import subprocess
import tempfile
from pathlib import Path

from pt_records import check_records

HERE = Path(__file__).resolve().parent
NAMES = {"pt_region", "pt_direct", "pt_indirect", "pt_recurse"}
BRANCH = r"call|return|syscall|sysret|int|iret|async|hw int|tx abrt|vmentry|vmexit"
LINE = re.compile(
    rf"^\s*({BRANCH}|tr (?:strt|end)(?:\s+(?:{BRANCH}))?)"
    r"\s+([0-9a-fA-F]+)\s*=>\s*([0-9a-fA-F]+)\s*$"
)
FIELDS = "hw:ip,addr,flags"


def expected_events():
    events = [
        ("call", "outside", "pt_region"),
        ("call", "pt_region", "pt_direct"),
        ("return", "pt_direct", "pt_region"),
        ("call", "pt_region", "pt_indirect"),
        ("return", "pt_indirect", "pt_region"),
        ("call", "pt_region", "pt_recurse"),
    ]
    events += [("call", "pt_recurse", "pt_recurse")] * 3
    events += [("return", "pt_recurse", "pt_recurse")] * 3
    events += [
        ("return", "pt_recurse", "pt_region"),
        ("return", "pt_region", "outside"),
    ]
    return events


def read_symbols(text, names=NAMES):
    symbols = {}
    for line in text.splitlines():
        fields = line.split()
        if len(fields) == 4 and fields[3] in names:
            start, size = int(fields[0], 16), int(fields[1], 16)
            if size <= 0 or fields[3] in symbols:
                raise ValueError("empty or duplicate fixture symbol")
            symbols[fields[3]] = (start, start + size)
    if set(symbols) != names:
        raise ValueError("fixture symbols missing from nm output")
    ranges = sorted(symbols.values())
    if any(a[1] > b[0] for a, b in zip(ranges, ranges[1:])):
        raise ValueError("overlapping fixture symbols")
    return symbols


def read_sites(text):
    sites = {}
    previous = None
    for line in text.splitlines():
        match = re.match(r"\s*([0-9a-fA-F]+):\s+(\S+)(.*)$", line)
        if not match:
            previous = None
            continue
        ip, op, operand = int(match[1], 16), match[2], match[3].strip()
        if previous is not None:
            origin, kind = previous
            sites[origin] = (kind, ip)
            previous = None
        if op in ("call", "callq"):
            previous = (ip, "indirect" if operand.startswith("*") else "direct")
        if op in ("ret", "retq"):
            sites[ip] = ("return", None)
    return sites


def validate(text, symbols, sites):
    def symbol(address):
        for name, (start, end) in symbols.items():
            if start <= address < end:
                return name
        return "outside"

    events, kinds = [], collections.Counter()
    returns = []
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip():
            continue
        match = LINE.fullmatch(line)
        if not match:
            raise ValueError(
                f"unrecognized event, loss, or decode error at line {number}"
            )
        kind, source, target = match[1], int(match[2], 16), int(match[3], 16)
        source_name, target_name = symbol(source), symbol(target)
        if (
            kind == "call"
            and target_name != "outside"
            and target != symbols[target_name][0]
        ):
            raise ValueError("call does not target a fixture function entry")
        if source_name == target_name == "outside":
            if returns:
                raise ValueError("unexpected event within the fixture")
            continue
        if kind not in {"call", "return"}:
            raise ValueError(
                "trace boundary or asynchronous/system event touches fixture"
            )
        events.append((kind, source_name, target_name))
        if kind == "call":
            if source not in sites or sites[source][0] == "return":
                raise ValueError("fixture call instruction missing from disassembly")
            call_kind, resume = sites[source]
            returns.append(resume)
            if target_name == "pt_indirect":
                required = "indirect"
            elif target_name in {"pt_direct", "pt_recurse"}:
                required = "direct"
            else:
                required = call_kind
            if call_kind != required:
                raise ValueError(f"unexpected {call_kind} call to {target_name}")
            kinds[call_kind] += 1
        elif (
            sites.get(source) != ("return", None)
            or not returns
            or target != returns.pop()
        ):
            raise ValueError("wrong return site or continuation")
    expected = expected_events()
    if events != expected:
        first = next(
            (i for i, pair in enumerate(zip(events, expected)) if pair[0] != pair[1]),
            min(len(events), len(expected)),
        )
        raise ValueError(
            f"call/return order or count mismatch at event {first}: "
            f"observed {len(events)}, expected {len(expected)}"
        )
    return {
        "matched_events": len(events),
        "calls": 7,
        "returns": 7,
        "call_instruction_kinds": dict(kinds),
        "sequence": events,
        "timing": "not measured; no per-event time or overhead claim",
    }


def run(command, cwd, env, timeout=60):
    with subprocess.Popen(
        command,
        cwd=cwd,
        env=env,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        start_new_session=True,
    ) as process:
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            # perf owns the fixture child; terminate our entire group on timeout.
            os.killpg(process.pid, signal.SIGKILL)
            process.communicate()
            raise
        return subprocess.CompletedProcess(command, process.returncode, stdout, stderr)


def environment(work):
    return os.environ | {
        "LC_ALL": "C",
        "PERF_CONFIG": "/dev/null",
        "TMPDIR": str(work),
        "PERF_BUILDID_DIR": str(work / "buildid"),
    }


def build(work, env):
    fixture = work / "fixture"
    compile_command = [
        "rustc",
        "--edition=2021",
        HERE / "fixture.rs",
        "-O",
        "-Cdebuginfo=1",
        "-Crelocation-model=static",
        "-Clink-arg=-no-pie",
        "-o",
        fixture,
    ]
    compiled = run(compile_command, work, env)
    if compiled.returncode:
        raise ValueError(f"fixture build failed: {compiled.stderr[-500:]}")
    symbols = run(["nm", "-S", "--defined-only", fixture], work, env)
    code = run(["objdump", "-d", "--no-show-raw-insn", fixture], work, env)
    if symbols.returncode or code.returncode:
        raise ValueError("nm/objdump failed")
    baseline = run([fixture], work, env)
    if baseline.returncode or baseline.stdout != "17\n":
        raise ValueError("fixture output changed")
    return fixture, read_symbols(symbols.stdout), read_sites(code.stdout), code.stdout


def decode(work, env, *, markers):
    trace = check_records((work / "perf.data").read_bytes())
    spec, fields = ("ew", "synth") if markers else ("cre", FIELDS)
    cmd = [
        "perf",
        "script",
        "-i",
        "perf.data",
        f"--itrace={spec}",
        "--show-lost-events",
        "-F",
        fields,
    ]
    result = run(cmd, work, env)
    if result.returncode or result.stderr.strip():
        raise ValueError(
            f"decoder failure or unexpected diagnostic: {result.stderr[-500:]}"
        )
    return trace, result.stdout


def diagnostic():
    result = {
        "status": "blocked",
        "platform": platform.system(),
        "machine": platform.machine(),
        "scope": "new user-space fixture",
        "physical_trace": False,
        "timing": "not measured",
        "raw_data": "temporary directory, removed on exit",
    }
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        return result | {"reason": "requires Linux x86-64"}
    for tool in ("rustc", "perf", "nm", "objdump"):
        if not shutil.which(tool):
            return result | {"reason": f"required tool unavailable: {tool}"}
    paranoid = Path("/proc/sys/kernel/perf_event_paranoid")
    result["perf_event_paranoid"] = (
        paranoid.read_text().strip() if paranoid.exists() else None
    )
    if not Path("/sys/bus/event_source/devices/intel_pt/type").exists():
        return result | {"reason": "intel_pt PMU unavailable"}
    with tempfile.TemporaryDirectory(prefix="pt-fixture-") as directory:
        work = Path(directory)
        env = environment(work)
        result["perf_version"] = run(["perf", "version"], work, env).stdout.strip()
        fixture, symbols, sites, _ = build(work, env)
        record = [
            "perf",
            "record",
            "--no-buildid-cache",
            "-o",
            str(work / "perf.data"),
            "-e",
            "intel_pt//u",
            "--",
            str(fixture),
        ]
        result["record_command"] = (
            "perf record --no-buildid-cache -o <temp>/perf.data -e intel_pt//u -- <temp>/fixture"
        )
        recorded = run(record, work, env)
        if recorded.returncode:
            permission = re.search(
                r"permission|not permitted|perf_event_paranoid",
                recorded.stderr,
                re.IGNORECASE,
            )
            return result | {
                "status": "blocked" if permission else "failed",
                "reason": "perf recording denied"
                if permission
                else "perf record failed",
                "exit_code": recorded.returncode,
                "diagnostic": "access restricted by perf_event policy"
                if permission
                else recorded.stderr[-500:],
            }
        if recorded.stdout != "17\n":
            return result | {
                "status": "failed",
                "reason": "recorded fixture output mismatch",
            }
        if re.search(
            r"lost|truncat|overflow|error|failed", recorded.stderr, re.IGNORECASE
        ):
            return result | {
                "status": "failed",
                "reason": "recording diagnostic indicates possible loss",
                "diagnostic": recorded.stderr[-4000:],
            }
        result["trace"], text = decode(work, env, markers=False)
        checked = validate(text, symbols, sites)
        return (
            result
            | checked
            | {
                "status": "passed",
                "physical_trace": True,
                "reason": "exact fixture sequence matched",
            }
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    try:
        result = diagnostic()
    except subprocess.TimeoutExpired:
        result = {"status": "failed", "reason": "command exceeded 60 second timeout"}
    except (OSError, ValueError) as error:
        result = {"status": "failed", "reason": str(error)}
    print(json.dumps(result, indent=2))
    return {"passed": 0, "blocked": 2, "failed": 1}[result["status"]]


if __name__ == "__main__":
    raise SystemExit(main())
