"""Validate explicit clock payloads in the fixed Rust fixture, without perf timestamp estimates."""

import argparse
import json
import platform
import re
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

from check import HERE, NAMES, decode, environment, expected_events, read_symbols, run

TAG = 1 << 63
ROUNDS = 64
CLOCK_NAMES = NAMES | {"pt_timed"}
PAYLOAD = re.compile(r"\s*IP:\s+0\s+payload:\s+(0x[\da-fA-F]{1,16}|0)\s*")
RECORD = "intel_pt/branch=0,ptw=1,fup_on_ptw=0/u"


def parse_payloads(text):
    words = []
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip():
            continue
        hit = PAYLOAD.fullmatch(line)
        if not hit:
            raise ValueError(f"malformed PTWRITE event or loss at line {number}")
        words.append(int(hit[1], 16))
    if len(words) % 2:
        raise ValueError("truncated PTWRITE event")
    return [(words[i], words[i + 1]) for i in range(0, len(words), 2)]


def validate(pairs, symbols, output):
    """Match the timed subtrees and independent before/after readings."""
    witnesses = [tuple(map(int, x.split())) for x in output.splitlines()]
    if len(witnesses) != ROUNDS or any(len(w) != 5 for w in witnesses):
        raise ValueError("wrong number of clock witnesses")
    stack = []
    path = []
    completed = 0
    previous = 0
    active = None
    for tag, stamp in pairs:
        if not TAG <= tag < TAG * 2 or not previous <= stamp < TAG:
            raise ValueError("malformed marker or clock reversal")
        previous = stamp
        pc = tag ^ TAG
        if pc:
            name = next(
                (name for name, (lo, hi) in symbols.items() if lo <= pc < hi), "outside"
            )
            if name == "pt_timed":
                if active is not None or completed >= ROUNDS:
                    raise ValueError("unexpected clock witness")
                active = stamp
            stack.append((name, stamp))
            event = ("call", name)
        else:
            if not stack:
                raise ValueError("unmatched return")
            name, first = stack.pop()
            event = ("return", name)
            if name == "pt_timed":
                if completed >= ROUNDS or active != first:
                    raise ValueError("unexpected witness return")
                low, inside, finish, high, value = witnesses[completed]
                if value != 17 or not low <= first <= inside <= finish <= stamp <= high:
                    raise ValueError("boundary outside independent clock brackets")
                completed += 1
                active = None
        if active is not None and name != "pt_timed":
            _, inside, finish, _, _ = witnesses[completed]
            if not inside <= stamp <= finish:
                raise ValueError("child time outside independent clock interval")
        if name != "outside" or active is not None:
            path.append(event)

    region = [(kind, b if kind == "call" else a) for kind, a, b in expected_events()]
    expected = [("call", "pt_timed"), *region, ("return", "pt_timed")]
    if stack or active is not None or completed != ROUNDS or path != expected * ROUNDS:
        raise ValueError("unbalanced or incomplete timed call tree")
    return {
        "transitions": len(pairs),
        "named_transitions": len(path),
        "intervals_checked": completed,
        "outside": 0,
        "reversed": 0,
    }


def build(work, env, transport):
    def execute(command):
        proc = run(command, work, env)
        if proc.returncode:
            raise ValueError(f"{command[0]} failed: {proc.stderr[-500:]}")
        return proc.stdout

    obj = work / f"{transport}.o"
    binary = work / transport
    flags = ["--cfg", "ptw"] if transport == "ptwrite" else []
    execute(
        [
            "rustc",
            "--edition=2024",
            "--crate-type=lib",
            "--emit=obj",
            "-Cpanic=abort",
            "-O",
            *flags,
            HERE / "marker.rs",
            "-o",
            obj,
        ]
    )
    execute(
        [
            "rustc",
            "--edition=2021",
            "--cfg",
            "stamped",
            "--target",
            "x86_64-unknown-linux-gnu",
            "-O",
            "-Cdebuginfo=1",
            "-Cstrip=none",
            "-Crelocation-model=static",
            "-Clink-arg=-no-pie",
            "-Cpasses=sancov-module",
            "-Cllvm-args=-sanitizer-coverage-level=1",
            "-Cllvm-args=-sanitizer-coverage-trace-pc-entry-exit",
            f"-Clink-arg={obj}",
            HERE / "fixture.rs",
            "-o",
            binary,
        ]
    )
    symbols = read_symbols(execute(["nm", "-S", "--defined-only", binary]), CLOCK_NAMES)
    assembly = execute(["objdump", "-d", "--no-show-raw-insn", binary])
    if (transport == "ptwrite") != bool(re.search(r"\bptwrite\s", assembly)):
        raise ValueError("unexpected PTWRITE instruction selection")
    return binary, symbols


