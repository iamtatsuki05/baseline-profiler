"""Correct distribution licensing without rerunning or relabeling measurements."""

import copy
import hashlib
import json
from pathlib import Path

SOURCE_KEY = "research/qa/evaluate.py"
OLD = "license='CC0-1.0'"
NEW = "license='MIT'"


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


def measured_fields(run):
    value = copy.deepcopy(run)
    value["profile"].pop("sources")
    for key in (
        "license",
        "original_measured_source_hash",
        "redistributed_source_hash",
        "source_license_amendment",
    ):
        value["evidence"].pop(key, None)
    return value


def finalize(root):
    source_path = root / "evaluate.py"
    source = source_path.read_text()
    if source.count(OLD) == 1 and NEW not in source:
        distributed = source.replace(OLD, NEW)
    elif source.count(NEW) == 1 and OLD not in source:
        distributed = source
    else:
        raise ValueError("Expected exactly one known license assignment in evaluate.py")
    original = distributed.replace(NEW, OLD)
    runs = json.loads((root / "demo.json").read_text())
    for run in runs:
        before = measured_fields(run)
        evidence = run["evidence"]
        if evidence["source_hash"] != sha(original):
            raise ValueError("Measured source hash does not match the one-string-restored source")
        embedded = run["profile"]["sources"][SOURCE_KEY]
        if embedded not in (original, distributed):
            raise ValueError("Embedded source differs beyond the licensing correction")
        evidence.update(
            license="MIT",
            original_measured_source_hash=evidence["source_hash"],
            redistributed_source_hash=sha(distributed),
            source_license_amendment="Only the synthetic demo license assignment changed after measurement; source_hash remains the original measured source hash.",
        )
        run["profile"]["sources"][SOURCE_KEY] = distributed
        assert measured_fields(run) == before
        assert sha(distributed.replace(NEW, OLD)) == evidence["original_measured_source_hash"]
    # Validate every record before writing either artifact.
    source_path.write_text(distributed)
    (root / "demo.json").write_text(json.dumps(runs, indent=2))
    print(f"Finalized {len(runs)} records: MIT distribution metadata; measured fields unchanged")


if __name__ == "__main__":
    finalize(Path(__file__).resolve().parent)
