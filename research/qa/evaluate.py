"""Reproducible bounded QA study; public output never includes SQuAD text."""

import argparse
import collections
import hashlib
import json
import os
import platform
import random
import re
import statistics
import string
import time
import urllib.request
from pathlib import Path

MODEL = "distilbert/distilbert-base-cased-distilled-squad"
REVISION = "564e9b582944a57a3e586bbb98fd6f0a4118db7f"
VARIANTS = [
    ("all_fixed", False, "max_length"),
    ("all_dynamic", False, True),
    ("first_fixed", True, "max_length"),
    ("first_dynamic", True, True),
]


def digest(value):
    return hashlib.sha256(
        json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()


def normalize(s):
    return " ".join(
        re.sub(
            r"\b(a|an|the)\b", " ", "".join(c for c in s.lower() if c not in string.punctuation)
        ).split()
    )


def score(pred, answers):
    p = normalize(pred).split()
    em = max(float(normalize(pred) == normalize(a)) for a in answers)
    fs = []
    for a in answers:
        g = normalize(a).split()
        n = sum((collections.Counter(p) & collections.Counter(g)).values())
        fs.append(2 * n / (len(p) + len(g)) if p and g else float(p == g))
    return em, max(fs)


def decode(start, end, offsets, sequence_ids):
    best = None
    for i, (a, b) in enumerate(offsets):
        if sequence_ids[i] != 1 or a == b:
            continue
        for j in range(i, min(i + 30, len(offsets))):
            if sequence_ids[j] != 1 or offsets[j][0] == offsets[j][1]:
                break
            item = (float(start[i] + end[j]), -i, -j, a, offsets[j][1])
            if best is None or item[:3] > best[:3]:
                best = item
    return best[3], best[4], best[0]


def replay(windows, k):
    return max(
        enumerate(windows[:k]),
        key=lambda x: (x[1]["score"], -x[0], -x[1]["answer_start"], -x[1]["answer_end"]),
    )[1]


def independent_replay(windows, k):
    winner = windows[0]
    for w in windows[1:k]:
        if w["score"] > winner["score"]:
            winner = w
    return winner


def synthetic():
    prefix = "The archive contains notebooks about rivers, forests, clouds, and old maps. " * 40
    context = (
        prefix + "The observatory was founded by Mira Chen in 1987. Its telescope is named Aurora. "
    )
    short = "The garden gate is painted blue. The gardener is called Lina."
    return [
        dict(
            id="synthetic-late",
            question="Who founded the observatory?",
            context=context,
            answers=["Mira Chen"],
            gold=[[context.index("Mira Chen"), context.index("Mira Chen") + 9]],
        ),
        dict(
            id="synthetic-short",
            question="What color is the garden gate?",
            context=short,
            answers=["blue"],
            gold=[[short.index("blue"), short.index("blue") + 4]],
        ),
    ]


def squad(path, limit):
    if not path.exists():
        urllib.request.urlretrieve(
            "https://rajpurkar.github.io/SQuAD-explorer/dataset/dev-v1.1.json", path
        )
    raw = path.read_bytes()
    data = json.loads(raw)
    original, reconstructed = [], []
    for article_idx, article in enumerate(data["data"]):
        paragraphs = article["paragraphs"]
        for block_start in range(0, len(paragraphs), 4):
            block = paragraphs[block_start : block_start + 4]
            joined = "\n".join(p["context"] for p in block)
            shift = 0
            for local_idx, p in enumerate(block):
                for q in p["qas"]:
                    answers = [a["text"] for a in q["answers"]]
                    gold = [
                        [a["answer_start"], a["answer_start"] + len(a["text"])]
                        for a in q["answers"]
                    ]
                    for (a, b), text in zip(gold, answers):
                        assert p["context"][a:b] == text
                    base = dict(
                        id=q["id"],
                        question=q["question"],
                        context=p["context"],
                        answers=answers,
                        gold=gold,
                    )
                    original.append(base)
                    rgold = [[a + shift, b + shift] for a, b in gold]
                    assert all(joined[a:b] == text for (a, b), text in zip(rgold, answers))
                    reconstructed.append(
                        dict(
                            base,
                            context=joined,
                            gold=rgold,
                            source_paragraph=[article_idx, block_start + local_idx],
                            block_start=block_start,
                        )
                    )
                shift += len(p["context"]) + 1
    # Fixed seeded sampling across the full validation set; not selected by outcomes.
    ids = sorted(random.Random(20261224).sample(range(len(original)), min(limit, len(original))))
    return (
        [original[i] for i in ids],
        [reconstructed[i] for i in ids],
        hashlib.sha256(raw).hexdigest(),
    )


def evaluate(model, tokenizer, examples, name, first, padding, batch_size):
    import torch

    begin = time.perf_counter_ns()
    encoded = tokenizer(
        [x["question"] for x in examples],
        [x["context"] for x in examples],
        truncation="only_second",
        max_length=384,
        stride=128,
        return_overflowing_tokens=True,
        return_offsets_mapping=True,
        padding=False,
    )
    mapping = encoded["overflow_to_sample_mapping"]
    selected, seen = [], set()
    for idx, q in enumerate(mapping):
        if not first or q not in seen:
            selected.append(idx)
        seen.add(q)
    prepared = time.perf_counter_ns()
    logits, fingerprints, actual_tokens, pad_tokens = [], [], 0, 0
    with torch.inference_mode():
        for pos in range(0, len(selected), batch_size):
            indices = selected[pos : pos + batch_size]
            rows = [{k: encoded[k][i] for k in ("input_ids", "attention_mask")} for i in indices]
            batch = tokenizer.pad(
                rows,
                padding=padding,
                max_length=384 if padding == "max_length" else None,
                return_tensors="pt",
            )
            output = model(**batch)
            for j, i in enumerate(indices):
                n = len(encoded["input_ids"][i])
                logits.append(
                    (output.start_logits[j, :n].tolist(), output.end_logits[j, :n].tolist())
                )
                fingerprints.append(
                    [
                        mapping[i],
                        encoded["input_ids"][i],
                        encoded["attention_mask"][i],
                        encoded["offset_mapping"][i],
                        encoded.sequence_ids(i),
                    ]
                )
                actual_tokens += n
                pad_tokens += batch["input_ids"].shape[1] - n
    inferred = time.perf_counter_ns()
    records = [
        dict(id=x["id"], question=x["question"], context=x["context"], gold=x["gold"], windows=[])
        for x in examples
    ]
    for i, (start, end) in zip(selected, logits):
        offsets, seq = encoded["offset_mapping"][i], encoded.sequence_ids(i)
        valid = [o for o, s in zip(offsets, seq) if s == 1 and o[0] != o[1]]
        a, b, value = decode(start, end, offsets, seq)
        records[mapping[i]]["windows"].append(
            dict(start=valid[0][0], end=valid[-1][1], answer_start=a, answer_end=b, score=value)
        )
    predictions = [replay(r["windows"], len(r["windows"])) for r in records]
    finish = time.perf_counter_ns()
    # Hashing, scoring, serialization are outside the measured interval.
    scores = [
        score(x["context"][p["answer_start"] : p["answer_end"]], x["answers"])
        for x, p in zip(examples, predictions)
    ]
    source = Path(__file__).read_text()
    stage_lines = [
        next(i for i, line in enumerate(source.splitlines(), 1) if marker in line)
        for marker in [
            "    encoded = tokenizer(",
            "    with torch.inference_mode():",
            "        a, b, value = decode(",
        ]
    ]
    events = [
        dict(
            id=i,
            parent=None,
            name=n,
            file="research/qa/evaluate.py",
            line=stage_lines[i],
            start_ns=s - begin,
            duration_ns=e - s,
            thread=0,
        )
        for i, (n, s, e) in enumerate(
            [
                ("tokenize_select", begin, prepared),
                ("inference", prepared, inferred),
                ("decode", inferred, finish),
            ]
        )
    ]
    run = dict(
        name=name,
        args=dict(
            model=MODEL,
            max_length=384,
            stride=128,
            batch_size=batch_size,
            window_policy="first" if first else "all",
            padding="fixed" if padding == "max_length" else "dynamic",
        ),
        metrics=dict(
            seconds=(finish - begin) / 1e9,
            questions=len(examples),
            windows=len(selected),
            actual_tokens=actual_tokens,
            padding_tokens=pad_tokens,
            exact_match=100 * statistics.mean(s[0] for s in scores),
            f1=100 * statistics.mean(s[1] for s in scores),
            questions_per_second=len(examples) / ((finish - begin) / 1e9),
        ),
        profile=dict(
            schema=1,
            duration_ns=finish - begin,
            mode="spans",
            events=events,
            sources={"research/qa/evaluate.py": source},
            series=[],
            dropped=0,
            qa=dict(examples=records),
        ),
    )
    run["evidence"] = dict(
        input_hash=digest(fingerprints),
        source_hash=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        predictions=[
            dict(
                id=x["id"],
                context_hash=digest(x["context"]),
                start=p["answer_start"],
                end=p["answer_end"],
                text_hash=digest(x["context"][p["answer_start"] : p["answer_end"]]),
            )
            for x, p in zip(examples, predictions)
        ],
        prefix_checks=sum(len(r["windows"]) for r in records),
        replay_mismatches=sum(
            replay(r["windows"], k) != independent_replay(r["windows"], k)
            for r in records
            for k in range(1, len(r["windows"]) + 1)
        ),
    )
    return run


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--limit", type=int, default=24)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--batch-size", type=int, default=8)
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument("--demo-only", action="store_true")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    os.environ.setdefault("HF_HOME", str(root / ".cache/huggingface"))
    os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
    import torch
    import transformers
    from transformers import AutoModelForQuestionAnswering, AutoTokenizer

    torch.set_num_threads(args.threads)
    tokenizer = AutoTokenizer.from_pretrained(MODEL, revision=REVISION)
    model = AutoModelForQuestionAnswering.from_pretrained(MODEL, revision=REVISION).eval()
    revision = REVISION
    synthetic_examples = synthetic()
    evaluate(
        model, tokenizer, synthetic_examples[-1:], "warmup", False, "max_length", args.batch_size
    )
    demo = [
        evaluate(model, tokenizer, synthetic_examples, n, f, p, args.batch_size)
        for n, f, p in VARIANTS
    ]
    for run in demo:
        run["evidence"].update(
            model_revision=revision,
            dataset="authored-synthetic-v1",
            license="MIT",
            timing_scope="tokenize through decode, CPU; tensor-to-list recording included; scoring/hash/save excluded",
        )
    (root / "demo.json").write_text(json.dumps(demo, indent=2))
    print("demo ready", flush=True)
    if args.demo_only:
        return
    cache = root / ".cache"
    cache.mkdir(exist_ok=True)
    original, reconstructed, dataset_hash = squad(cache / "dev-v1.1.json", args.limit)
    results = []
    for dataset, examples in [
        ("original", original),
        ("reconstructed", reconstructed),
        ("synthetic", synthetic_examples),
    ]:
        for rep in range(args.repeats):
            variants = VARIANTS.copy()
            random.Random(20261224 + rep).shuffle(variants)
            full = {}
            for name, first, padding in variants:
                run = evaluate(model, tokenizer, examples, name, first, padding, args.batch_size)
                full[name] = run
                print(dataset, rep, name, round(run["metrics"]["seconds"], 3), flush=True)
            base = full["all_fixed"]
            bqa = base["profile"]["qa"]["examples"]
            for run in full.values():
                qa = run["profile"]["qa"]["examples"]
                run["evidence"].update(
                    same_input_as_base=run["evidence"]["input_hash"]
                    == base["evidence"]["input_hash"],
                    changed_predictions=sum(
                        p != q
                        for p, q in zip(
                            run["evidence"]["predictions"], base["evidence"]["predictions"]
                        )
                    ),
                    lost_gold=sum(
                        any(
                            w["start"] <= a and b <= w["end"]
                            for w in y["windows"]
                            for a, b in y["gold"]
                        )
                        and not any(
                            w["start"] <= a and b <= w["end"]
                            for w in x["windows"]
                            for a, b in x["gold"]
                        )
                        for x, y in zip(qa, bqa)
                    ),
                    first_actual_vs_replay_mismatches=sum(
                        (x["windows"][0]["answer_start"], x["windows"][0]["answer_end"])
                        != (y["windows"][0]["answer_start"], y["windows"][0]["answer_end"])
                        for x, y in zip(qa, bqa)
                    ),
                )
                run.pop("profile")
                results.append(dict(dataset=dataset, repetition=rep + 1, **run))
            (root / "results.json").write_text(
                json.dumps(
                    dict(
                        environment=dict(
                            python=platform.python_version(),
                            torch=torch.__version__,
                            transformers=transformers.__version__,
                            device="cpu",
                            machine=platform.machine(),
                            threads=args.threads,
                            model_revision=revision,
                            dataset_sha256=dataset_hash,
                        ),
                        protocol=vars(args),
                        runs=results,
                    ),
                    indent=2,
                )
            )
    print("results ready", flush=True)


if __name__ == "__main__":
    main()
