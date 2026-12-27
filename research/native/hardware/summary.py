"""Validate complete rounds and emit one JSON result per workload and recorder."""

import argparse
import csv
import json
import statistics
from collections import defaultdict
from pathlib import Path

from run import CASES, scenario


def summarize(rows):
    cases = defaultdict(dict)
    for row in rows:
        case = (row.get("pass"), row["case"], int(row["system"]))
        if case[1] not in CASES or case[2] not in (0, 1):
            raise ValueError("invalid workload or monitor flag")
        if not row["mode"] or not row["mode"].isidentifier():
            raise ValueError("invalid mode")
        key = (int(row["round"]), row["mode"])
        if key in cases[case]:
            raise ValueError(f"duplicate trial {case} {key}")
        if not 0 < int(row["body_ns"]) <= int(row["command_ns"]):
            raise ValueError(f"invalid time interval {case} {key}")
        if row["mode"] != "plain":
            if int(row["lost"]) or int(row["incomplete"]):
                raise ValueError(f"partial capture {case} {key}")
            counts = scenario(case[1])[-1]
            if (
                not 0 < int(row["visible"]) <= int(row["calls"])
                or int(row["calls"]) < sum(counts.values())
                or int(row["threads"]) < counts.get("worker", 0) + 1
                or int(row["wait_ns"]) < 0
            ):
                raise ValueError(f"invalid recording size {case} {key}")
        cases[case][key] = row
    if not cases:
        raise ValueError("no measurements")
    results = []
    for (label, workload, system), table in cases.items():
        rounds = sorted({i for i, _ in table})
        names = {mode for _, mode in table}
        if (
            not {"plain", "baseline"} < names
            or rounds != list(range(len(rounds)))
            or len(table) != len(rounds) * len(names)
        ):
            raise ValueError(f"incomplete set of paired trials for {label} {workload}")
        for mode in sorted(names - {"plain"}):
            result = {
                "pass": label,
                "case": workload,
                "system": bool(system),
                "mode": mode,
                "rounds": len(rounds),
            }
            for field in ("body_ns", "command_ns"):
                plain, baseline, current = (
                    [int(table[i, variant][field]) for i in rounds]
                    for variant in ("plain", "baseline", mode)
                )
                middle = statistics.median(current)
                result[field] = {
                    "plain_median": statistics.median(plain),
                    "median": middle,
                    "min": min(current),
                    "max": max(current),
                    "overhead_pct": 100 * (middle / statistics.median(plain) - 1),
                    "change_pct": 100 * (middle / statistics.median(baseline) - 1),
                    "within_ten_pct": sum(
                        10 * v <= 11 * plain[i] for i, v in enumerate(current)
                    ),
                    "faster_than_baseline": sum(
                        v < baseline[i] for i, v in enumerate(current)
                    ),
                }
            results.append(result)
    return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("times", type=Path)
    args = parser.parse_args()
    if args.times.suffix == ".partial":
        parser.error("incomplete measurement file")
    with args.times.open(newline="") as file:
        try:
            print(json.dumps(summarize(csv.DictReader(file)), indent=2))
        except (KeyError, TypeError, ValueError) as exc:
            parser.error(str(exc))
