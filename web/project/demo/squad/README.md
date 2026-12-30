# SQuAD data for the answer reversal demo

Only [examples.json](examples.json) in this directory contains third-party text. It is distributed under [Creative Commons Attribution-ShareAlike 4.0 International](https://creativecommons.org/licenses/by-sa/4.0/). The profiler code and the separate, authored QA example retain their MIT license.

## Attribution

- Pranav Rajpurkar, Jian Zhang, Konstantin Lopyrev and Percy Liang. [SQuAD: 100,000+ Questions for Machine Comprehension of Text](https://aclanthology.org/D16-1264/), 2016. [SQuAD v1.1](https://rajpurkar.github.io/SQuAD-explorer/) · [Development set](https://rajpurkar.github.io/SQuAD-explorer/dataset/dev-v1.1.json)
- Wikipedia contributors, [European Union law](https://en.wikipedia.org/wiki/European_Union_law) · [Article history](https://en.wikipedia.org/w/index.php?title=European_Union_law&action=history). The passages come from the SQuAD snapshot, which may differ from the current article.

We extracted the two original questions, contexts and annotations at one-based positions 4265 and 4268. We kept the question and passage text unchanged and added offsets, model predictions, scores and exact-match labels. The dataset file includes the source checksum and model revision. See the [license terms](https://creativecommons.org/licenses/by-sa/4.0/legalcode.en) for reuse.

## Reproduce

Follow the [QA environment instructions](../../../../research/qa/README.md) with the specified Python patch version. The [export script](../../../../research/qa/export_reversals.py) uses the cached model, tokenizer and dataset. It writes just the two records. No model weights or full dataset are distributed.

[Open the demo](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal) · [Read the results](../../../../research/qa/RESULTS.md)
