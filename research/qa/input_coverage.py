"""Full validation-set input coverage audit; tokenization only, no inference."""

import hashlib
import json
import os
from pathlib import Path

MODEL = "distilbert/distilbert-base-cased-distilled-squad"
REVISION = "564e9b582944a57a3e586bbb98fd6f0a4118db7f"
DATA_HASH = "95aa6a52d5d6a735563366753ca50492a658031da74f301ac5238b03966972c9"


def examples(data, reconstructed):
    for article in data["data"]:
        paragraphs = article["paragraphs"]
        for start in range(0, len(paragraphs), 4):
            block = paragraphs[start : start + 4]
            joined = "\n".join(p["context"] for p in block)
            shift = 0
            for paragraph in block:
                context = joined if reconstructed else paragraph["context"]
                delta = shift if reconstructed else 0
                for q in paragraph["qas"]:
                    gold = [
                        [a["answer_start"] + delta, a["answer_start"] + delta + len(a["text"])]
                        for a in q["answers"]
                    ]
                    if not all(
                        context[a:b] == answer["text"] for (a, b), answer in zip(gold, q["answers"])
                    ):
                        raise ValueError("Gold offset mismatch")
                    yield dict(id=q["id"], question=q["question"], context=context, gold=gold)
                shift += len(paragraph["context"]) + 1


def coverage_flags(windows, gold):
    def covered(spans):
        return any(a <= x and y <= b for a, b in spans for x, y in gold)

    full, first = covered(windows), covered(windows[:1])
    return dict(
        windows=len(windows),
        multi_window=len(windows) > 1,
        baseline_covered=full,
        baseline_uncovered=not full,
        first_annotation_lost=full and not first,
    )


def main():
    root = Path(__file__).resolve().parent
    source = root / ".cache/dev-v1.1.json"
    raw = source.read_bytes()
    if hashlib.sha256(raw).hexdigest() != DATA_HASH:
        raise ValueError("Dataset SHA256 mismatch")
    data = json.loads(raw)
    os.environ["HF_HOME"] = str(root / ".cache/huggingface")
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    from transformers import AutoTokenizer

    tokenizer = AutoTokenizer.from_pretrained(MODEL, revision=REVISION, local_files_only=True)
    audit = json.loads((root / "audit.json").read_text())
    pilot = {
        g["dataset"]: {r["id"]: r["annotation"] for r in g["first_repetition_examples"]}
        for g in audit["comparisons"]
        if g["padding"] == "fixed"
    }
    results = {}
    for dataset in ("original", "reconstructed"):
        counts = dict(
            questions=0,
            windows=0,
            multi_window=0,
            baseline_covered=0,
            baseline_uncovered=0,
            first_annotation_lost=0,
        )
        agreements = 0
        batch = []

        def consume(batch, counts, dataset):
            nonlocal agreements
            encoded = tokenizer(
                [x["question"] for x in batch],
                [x["context"] for x in batch],
                truncation="only_second",
                max_length=384,
                stride=128,
                return_overflowing_tokens=True,
                return_offsets_mapping=True,
                padding=False,
            )
            windows = [[] for _ in batch]
            for i, qindex in enumerate(encoded["overflow_to_sample_mapping"]):
                spans = [
                    span
                    for span, seq in zip(encoded["offset_mapping"][i], encoded.sequence_ids(i))
                    if seq == 1 and span[0] != span[1]
                ]
                windows[qindex].append((spans[0][0], spans[-1][1]))
            for x, w in zip(batch, windows):
                flags = coverage_flags(w, x["gold"])
                counts["questions"] += 1
                for key, value in flags.items():
                    counts[key] += int(value)
                if x["id"] in pilot[dataset]:
                    annotation = (
                        "lost"
                        if flags["first_annotation_lost"]
                        else "kept"
                        if flags["baseline_covered"]
                        else "absent_in_both"
                    )
                    if annotation != pilot[dataset][x["id"]]:
                        raise ValueError("Independent pilot audit disagrees")
                    agreements += 1

        for example in examples(data, dataset == "reconstructed"):
            batch.append(example)
            if len(batch) == 128:
                consume(batch, counts, dataset)
                batch = []
        if batch:
            consume(batch, counts, dataset)
        if counts["questions"] != 10570 or agreements != len(pilot[dataset]):
            raise ValueError("Question count or pilot agreement denominator mismatch")
        results[dataset] = dict(
            **counts,
            pilot_agreements=agreements,
            first_annotation_lost_percent_of_baseline_covered=100
            * counts["first_annotation_lost"]
            / counts["baseline_covered"],
        )
        print(dataset, json.dumps(results[dataset]), flush=True)
    output = dict(
        schema=1,
        dataset_sha256=DATA_HASH,
        model=MODEL,
        tokenizer_revision=REVISION,
        max_length=384,
        stride=128,
        tokenization_batch_size=128,
        questions_expected=10570,
        method="Input-only coverage audit; no model inference or prediction scores. Reconstructed contexts join four consecutive same-article paragraphs without overlap, including final partial groups, with one newline. A gold annotation must fit entirely within a single context window. Loss denominator is baseline-covered questions.",
        source_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        datasets=results,
    )
    (root / "coverage.json").write_text(json.dumps(output, indent=2))


if __name__ == "__main__":
    main()