def run_control(work, env):
    binary, symbols = build(work, env, "control")
    reference = subprocess.run(
        [binary], cwd=work, env=env, capture_output=True, check=False, timeout=10
    )
    if reference.returncode or len(reference.stderr) % 16:
        raise ValueError("invalid control transport")
    words = list(struct.iter_unpack("<QQ", reference.stderr))
    control = validate(words, symbols, reference.stdout.decode())
    return words, control, reference.stderr


def diagnostic(transport):
    result = {
        "transport": transport,
        "clock": "CLOCK_MONOTONIC",
        "status": "blocked",
        "physical_trace": False,
    }
    if (platform.system(), platform.machine()) != ("Linux", "x86_64"):
        return result | {"reason": "requires Linux x86-64 GNU"}
    tools = ["rustc", "objdump", "nm"]
    if transport == "ptwrite":
        tools.append("perf")
    if transport == "synthetic":
        tools.append("cc")
    for tool in tools:
        if not shutil.which(tool):
            return result | {"reason": f"unavailable: {tool}"}
    with tempfile.TemporaryDirectory(prefix="stamped-") as folder:
        work = Path(folder)
        env = environment(work)
        words, control, raw = run_control(work, env)
        if transport == "control":
            return result | control | {"status": "passed"}
        if transport == "synthetic":
            helper = work / "roundtrip"
            compiled = run(
                [
                    "cc",
                    "-std=c11",
                    "-O2",
                    HERE / "ptw_roundtrip.c",
                    "-lipt",
                    "-o",
                    helper,
                ],
                work,
                env,
            )
            if compiled.returncode:
                raise ValueError(
                    f"libipt helper build failed: {compiled.stderr[-400:]}"
                )
            replay = subprocess.run(
                [helper],
                input=raw,
                cwd=work,
                env=env,
                capture_output=True,
                timeout=10,
                check=False,
            )
            if replay.returncode or replay.stdout != raw or replay.stderr:
                raise ValueError("PTW packet round trip failed")
            return (
                result
                | control
                | {
                    "status": "passed",
                    "payload_words": 2 * len(words),
                    "physical_trace": False,
                }
            )
        binary, symbols = build(work, env, "ptwrite")
        result["control"] = control
        result["compiled_ptwrite"] = True
        flag = Path("/sys/bus/event_source/devices/intel_pt/caps/ptwrite")
        if not flag.exists() or flag.read_text().strip() != "1":
            return result | {"reason": "PTWRITE not advertised by Intel PT"}
        record = run(
            [
                "perf",
                "record",
                "--no-buildid-cache",
                "-o",
                "perf.data",
                "-e",
                RECORD,
                "--",
                binary,
            ],
            work,
            env,
        )
        if record.returncode:
            if re.search(
                r"permission|not permitted|perf_event_paranoid",
                record.stderr,
                re.IGNORECASE,
            ):
                return result | {
                    "reason": "perf recording denied",
                    "exit_code": record.returncode,
                }
            raise ValueError(f"recording failed: {record.stderr[-500:]}")
        if re.search(
            r"error|failed|lost|truncat|overflow", record.stderr, re.IGNORECASE
        ):
            raise ValueError("recording reported a possible gap")
        result["trace"], text = decode(work, env, markers=True)
        pairs = parse_payloads(text)
        if len(pairs) != len(words):
            raise ValueError("transition count differs from control")
        return (
            result
            | validate(pairs, symbols, record.stdout)
            | {"status": "passed", "physical_trace": True}
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--transport", required=True, choices=("control", "synthetic", "ptwrite")
    )
    args = parser.parse_args()
    try:
        response = diagnostic(args.transport)
    except (ValueError, OSError, subprocess.TimeoutExpired) as e:
        response = {"status": "failed", "transport": args.transport, "reason": str(e)}
    print(json.dumps(response, indent=2))
    raise SystemExit({"passed": 0, "blocked": 2, "failed": 1}[response["status"]])
