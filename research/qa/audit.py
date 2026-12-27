"""Audit recorded pilot predictions and annotation coverage; no model inference."""

import hashlib
import json
import os
from pathlib import Path

from evaluate import MODEL, REVISION, digest, normalize, squad


def contains(windows, span):
    return any(a <= span[0] and span[1] <= b for a, b in windows)


def occurrences(context, answer):
    start = 0
    while True:
        index = context.find(answer, start)
        if index < 0:
            return
        yield index, index + len(answer)
        start = index + 1


def classify(example, full, first, full_windows, first_windows):
    context = example["context"]
    full_text = context[full["start"] : full["end"]]
    first_text = context[first["start"] : first["end"]]
    for prediction, text in ((full, full_text), (first, first_text)):
        if prediction["context_hash"] != digest(context) or prediction["text_hash"] != digest(text):
            raise ValueError("Recorded context/prediction hash mismatch")
    gold = example["gold"]
    full_covered = any(contains(full_windows, span) for span in gold)
    first_covered = any(contains(first_windows, span) for span in gold)
    full_correct = any(normalize(full_text) == normalize(a) for a in example["answers"])
    first_correct = any(normalize(first_text) == normalize(a) for a in example["answers"])
    transition = {
        (False, True): "wrong_to_right",
        (True, False): "right_to_wrong",
        (True, True): "both_correct",
        (False, False): "both_wrong",
    }[(full_correct, first_correct)]
    other_gold = {
        span
        for answer in example["answers"]
        for span in occurrences(context, answer)
        if list(span) not in gold
    }
    return dict(
        annotation="lost"
        if full_covered and not first_covered
        else "kept"
        if first_covered
        else "absent_in_both",
        transition=transition,
        position_changed=(full["start"], full["end"]) != (first["start"], first["end"]),
        answer_changed=full_text != first_text,
        normalized_answer_changed=normalize(full_text) != normalize(first_text),
        same_gold_string_elsewhere_in_first=any(
            contains(first_windows, span) for span in other_gold
        ),
        full_correct=full_correct,
        first_correct=first_correct,
    )


def tabulate(rows):
    cells = {}
    for annotation in ("lost", "kept", "absent_in_both"):
        cells[annotation] = {}
        for transition in ("wrong_to_right", "right_to_wrong", "both_correct", "both_wrong"):
            subset = [
                r for r in rows if r["annotation"] == annotation and r["transition"] == transition
            ]
            cells[annotation][transition] = dict(
                n=len(subset),
                position_changed=sum(r["position_changed"] for r in subset),
                answer_changed=sum(r["answer_changed"] for r in subset),
                normalized_answer_changed=sum(r["normalized_answer_changed"] for r in subset),
                same_gold_string_elsewhere_in_first=sum(
                    r["same_gold_string_elsewhere_in_first"] for r in subset
                ),
            )
    return cells


