"""Export the two SQuAD examples whose middle prefix alone matched a reference."""

import argparse
import hashlib
import json
import os
import platform
from pathlib import Path

import evaluate

COHORT = {4265: "5726b718dd62a815002e8dc2", 4268: "5726b929f1498d1400e8e8ea"}
ARTICLE = "European_Union_law"
SOURCE = "https://rajpurkar.github.io/SQuAD-explorer/dataset/dev-v1.1.json"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def export(dataset_path):
    root = Path(__file__).resolve().parent
    pins = json.loads((root / "development.json").read_text())
    if not dataset_path.is_file():
        raise FileNotFoundError(dataset_path)
    questions, _, checksum = evaluate.squad(dataset_path, pins["questions"])
    require(checksum == pins["dataset_sha256"], "Dataset SHA256 mismatch")
    require(
        hashlib.sha256(Path(evaluate.__file__).read_bytes()).hexdigest()
        == pins["evaluator_sha256"],
        "Evaluator SHA256 mismatch",
    )
    require(
        (pins["model"], pins["revision"]) == (evaluate.MODEL, evaluate.REVISION),
        "Model/revision mismatch",
    )
    examples = [questions[n - 1] for n in COHORT]
    require([x["id"] for x in examples] == list(COHORT.values()), "Cohort identifier mismatch")
    os.environ.setdefault("HF_HOME", str(root / ".cache/huggingface"))
    os.environ["HF_HUB_OFFLINE"] = "1"
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    import torch
    import transformers
    from transformers import AutoModelForQuestionAnswering, AutoTokenizer

    require(platform.python_version() == pins["python"], "Python version mismatch")
    require(torch.__version__ == pins["torch"], "Torch version mismatch")
    require(transformers.__version__ == pins["transformers"], "Transformers version mismatch")
    torch.set_num_threads(4)
    tokenizer = AutoTokenizer.from_pretrained(
        evaluate.MODEL, revision=evaluate.REVISION, local_files_only=True
    )
    model = AutoModelForQuestionAnswering.from_pretrained(
        evaluate.MODEL, revision=evaluate.REVISION, local_files_only=True
    ).eval()
    run = evaluate.evaluate(model, tokenizer, examples, "selected_fixed", False, "max_length", 8)
    records = run["profile"]["qa"]["examples"]
    for number, example, record in zip(COHORT, examples, records):
        record["number"] = number
        require(len(record["windows"]) == 3, "Expected three windows per example")
        for window in record["windows"]:
            prediction = example["context"][window["answer_start"] : window["answer_end"]]
            window["exact_match"] = bool(evaluate.score(prediction, example["answers"])[0])
        path = [evaluate.replay(record["windows"], k)["exact_match"] for k in (1, 2, 3)]
        require(path == [False, True, False], "Expected wrong-right-wrong reversal")
    return dict(
        dataset_sha256=pins["dataset_sha256"],
        model=pins["model"],
        revision=pins["revision"],
        license="CC-BY-SA-4.0",
        source_url=SOURCE,
        article_title=ARTICLE,
        attribution=(
            "SQuAD v1.1: Pranav Rajpurkar, Jian Zhang, Konstantin Lopyrev, and Percy Liang; "
            "passages by Wikipedia contributors, European Union law. "
            "Two examples extracted unchanged, with model windows and exact-match labels added. https://creativecommons.org/licenses/by-sa/4.0/"
        ),
        examples=records,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dataset", type=Path, help="Existing dev-v1.1.json; never downloaded")
    parser.add_argument("--output", type=Path, help="New output file; defaults to stdout")
    args = parser.parse_args()
    result = json.dumps(export(args.dataset), ensure_ascii=False, indent=2) + "\n"
    if args.output:
        with args.output.open("x", encoding="utf-8") as output:
            output.write(result)
    else:
        print(result, end="")


if __name__ == "__main__":
    main()
