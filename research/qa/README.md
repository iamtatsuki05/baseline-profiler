# Bounded QA evaluation

This is a real CPU inference pilot, not the full confirmatory study in the paper plan. It compares all windows/fixed padding, all windows/dynamic padding, first window/fixed padding, and first window/dynamic padding. Public demo text was authored for this experiment and is offered under the MIT license. Model weights and SQuAD excerpts are not included.

## Running the evaluation

The published 60-run pilot used PyTorch 2.10.0 and Transformers 4.57.6. Its [archived environment and runner](pilot-environment.md) are historical records. New runs use PyTorch 2.13.0 and Transformers 5.25.0. The runner now records the immutable revision passed to both loaders directly. One repeat of all twelve workload/condition pairs in this environment reproduced the saved input hashes, predicted offsets and text hashes, annotation losses and replay counts. Both full input coverage summaries were identical. The new timings are separate from the published pilot.

Use a disposable checkout for new measurements. Running these commands rewrites the example, results and audits in that checkout. The lock file records the macOS arm64 CPU environment. Other platforms may require platform-specific packages.

```sh
uv venv research/qa/.venv --python 3.12
uv pip install --python research/qa/.venv/bin/python -r research/qa/environment.lock.txt
research/qa/.venv/bin/python research/qa/evaluate.py --limit 24 --repeats 5
research/qa/.venv/bin/python -m pytest research/qa -q
research/qa/.venv/bin/python research/qa/summarize.py
research/qa/.venv/bin/python research/qa/export_manifest.py
research/qa/.venv/bin/python research/qa/audit.py
research/qa/.venv/bin/python research/qa/input_coverage.py
```

The model and tokenizer use the pinned revision `564e9b582944a57a3e586bbb98fd6f0a4118db7f`. The first invocation downloads the public model and SQuAD validation data into the ignored `.cache` directory. Do not publish that directory or `.venv`. Downloads are not in measured time. `demo.json` is a four-element array of real Run records ready for local UI import. It contains only authored synthetic text; `results.json`, `summary.json`, and `table.md` contain aggregate scores and identifiers without SQuAD text. Run names identify each condition. `evidence` stores input fingerprints, source hash, predictions as offsets and hashes, and replay check counts.

The last two commands use cached inputs. The first audits the pilot predictions. The second writes `coverage.json` by tokenizing all 10,570 validation questions in both context settings without running the model.

The sample is selected uniformly without replacement from all 10,570 validation questions with Python Random seed 20261224, then restored to original order. Reconstruction groups consecutive paragraphs within each article into nonoverlapping groups of four, preserving final partial groups and joining with one newline. Every gold offset is checked against its answer string. Original and reconstructed conditions use the same question IDs and are reported separately. Synthetic results are separate again.

The CPU model uses FP32, four PyTorch threads, `eval()` and `inference_mode()`. Maximum length is 384, overlap 128, and batch size 8. All windows are generated before the first-window selection. The decoder exhaustively searches context-only spans up to 30 tokens, maximizes start-plus-end logit sum, and breaks ties by token start then end; inter-window ties use original order. EM/F1 use lowercasing, ASCII punctuation and article removal, whitespace normalization and maximum over gold answers.

Measurement includes tokenization, selection, padding, actual CPU forward passes, copying logits to lists, and decoding. Hashing, gold scoring, model/data loading and saving are excluded. Each repeat shuffles all four conditions using seed 20261224 + repeat index. A single short synthetic fixed-padding batch warms up the model. Stage spans are instrumentation within these runs, not a separate diagnostic profile. No per-question latency is inferred from batched inference.

For every retained prefix, one implementation uses `max` over scored window candidates and an independent linear scan selects the winner. This checks candidate replay, not independent model decoding. Actual first-window predictions are also compared against the first-window candidates from full inference. Padding equality is based on all unpadded input IDs, attention masks, sequence IDs and character offsets (plus question index). Public records store only hashes of model inputs.

## Limitations

Only 24 validation questions and five repeats are used; the plan calls for the complete set and a frozen repetition count (initially 20). Batch size is 8 rather than planned 16. This is exploratory and cannot establish a speed winner or statistical confidence. The workstation was shared (Apple M1 Max, 10 logical CPUs; observed load averages approximately 5, 7, 7). No tuning, separate diagnostic run, recording-overhead comparison, peak-memory measurement, MPS/GPU experiment, independent decoder, fault-injection suite, third-party usability study, or held-out confirmation has been completed. Input retention occurs through Python lists for these small samples and is not validated for full-set memory use. Coverage means complete gold character-span inclusion and does not imply the model can answer. Reconstruction may create ambiguity and is not an original SQuAD benchmark score.

`demo.json` includes measured full/first runs. Other prefix counts have replayed predictions only: no interpolated or estimated latency. Timing values must be presented as observations; first-window runs perform different work.

## Licensing correction and source provenance

The original authored demo was relicensed for MIT distribution. The historical `finalize_license.py` tool applied a single license correction to the recorded runner and demo metadata. It changes no recorded metrics, candidates, timing spans, input hashes or predictions. It is specific to the archived source. Do not run it on the current runner.

For the distributed historical demo, `evidence.source_hash` and `evidence.original_measured_source_hash` identify the original source used at measurement time. `evidence.redistributed_source_hash` identifies the source now embedded and distributed. Reverting only the one license string in that distributed source must reproduce the original SHA256; the tool and tests enforce this. This historical finalizer is idempotent for this pilot artifact and rejects unrelated source changes or newly measured artifacts with a different source hash. Fresh inference using the corrected runner records its own current source hash and requires no historical finalization. Third-party model/data licensing is unaffected. The prior license identifier occurs only in the correction tool/tests as a provenance restoration instruction, not as a distribution-license claim.
