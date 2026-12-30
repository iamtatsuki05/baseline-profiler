# Reproduce the QA results

[Read the results](RESULTS.md) · [Open the recorded example](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa)

The example, development-set predictions and timing pilot answer different questions.

| Goal | Input | Record |
| --- | --- | --- |
| Replay an answer in the browser or CLI | Two authored passages | [demo.json](demo.json) |
| Check how window selection affects predictions | 10,570 original SQuAD v1.1 development questions | [development.json](development.json) |
| Inspect measured CPU times and ranges | 24 original questions, 24 reconstructed passages and two authored examples | [table.md](table.md) |

## Prepare the environment

Run from the repository root with Python 3.12 and uv. The lock file describes a macOS arm64 CPU environment. Other platforms may need different packages. The first model run downloads the public DistilBERT checkpoint, tokenizer and SQuAD data. Keep the cache and environment private.

```sh
uv venv research/qa/.venv --python 3.12.12
uv pip install --python research/qa/.venv/bin/python -r research/qa/environment.lock.txt
research/qa/.venv/bin/python -m pytest research/qa -q
```

## Reproduce the development results

The following command runs four inference passes and writes a separate report. It leaves the bundled recording and historical timings intact.

```sh
research/qa/.venv/bin/python research/qa/development.py > development-local.json
diff -u research/qa/development.json development-local.json
```

We used an Apple M1 Max, CPython 3.12.12, PyTorch 2.13.0 and Transformers 5.25.0. The runner checks the original dataset checksum and pins both model and tokenizer to [the same revision](https://huggingface.co/distilbert/distilbert-base-cased-distilled-squad/tree/564e9b582944a57a3e586bbb98fd6f0a4118db7f). It warms up once on the short authored example. It then keeps file order and runs Full fixed, Full dynamic, First fixed and First dynamic once each. A follow-up pass checks the intermediate answer on the 35 questions with three windows. It runs the first two windows of each question together, then compares the best span with the saved two-window replay. In `middle_prefix.exact_match_paths`, each digit records a match (1) or mismatch (0) after one, two and three windows in order.

The report omits times and benchmark text. Use the versions of [development.py](development.py), [evaluate.py](evaluate.py) and [audit.py](audit.py) from the same commit as the report.

Check the software versions and input hashes before comparing predictions. The prediction hashes cover the ordered question identifiers, context hashes, answer positions and text hashes. Small differences in floating-point scores can occur even when the selected spans agree. The two cases in `fixed_examples` use one-based question numbers. They illustrate a pattern selected after the analysis.

## Regenerate the two answer reversals

[Open Q4268](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal&question=4268&k=2) or [open Q4265](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal&question=4265&k=2) at the correct intermediate answer. Switch to three windows. The first example changes the year. The second extends the answer beyond both reference spans.

After the development run, use its environment and cached files. The exporter checks the dataset and model pins and runs just these two questions with all windows and fixed padding. Run from the repository root with a new output path.

```sh
research/qa/.venv/bin/python research/qa/export_reversals.py research/qa/.cache/dev-v1.1.json --output reversals-local.json
diff -u web/project/demo/squad/examples.json reversals-local.json
```

Both examples have three windows. The Web demo ranks their saved scores with the same selector as the QA viewer. The exact-match labels come from the Python evaluator. The six candidates, intervals and scores in this export matched a separate full-set run on the recorded environment. No new timings appear in the replay.

Only the public demo loads these [two excerpts under CC BY-SA 4.0](../../web/project/demo/squad/README.md). They are separate from the authored examples used by the local viewer.

## Reproduce the timing pilot

The published 60-run pilot used PyTorch 2.10.0 and Transformers 4.57.6. Its [archived environment and runner](pilot-environment.md) are historical records. New runs use PyTorch 2.13.0 and Transformers 5.25.0. The runner now records the immutable revision passed to both loaders directly. One repeat of all twelve workload/condition pairs in this environment reproduced the saved input hashes, predicted offsets and text hashes, annotation losses and replay counts. Both full input coverage summaries were identical. The new timings are separate from the published pilot.

Use a disposable checkout. The next commands rewrite the recording, results and audits in that checkout.

```sh
research/qa/.venv/bin/python research/qa/evaluate.py --limit 24 --repeats 5
research/qa/.venv/bin/python research/qa/summarize.py
research/qa/.venv/bin/python research/qa/export_manifest.py
research/qa/.venv/bin/python research/qa/audit.py
research/qa/.venv/bin/python research/qa/input_coverage.py
```

The [example](demo.json) contains four Run records with authored passages, stage timings and predictions. The final two commands audit the stored pilot results and tokenize all 10,570 development questions in both context settings using the cached input files.

The sample is selected uniformly without replacement from all 10,570 validation questions with Python Random seed 20261224, then restored to original order. Reconstruction groups consecutive paragraphs within each article into nonoverlapping groups of four, preserving final partial groups and joining with one newline. Every gold offset is checked against its answer string. Original and reconstructed conditions use the same question IDs and are reported separately. Synthetic results are separate again.

The CPU model uses FP32, four PyTorch threads, `eval()` and `inference_mode()`. Maximum length is 384, overlap 128, and batch size 8. All windows are generated before the first-window selection. The decoder exhaustively searches context-only spans up to 30 tokens, maximizes start-plus-end logit sum, and breaks ties by token start then end; inter-window ties use original order. EM/F1 use lowercasing, ASCII punctuation and article removal, whitespace normalization and maximum over gold answers.

Measurement includes tokenization, selection, padding, actual CPU forward passes, copying logits to lists, and decoding. Hashing, gold scoring, model/data loading and saving are excluded. Each repeat shuffles all four conditions using seed 20261224 + repeat index. A single short synthetic fixed-padding batch warms up the model. Stage spans are instrumentation within these runs, not a separate diagnostic profile. No per-question latency is inferred from batched inference.

For every retained prefix, one implementation uses `max` over scored window candidates and an independent linear scan selects the winner. This checks candidate replay, not independent model decoding. Actual first-window predictions are also compared against the first-window candidates from full inference. Padding equality is based on all unpadded input IDs, attention masks, sequence IDs and character offsets (plus question index). Public records store only hashes of model inputs.

## Limits

Each full-set configuration has one prediction pass. The five-repeat timing pilot used a shared CPU. Neither experiment establishes which implementation runs fastest on another workload. Reconstructed inputs can contain ambiguous or repeated answers. A complete annotated span can remain available even when the model selects another answer.

Intermediate prefixes in the browser have replayed predictions only. Use fresh measurements for latency. The code and authored demo text use the MIT license. The two public SQuAD examples have [separate terms](../../web/project/demo/squad/README.md). The repo excludes the full dataset and model weights.

## Licensing correction and source provenance

The original authored demo was relicensed for MIT distribution. The historical `finalize_license.py` tool applied a single license correction to the recorded runner and demo metadata. It changes no recorded metrics, candidates, timing spans, input hashes or predictions. It is specific to the archived source. Do not run it on the current runner.

For the distributed historical demo, `evidence.source_hash` and `evidence.original_measured_source_hash` identify the original source used at measurement time. `evidence.redistributed_source_hash` identifies the source now embedded and distributed. Reverting only the one license string in that distributed source must reproduce the original SHA256; the tool and tests enforce this. This historical finalizer is idempotent for this pilot artifact and rejects unrelated source changes or newly measured artifacts with a different source hash. Fresh inference using the corrected runner records its own current source hash and requires no historical finalization. Third-party model/data licensing is unaffected. The prior license identifier occurs only in the correction tool/tests as a provenance restoration instruction, not as a distribution-license claim.
