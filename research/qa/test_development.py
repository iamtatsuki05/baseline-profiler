import pytest
from development import check_middle, compare
from evaluate import digest


def test_coverage_change_is_distinct_from_correctness_and_replay():
    context = "Paris Italy Paris"
    examples = [
        dict(id="swap", context=context, answers=["Paris"], gold=[[12, 17]]),
        dict(id="keep", context=context, answers=["Italy"], gold=[[6, 11]]),
    ]

    def record(first):
        predictions, windows = [], []
        for i, example in enumerate(examples):
            start = [0, 6][i] if first else 12
            predictions.append(
                dict(
                    id=example["id"],
                    context_hash=digest(context),
                    start=start,
                    end=start + 5,
                    text_hash=digest(context[start : start + 5]),
                )
            )
            candidates = [
                dict(start=0, end=11, answer_start=6, answer_end=11, score=1.0),
                dict(start=12, end=17, answer_start=12, answer_end=17, score=2.0),
            ]
            if first:
                candidates[0].update(answer_start=start, answer_end=start + 5, score=1.1)
            windows.append(candidates[:1] if first else candidates)
        return dict(evidence=dict(predictions=predictions), windows=windows)

    full, first = record(False), record(True)
    result = compare(examples, full, first)
    assert result["transitions"]["multi_lost"]["both_correct"] == 1
    assert result["transitions"]["multi_kept"]["wrong_to_right"] == 1
    assert result["position_changed"] == result["first_score_differences"] == 2
    assert result["answer_changed"] == result["first_replay_mismatches"] == 1
    with pytest.raises(ValueError, match="order"):
        compare(examples[::-1], full, first)
    with pytest.raises(ValueError, match="per question"):
        compare(examples[:1], full, first)
    first["windows"][0][0]["end"] = 10
    with pytest.raises(ValueError, match="window mismatch"):
        compare(examples, full, first)


def test_middle_prefix_recovers_correct_answer_between_two_errors(monkeypatch):
    example = dict(context="Oslo Rome Riga", answers=["Rome"])
    candidates = [dict(answer_start=i, answer_end=i + 4, score=i) for i in (0, 5, 10)]
    full = {"windows": [candidates]}
    for fresh, expected in [((5, 9), 0), ((0, 4), 1)]:
        monkeypatch.setattr("development.two_window_prediction", lambda *_, pos=fresh: pos)
        result = check_middle(None, None, [example], full)
        assert result == dict(checked=1, position_mismatches=expected, exact_match_paths={"010": 1})
