from input_coverage import coverage_flags, examples


def test_coverage_requires_one_window_and_any_gold_answer():
    assert coverage_flags([(0, 3), (3, 6)], [[2, 4]])["baseline_uncovered"]
    flags = coverage_flags([(0, 3), (3, 6)], [[4, 5], [2, 4]])
    assert flags["baseline_covered"] and flags["first_annotation_lost"]
    assert not coverage_flags([(0, 3), (3, 6)], [[1, 2], [4, 5]])["first_annotation_lost"]


def test_reconstruction_offsets_newline_and_final_partial_group():
    paragraphs = []
    for i in range(5):
        paragraphs.append(
            {
                "context": f"🌙 {i}",
                "qas": [
                    {
                        "id": str(i),
                        "question": "Which number?",
                        "answers": [{"text": str(i), "answer_start": 2}],
                    }
                ],
            }
        )
    data = {"data": [{"paragraphs": paragraphs}]}
    rows = list(examples(data, True))
    assert len(rows) == 5
    assert rows[3]["context"] == "🌙 0\n🌙 1\n🌙 2\n🌙 3"
    assert rows[3]["gold"] == [[14, 15]]
    assert rows[4]["context"] == "🌙 4" and rows[4]["gold"] == [[2, 3]]
