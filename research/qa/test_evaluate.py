from evaluate import decode, independent_replay, replay, score, synthetic


def test_squad_scoring():
    assert score("The blue gate!", ["blue gate"]) == (1, 1)
    assert score("blue gate", ["red gate"]) == (0, 0.5)


def test_decoder_excludes_question_and_obeys_ties():
    assert decode([100, 2, 2], [100, 2, 2], [(0, 2), (0, 1), (2, 3)], [0, 1, 1]) == (0, 1, 4)


def test_replay_prefix_and_independent_tie():
    windows = [
        dict(score=1, answer_start=4, answer_end=5),
        dict(score=2, answer_start=8, answer_end=9),
        dict(score=2, answer_start=10, answer_end=11),
    ]
    assert replay(windows, 1) == windows[0]
    assert replay(windows, 3) == windows[1]
    for k in range(1, 4):
        assert replay(windows, k) == independent_replay(windows, k)


def test_authored_offsets():
    for x in synthetic():
        assert [x["context"][a:b] for a, b in x["gold"]] == x["answers"]


def test_unicode_offsets_are_codepoints():
    context = "🌙 The answer is café."
    a, b, _ = decode([1], [2], [(16, 20)], [1])
    assert context[a:b] == "café"


def test_public_demo_schema_and_real_source():
    import hashlib
    import json
    from pathlib import Path

    path = Path(__file__).parent / "demo.json"
    assert path.exists(), "Run evaluate.py --demo-only before validating the public artifact"
    runs = json.loads(path.read_text())
    assert len(runs) == 4
    for run in runs:
        profile = run["profile"]
        source = profile["sources"]["research/qa/evaluate.py"]
        if "original_measured_source_hash" in run["evidence"]:
            assert (
                hashlib.sha256(source.encode()).hexdigest()
                == run["evidence"]["redistributed_source_hash"]
            )
            original = source.replace("license='MIT'", "license='CC0-1.0'")
            assert (
                hashlib.sha256(original.encode()).hexdigest()
                == run["evidence"]["original_measured_source_hash"]
            )
            assert (
                run["evidence"]["source_hash"] == run["evidence"]["original_measured_source_hash"]
            )
        else:
            assert hashlib.sha256(source.encode()).hexdigest() == run["evidence"]["source_hash"]
        assert run["evidence"]["license"] == "MIT"
        assert run["metrics"]["seconds"] > 0
        for event in profile["events"]:
            assert 1 <= event["line"] <= len(source.splitlines())
        for example in profile["qa"]["examples"]:
            assert example["id"].startswith("synthetic-")
            for w in example["windows"]:
                assert (
                    0
                    <= w["start"]
                    <= w["answer_start"]
                    < w["answer_end"]
                    <= w["end"]
                    <= len(example["context"])
                )


def test_license_finalization_is_idempotent_and_preserves_measurements(tmp_path):
    import json
    from pathlib import Path

    from finalize_license import finalize, measured_fields

    root = Path(__file__).parent
    before = json.loads((root / "demo.json").read_text())
    # Test the historical correction against its own recorded runner, even after SDK upgrades.
    distributed = before[0]["profile"]["sources"]["research/qa/evaluate.py"]
    (tmp_path / "evaluate.py").write_text(distributed)
    import hashlib

    for run in before:
        original = run["profile"]["sources"]["research/qa/evaluate.py"].replace(
            "license='MIT'", "license='CC0-1.0'"
        )
        run["profile"]["sources"]["research/qa/evaluate.py"] = original
        run["evidence"]["source_hash"] = hashlib.sha256(original.encode()).hexdigest()
        run["evidence"]["license"] = "CC0-1.0"
    (tmp_path / "demo.json").write_text(json.dumps(before))
    finalize(tmp_path)
    once = (tmp_path / "demo.json").read_bytes()
    finalize(tmp_path)
    assert once == (tmp_path / "demo.json").read_bytes()
    after = json.loads(once)
    assert [measured_fields(r) for r in before] == [measured_fields(r) for r in after]


def test_license_finalization_rejects_unrelated_source_change(tmp_path):
    import json
    from pathlib import Path

    import pytest
    from finalize_license import finalize

    root = Path(__file__).parent
    runs = json.loads((root / "demo.json").read_text())
    source = runs[0]["profile"]["sources"]["research/qa/evaluate.py"]
    (tmp_path / "evaluate.py").write_text(source + "\n# unrelated change\n")
    (tmp_path / "demo.json").write_bytes((root / "demo.json").read_bytes())
    before = (tmp_path / "demo.json").read_bytes()
    with pytest.raises(ValueError, match="Measured source hash"):
        finalize(tmp_path)
    assert before == (tmp_path / "demo.json").read_bytes()
