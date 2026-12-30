"""Run each window and padding policy once on the original SQuAD v1.1 development set."""

import json
import os
import platform
from collections import Counter
from pathlib import Path

from audit import classify, contains
from evaluate import MODEL, REVISION, VARIANTS, digest, evaluate, replay, score, squad, synthetic
from input_coverage import DATA_HASH


def compare(examples, full, first):
    groups = {
        group: Counter(both_correct=0, both_wrong=0, right_to_wrong=0, wrong_to_right=0)
        for group in ("single", "multi_kept", "multi_lost")
    }
    changes = Counter()
    for run in (full, first):
        if not len(examples) == len(run["windows"]) == len(run["evidence"]["predictions"]):
            raise ValueError("Expected one prediction and window list per question")

    for i, example in enumerate(examples):
        before, after = (run["evidence"]["predictions"][i] for run in (full, first))
        if before["id"] != example["id"] or after["id"] != example["id"]:
            raise ValueError("Question order mismatch")
        windows = full["windows"][i]
        spans = [(w["start"], w["end"]) for w in windows]
        if not spans or [(w["start"], w["end"]) for w in first["windows"][i]] != spans[:1]:
            raise ValueError("First window mismatch")
        row = classify(example, before, after, spans, spans[:1])
        if row["annotation"] == "absent_in_both":
            raise ValueError("Missing full-window annotation")
        group = "single" if len(spans) == 1 else "multi_" + row["annotation"]
        groups[group][row["transition"]] += 1
        changes["flips_with_full_prediction_in_first"] += (
            group == "multi_kept"
            and row["full_correct"] != row["first_correct"]
            and contains(spans[:1], (before["start"], before["end"]))
        )
        for key in ("position_changed", "answer_changed", "normalized_answer_changed"):
            changes[key] += row[key]
        saved = windows[0]
        changes["first_score_differences"] += saved["score"] != first["windows"][i][0]["score"]
        changes["first_replay_mismatches"] += (saved["answer_start"], saved["answer_end"]) != (
            after["start"],
            after["end"],
        )
    return dict(transitions=groups, **changes)


def two_window_prediction(model, tokenizer, example):
    import torch

    batch = tokenizer(
        example["question"],
        example["context"],
        truncation="only_second",
        max_length=384,
        stride=128,
        padding="max_length",
        return_overflowing_tokens=True,
        return_offsets_mapping=True,
        return_tensors="pt",
    )
    if len(batch["input_ids"]) != 3:
        raise ValueError("Expected three windows for the intermediate check")
    with torch.inference_mode():
        output = model(**{key: batch[key][:2] for key in ("input_ids", "attention_mask")})
    # Search the joint window/start/end space independently of the runner's decoder.
    offsets = batch["offset_mapping"][:2]
    valid = torch.tensor([[v == 1 for v in batch.sequence_ids(i)] for i in range(2)])
    valid &= offsets[:, :, 0] != offsets[:, :, 1]
    gaps = (~valid).cumsum(1)
    allowed = valid[:, :, None] & (gaps[:, :, None] == gaps[:, None, :])
    allowed = allowed.triu().tril(29)
    scores = output.start_logits.double()[:, :, None] + output.end_logits.double()[:, None, :]
    best = scores.masked_fill(~allowed, -torch.inf).argmax().item()
    window, pair = divmod(best, 384 * 384)
    start, end = divmod(pair, 384)
    return offsets[window, start, 0].item(), offsets[window, end, 1].item()


def check_middle(model, tokenizer, examples, full):
    paths = Counter()
    mismatches = 0
    for example, windows in zip(examples, full["windows"]):
        if len(windows) < 3:
            continue
        if len(windows) != 3:
            raise ValueError("Unexpected extra prefix")
        a, b = two_window_prediction(model, tokenizer, example)
        path = ""
        for k in (1, 2, 3):
            win = replay(windows, k)
            if k == 2:
                mismatches += (win["answer_start"], win["answer_end"]) != (a, b)
            text = example["context"][win["answer_start"] : win["answer_end"]]
            path += str(int(score(text, example["answers"])[0]))
        paths[path] += 1
    return dict(
        checked=sum(paths.values()), position_mismatches=mismatches, exact_match_paths=paths
    )


def summarize(examples, runs):
    conditions = {}
    for name, run in runs.items():
        metrics, evidence = run["metrics"], run["evidence"]
        conditions[name] = {
            **{
                k: metrics[k]
                for k in ("windows", "actual_tokens", "padding_tokens", "exact_match", "f1")
            },
            "input_hash": evidence["input_hash"],
            "prediction_hash": digest(evidence["predictions"]),
            "prefix_checks": evidence["prefix_checks"],
            "replay_mismatches": evidence["replay_mismatches"],
        }
    # These one-based positions illustrate opposite outcomes in the same passage.
    full, first = runs["all_fixed"], runs["first_fixed"]
    if examples[253]["context"] != examples[265]["context"]:
        raise ValueError("Illustrative questions no longer share a passage")
    return dict(
        questions=len(examples),
        conditions=conditions,
        fixed_examples=[
            dict(
                number=i + 1,
                gold=examples[i]["gold"],
                windows=full["windows"][i],
                full=full["evidence"]["predictions"][i],
                first=first["evidence"]["predictions"][i],
            )
            for i in (253, 265)
        ],
        full_to_first={
            padding: compare(examples, runs["all_" + padding], runs["first_" + padding])
            for padding in ("fixed", "dynamic")
        },
    )


def main():
    cache = Path(__file__).resolve().parent / ".cache"
    cache.mkdir(exist_ok=True)
    os.environ.setdefault("HF_HOME", str(cache / "huggingface"))
    os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
    import torch
    import transformers
    from transformers import AutoModelForQuestionAnswering, AutoTokenizer

    examples, _, checksum = squad(cache / "dev-v1.1.json", 10570)
    if checksum != DATA_HASH or len({x["id"] for x in examples}) != 10570:
        raise ValueError("Expected the original SQuAD v1.1 development set")
    torch.set_num_threads(4)
    tokenizer = AutoTokenizer.from_pretrained(MODEL, revision=REVISION)
    model = AutoModelForQuestionAnswering.from_pretrained(MODEL, revision=REVISION).eval()
    evaluate(model, tokenizer, synthetic()[-1:], "warmup", False, "max_length", 8)
    runs = {}
    for name, first, padding in VARIANTS:
        run = evaluate(model, tokenizer, examples, name, first, padding, 8)
        run["windows"] = [item["windows"] for item in run.pop("profile")["qa"]["examples"]]
        runs[name] = run

    result = dict(
        model=MODEL,
        revision=REVISION,
        dataset_sha256=checksum,
        evaluator_sha256=runs["all_fixed"]["evidence"]["source_hash"],
        python=platform.python_version(),
        torch=torch.__version__,
        transformers=transformers.__version__,
        **summarize(examples, runs),
        middle_prefix=check_middle(model, tokenizer, examples, runs["all_fixed"]),
    )
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
