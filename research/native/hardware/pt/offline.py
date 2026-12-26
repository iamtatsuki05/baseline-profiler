"""Exercise perf script on synthetic Intel PT packets for the two fixed fixtures."""

import argparse
import json
import os
import platform
import re
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

import check
import stamped


def u32(*values):
    return struct.pack(f"<{len(values)}I", *values)


def u64(*values):
    return struct.pack(f"<{len(values)}Q", *values)


def pad(data):
    return data + bytes(-len(data) % 8)


def record(kind, data, misc=0):
    return struct.pack("<IHH", kind, misc, 8 + len(data)) + data


def perf_file(packets, mapping=None):
    """One artificial user thread with one AUX buffer, perf.data v2 on Linux x86-64."""
    event, tid = 80, 4321
    pmu = 11
    config = 1 | (1 << 10) | (1 << (13 if mapping else 12))
    # Sample IDs include thread, time, event ID and CPU to associate AUX data.
    attrs = u32(pmu, 128) + u64(
        config, 1, 199, 0, (1 << 5) | (1 << 6) | (1 << 8) | (1 << 18)
    )
    attrs = attrs.ljust(128, b"\0") + u64(104, 8)
    # PERF_RECORD_AUXTRACE_INFO for Intel PT with a 1:1 synthetic TSC scale.
    info = u64(
        pmu, 0, 1, 0, 1, 1 << 10, 1 << 11, 0, 0, 0, 1 << 9, 15 << 14, 1, 1, 2, 30, 0
    )
    events = record(70, u32(1, 0) + info)

    def sample(time):
        return u32(tid, tid) + u64(time, event) + u32(0, 0)

    events += record(3, u32(tid, tid) + pad(b"pt-test\0") + sample(1), 2)
    if mapping:
        events += record(1, u32(tid, tid) + mapping + sample(2), 2)
    events += record(11, u64(0, len(packets), 0) + sample(10_000_001), 2)
    buf = pad(packets)
    events += (
        record(71, u64(len(buf), 0, 10_000_000) + u32(0, tid, 0xFFFFFFFF, 0)) + buf
    )
    events += record(68, b"")
    header = b"PERFILE2" + u64(
        104, 144, 112, len(attrs), 112 + len(attrs), len(events), 0, 0
    )
    return header.ljust(104, b"\0") + u64(event) + attrs + events


# PSB followed by a single synthetic TSC packet. No wall clock is inferred.
SYNC = b"\x02\x82" * 8 + b"\x19" + u64(10_000_000)[:7]
PSBEND = b"\x02\x23"


def branch_data(work, env, fixture, symbols, sites, listing):
    def only(items):
        if len(items) != 1:
            raise ValueError("unexpected fixture layout")
        return items[0]

    def calls(name):
        lo, hi = symbols[name]
        return sorted(
            ip for ip, (kind, _) in sites.items() if lo <= ip < hi and kind != "return"
        )

    def tip(ip):
        return b"\xcd" + u64(ip)

    entry = int(
        only(
            re.findall(
                r"^\s*([0-9a-f]+):\s+callq?\s+[0-9a-f]+ <pt_region>",
                listing,
                re.MULTILINE,
            )
        ),
        16,
    )
    direct, indirect, recursive = calls("pt_region")
    nested = only(calls("pt_recurse"))
    # The three non-base recursive calls fall through the equality branch.
    # The fourth call takes it. The four outcomes form one TNT-8 packet.
    branch = int(
        only(
            re.findall(
                r"^\s*([0-9a-f]+):\s+je\s+[0-9a-f]+ <pt_recurse\+[^>]+>",
                listing,
                re.MULTILINE,
            )
        ),
        16,
    )
    if not symbols["pt_recurse"][0] <= branch < nested:
        raise ValueError("unexpected recursion test")
    resume = sites[entry][1]
    body = SYNC + b"\x99\x01\xdd" + u64(entry) + PSBEND
    body += (
        tip(sites[direct][1]) + tip(symbols["pt_indirect"][0]) + tip(sites[indirect][1])
    )
    body += b"\x22" + tip(sites[nested][1]) * 3 + tip(sites[recursive][1]) + tip(resume)
    body += b"\xdd" + u64(resume) + b"\xc1" + u64(resume)

    listing = check.run(["readelf", "-lW", fixture], work, env)
    if listing.returncode:
        raise ValueError("readelf failed")
    segment = only(
        [
            line.split()
            for line in listing.stdout.splitlines()
            if line.strip().startswith("LOAD ") and " E " in line
        ]
    )
    offset, start, size = (int(segment[i], 16) for i in [1, 2, 5])
    address = start & ~4095
    length = (start - address + size + 4095) & ~4095
    mapping = u64(address, length, offset & ~4095) + pad(os.fsencode(fixture) + b"\0")
    return perf_file(body, mapping)


def run():
    result = {"physical_trace": False, "input": "synthetic", "status": "blocked"}
    if (platform.system(), platform.machine()) != ("Linux", "x86_64"):
        return result | {"reason": "requires Linux x86-64 GNU"}
    for tool in ("rustc", "objdump", "nm", "readelf", "perf"):
        if not shutil.which(tool):
            return result | {"reason": f"unavailable: {tool}"}
    with tempfile.TemporaryDirectory(prefix="synthetic-pt-") as folder:
        work = Path(folder)
        env = check.environment(work)
        result["perf_version"] = check.run(
            ["perf", "version"], work, env
        ).stdout.strip()
        binary, symbols, sites, listing = check.build(work, env)
        trace = work / "perf.data"
        trace.write_bytes(branch_data(work, env, binary, symbols, sites, listing))
        _, text = check.decode(work, env, markers=False)
        path = check.validate(text, symbols, sites)
        result["matched_branches"] = path["matched_events"]
        words, control, _ = stamped.run_control(work, env)
        stream = (
            SYNC
            + PSBEND
            + b"".join(b"\x02\x32" + u64(x) for pair in words for x in pair)
        )
        trace.write_bytes(perf_file(stream))
        _, text = check.decode(work, env, markers=True)
        if stamped.parse_payloads(text) != words:
            raise ValueError("perf changed a PTWRITE payload")
        return result | control | {"status": "passed", "payload_words": 2 * len(words)}


if __name__ == "__main__":
    argparse.ArgumentParser(description=__doc__).parse_args()
    try:
        response = run()
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        response = {"physical_trace": False, "status": "failed", "reason": str(error)}
    print(json.dumps(response, indent=2))
    raise SystemExit({"passed": 0, "blocked": 2, "failed": 1}[response["status"]])