def main():
    root = Path(__file__).resolve().parent
    raw = json.loads((root / "results.json").read_text())
    path = root / ".cache/dev-v1.1.json"
    if not path.exists():
        raise FileNotFoundError("Cached SQuAD is required; run evaluate.py first")
    actual_hash = hashlib.sha256(path.read_bytes()).hexdigest()
    if actual_hash != raw["environment"]["dataset_sha256"]:
        raise ValueError("Dataset SHA256 mismatch")
    if raw["environment"]["model_revision"] != REVISION:
        raise ValueError("Model/tokenizer revision mismatch")
    os.environ["HF_HOME"] = str(root / ".cache/huggingface")
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    from transformers import AutoTokenizer

    tokenizer = AutoTokenizer.from_pretrained(MODEL, revision=REVISION, local_files_only=True)
    original, reconstructed, _ = squad(path, raw["protocol"]["limit"])
    output = []
    checked_predictions = 0
    for dataset, examples in [("original", original), ("reconstructed", reconstructed)]:
        # Independent per-question tokenization reconstructs spans; evaluation used batched tokenization.
        boundaries = {}
        fingerprints = []
        first_fingerprints = []
        for question_index, example in enumerate(examples):
            encoded = tokenizer(
                example["question"],
                example["context"],
                truncation="only_second",
                max_length=384,
                stride=128,
                return_overflowing_tokens=True,
                return_offsets_mapping=True,
                padding=False,
            )
            spans = []
            for i, offsets in enumerate(encoded["offset_mapping"]):
                fingerprint = [
                    question_index,
                    encoded["input_ids"][i],
                    encoded["attention_mask"][i],
                    offsets,
                    encoded.sequence_ids(i),
                ]
                fingerprints.append(fingerprint)
                if i == 0:
                    first_fingerprints.append(fingerprint)
                valid = [
                    span
                    for span, seq in zip(offsets, encoded.sequence_ids(i))
                    if seq == 1 and span[0] != span[1]
                ]
                spans.append([valid[0][0], valid[-1][1]])
            boundaries[example["id"]] = spans
        for padding in ("fixed", "dynamic"):
            repetitions = []
            first_rows = None
            for rep in range(1, raw["protocol"]["repeats"] + 1):
                selected = {
                    r["name"]: r
                    for r in raw["runs"]
                    if r["dataset"] == dataset and r["repetition"] == rep
                }
                full = selected["all_" + padding]
                first = selected["first_" + padding]
                if (
                    digest(fingerprints) != full["evidence"]["input_hash"]
                    or digest(first_fingerprints) != first["evidence"]["input_hash"]
                ):
                    raise ValueError("Independently regenerated model input hash mismatch")
                if sum(len(boundaries[e["id"]]) for e in examples) != full["metrics"]["windows"]:
                    raise ValueError("Regenerated full window count mismatch")
                if len(examples) != first["metrics"]["windows"]:
                    raise ValueError("Regenerated first window count mismatch")
                maps = [{p["id"]: p for p in r["evidence"]["predictions"]} for r in (full, first)]
                if any(set(m) != {e["id"] for e in examples} for m in maps):
                    raise ValueError("Prediction ID mismatch")
                rows = []
                for example in examples:
                    qid = example["id"]
                    spans = boundaries[qid]
                    for prediction, allowed in ((maps[0][qid], spans), (maps[1][qid], spans[:1])):
                        if not contains(allowed, (prediction["start"], prediction["end"])):
                            raise ValueError("Prediction outside regenerated windows")
                    rows.append(
                        dict(
                            id=qid,
                            **classify(example, maps[0][qid], maps[1][qid], spans, spans[:1]),
                        )
                    )
                    checked_predictions += 2
                if first_rows is None:
                    first_rows = rows
                repetitions.append(
                    dict(
                        repetition=rep,
                        same_as_first_repetition=rows == first_rows,
                        cross_tab=tabulate(rows),
                    )
                )
            output.append(
                dict(
                    dataset=dataset,
                    padding=padding,
                    direction="all_to_first",
                    questions=len(examples),
                    repetitions=repetitions,
                    first_repetition_examples=first_rows,
                )
            )
    result = dict(
        schema=1,
        results_sha256=hashlib.sha256((root / "results.json").read_bytes()).hexdigest(),
        dataset_sha256=actual_hash,
        tokenizer_revision=REVISION,
        prediction_hashes_checked=checked_predictions,
        method="Exact normalized-match transitions; answer_changed compares exact decoded strings. All answer occurrences are exact case-sensitive strings; elsewhere excludes every annotated span. Coverage requires an entire span in one window. No inference; independently tokenized questions.",
        comparisons=output,
    )
    (root / "audit.json").write_text(json.dumps(result, indent=2))
    for group in output:
        rows = group["first_repetition_examples"]
        print(
            group["dataset"],
            group["padding"],
            "consistent",
            all(r["same_as_first_repetition"] for r in group["repetitions"]),
            "cross_tab",
            json.dumps(group["repetitions"][0]["cross_tab"]),
        )
    print("Verified predictions:", checked_predictions)


if __name__ == "__main__":
    main()
