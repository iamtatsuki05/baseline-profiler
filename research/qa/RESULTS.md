# What changed when the model read less text?

Keeping just the first window cost DistilBERT 17 correct answers across 10,570 SQuAD v1.1 development questions. The net count hides changes in both directions. **26 answers became wrong and 9 became correct.** For 14 of those 35 questions, the first window still contained an annotated answer.

[Run the study](README.md#reproduce-the-development-results) · [Development results](development.json) · [Try the two-question demo](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=qa)

## Predictions on the original passages

We ran each configuration once in file order. Full uses every window. First uses the first window of each question. Fixed padding extends each input to 384 tokens. Dynamic padding uses the longest input in its batch.

| Windows | Padding | Inputs | Unpadded tokens | Padding tokens | Exact match (%) | F1 (%) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Full | Fixed | 10,822 | 1,956,801 | 2,198,847 | 79.64 | 87.02 |
| Full | Dynamic | 10,822 | 1,956,801 | 428,275 | 79.64 | 87.02 |
| First | Fixed | 10,570 | 1,896,641 | 2,162,239 | 79.48 | 86.83 |
| First | Dynamic | 10,570 | 1,896,641 | 393,379 | 79.48 | 86.83 |

Under Full, dynamic padding removed 80.5% of the padding tokens. Within each window policy, the unpadded input hashes, answer strings and offsets agreed across padding policies. Agreement on a prediction does not require identical scores. These passes check predictions and input counts. They do not establish a runtime improvement.

## Why the aggregate score hides changes

An annotation is retained if one window contains an entire annotated answer span. Exact match compares the normalized prediction with the reference strings. The same string can occur at a different position.

| Input after switching from Full to First | Questions | Correct in both | Correct to wrong | Wrong to correct | Wrong in both |
| --- | ---: | ---: | ---: | ---: | ---: |
| Already one window | 10,353 | 8,255 | 0 | 0 | 2,098 |
| Multiple windows, annotation retained | 186 | 137 | 5 | 9 | 35 |
| Multiple windows, all annotations lost | 31 | 0 | 21 | 0 | 10 |
| Total | 10,570 | 8,392 | 26 | 9 | 2,143 |

First removed 252 windows across 217 questions. It changed the predicted interval on 55 questions and the answer string on 54. The table counts each question once. Both padding policies gave the same counts.

### A tie on two questions

Questions 254 and 266 in file order share a passage and the same windows, `[0, 1786)` and `[1163, 2060)`. Both questions have an annotated answer fully inside the first window. We chose this pair after inspecting the results to show how two runs can each score one out of two.

| Question | Full prediction | First prediction |
| --- | --- | --- |
| 254 | `[1404, 1422)` correct | `[442, 456)` wrong |
| 266 | `[1640, 1653)` wrong | `[179, 187)` correct |

Both winning spans from the second window also lie inside the first. Removing that window removes its candidate and score even when the text remains in view. See `fixed_examples` in [development.json](development.json) for the offsets and scores. Positions count Unicode code points, with the end excluded.

## Replay checks

- `replay_mismatches` compares two ways to rank recorded candidates. A linear scan and the main selector agreed on all 42,784 prefixes across the four passes. Only 504 prefixes contain more than one window.
- `first_replay_mismatches` compares the saved first-window candidate under Full with a separate First inference. Their predicted intervals agreed on all 10,570 questions under each padding policy.

In dynamic batches, 812 first-window scores differed between runs even though the selected intervals matched. Fixed batches produced no such differences.

### What a comparison of the endpoints misses

Exactly 35 questions required three windows. For each, we ran just its first two windows together as a new batch and independently scored all valid spans up to 30 tokens using a matrix of start and end logits. All 35 winning intervals matched the two-window replay from Full with fixed padding. This follow-up tests the intermediate choice. It does not time intermediate prefixes.

| Correct after one, two and three windows | Questions |
| --- | ---: |
| Yes, yes, yes | 18 |
| No, no, no | 7 |
| No, yes, yes | 7 |
| No, no, yes | 1 |
| No, yes, no | 2 |

On two questions the first and final answers were both wrong, yet the two-window answer was correct. That reversal is invisible when comparing only Full and First. These 35 three-window questions and the 35 changes in correctness reported above count different groups.

Try the two reversals in the public demo. The numbers identify questions in the original file, starting at one.

| Question | One window | Two windows | Three windows |
| --- | --- | --- | --- |
| [4268 · Year](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal&question=4268&k=1) | Case name | 2003, correct | 2009, wrong |
| [4265 · Span](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal&question=4265&k=1) | Case name | 9 characters, correct | 94 characters, wrong |

For Q4268, the second window already includes both years. The third window contributes a candidate scoring 22.1392, above the earlier 21.3680. In Q4265 both predictions begin at character 2,366. The longer prediction ends at 2,460, beyond both annotated spans. The scores are sums of logits. They are not probabilities.

[Reproduce the two examples](README.md#regenerate-the-two-answer-reversals) · [Data credits](../../web/project/demo/squad/README.md)

## Separate timing pilot

The [pilot table](table.md) reports medians and ranges over five repetitions of four configurations on each of three workloads. The 60 timed runs used a different software environment and shared CPU. Keep their times separate from the development predictions above and from the browser example.

- **24 original passages.** All questions fit one window. Dynamic padding reduced padding from 5,273 to 2,561 tokens. Exact match stayed at 83.33% and F1 at 86.34%.
- **24 reconstructed passages.** We joined up to four neighboring paragraphs for the same questions. First retained 24 of 59 windows. Of the ten questions that lost all annotated spans, five became wrong, four stayed wrong and one remained correct at another occurrence of the same string. One other answer became correct. Exact match fell from 79.17% to 62.50%. This stress test changes the original passages.
- **Two authored questions.** First retained two of four windows and lost one correct answer. The [browser recording](demo.json) uses the same authored text in a separate run.

The two selectors also agreed on all 1,370 pilot prefixes, including 370 longer than one window. The [audit](audit.json) checks repeated predictions against regenerated inputs. [Results](results.json), [summary](summary.json) and the [reconstruction manifest](reconstruction-manifest.json) preserve the historical evidence. An earlier three-repeat attempt failed during aggregation. It contributes no observations to these results.

The [tokenizer audit](coverage.json) independently checks both sets of 10,570 inputs. Grouping paragraphs produced 28,216 windows. First removed every annotation on 3,865 reconstructed examples. Only the 24-question pilot has model predictions on reconstructed passages.
