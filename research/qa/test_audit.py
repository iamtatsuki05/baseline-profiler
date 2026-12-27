import pytest
from audit import classify, contains, occurrences, tabulate
from evaluate import digest


def prediction(context, a, b):
    return dict(start=a, end=b, context_hash=digest(context), text_hash=digest(context[a:b]))


def test_lost_annotation_can_remain_correct_elsewhere():
    context = "Paris xx Paris"
    e = dict(context=context, answers=["Paris"], gold=[[9, 14]])
    row = classify(
        e, prediction(context, 9, 14), prediction(context, 0, 5), [[0, 5], [9, 14]], [[0, 5]]
    )
    assert row["annotation"] == "lost"
    assert row["transition"] == "both_correct"
    assert row["position_changed"] and not row["answer_changed"]
    assert row["same_gold_string_elsewhere_in_first"]


def test_lost_annotation_wrong_to_right_and_kept_right_to_wrong():
    context = "Paris xx Paris"
    e = dict(context=context, answers=["Paris"], gold=[[9, 14]])
    row = classify(e, prediction(context, 6, 8), prediction(context, 0, 5), [[0, 14]], [[0, 8]])
    assert row["transition"] == "wrong_to_right"
    row = classify(e, prediction(context, 9, 14), prediction(context, 6, 8), [[0, 14]], [[0, 14]])
    assert row["annotation"] == "kept"
    assert row["transition"] == "right_to_wrong"


def test_hash_mismatch_fails():
    context = "Paris"
    p = prediction(context, 0, 5)
    p["text_hash"] = "bad"
    with pytest.raises(ValueError, match="hash mismatch"):
        classify(dict(context=context, answers=["Paris"], gold=[[0, 5]]), p, p, [[0, 5]], [[0, 5]])


def test_exact_occurrence_offsets_and_one_window_containment():
    assert list(occurrences("🌙aa a", "a")) == [(1, 2), (2, 3), (4, 5)]
    assert not contains([[0, 3], [3, 6]], [2, 4])
    assert tabulate([])["lost"]["right_to_wrong"]["n"] == 0
