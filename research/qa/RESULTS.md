# Pilot observations

Five randomized repetitions completed for each of four conditions on each of three separately reported datasets (60 measured runs). Execution completed without inference errors. A prior three-repeat exploratory attempt failed during aggregation because the baseline profile was removed before comparison; that bug was corrected before this final five-repeat run. Those failed/partial measurements are not in the final artifact.

- Original SQuAD subset: 24/24 questions have a single window. All conditions give EM 83.33 and F1 86.34. Dynamic padding reduces padding from 5,273 to 2,561 tokens with identical unpadded model input and predictions. This small sample contains no natural multiwindow counterexample.
- Four-paragraph reconstruction of the same 24 questions: full evaluation uses 59 windows; first-only uses 24. First-only loses all annotated answer spans for 10/24 questions and changes predicted offsets for 11/24 and raw answer text for 10/24. EM changes from 79.17 to 62.50 and F1 from 84.77 to 63.33. Reconstruction is a stress test, not an original SQuAD score.
- Authored synthetic set: 2 questions, 4 full windows versus 2 first windows. First-only loses annotations for 1/2 and changes 1/2 predictions. EM/F1 changes from 100 to 50. The public demo contains actual model outputs and stage measurements on these two questions in a separate pre-study run.
- Fixed versus dynamic padding preserves all input fingerprints and predictions within each window policy. Reconstructed full runs have exactly the same 2,437 padding tokens under both padding modes. Their timing differences therefore do not demonstrate a padding optimization. Shared-machine timing varies substantially; report all timings descriptively, without a speed-winner claim.
- Independent linear replay agrees with the main candidate selector at all 1,370 checked prefixes across all conditions/repetitions. This is a recorded-candidate selection check, not an independent neural decoder or new inference. The actual first-window candidates agree in answer position with the full-run first-window candidates for all compared questions and conditions; no claim about bit-identical logits is made.

See `table.md` for five-repeat medians and ranges. `summary.json` provides input equality, prediction changes (summed across repetitions), per-repetition annotation losses, padding counts and replay denominators. `results.json` preserves all per-run measurements, hashes and predicted offsets. The 24-row `reconstruction-manifest.json` maps original and reconstructed offsets to article/paragraph indices without including passages.

Final `results.json` SHA256: `53f6e2fb374ac72764feb258fe2ee69711e32a5c9ac38a9db822ace4fbaadbf7`.

These exploratory results do not complete the planned study. Missing work includes full validation-set inference, independent decoding, separate diagnostic measurement, tracing overhead and peak memory, fault injection, unseen reference failures, and third-party evaluation. No inferential confidence interval or acceptance verdict is reported.

## Per-question audit

Run `research/qa/.venv/bin/python research/qa/audit.py` after reproducing the pilot. This needs the evaluation's cached SQuAD and tokenizer. It reads the stored results and does not run the model. See `audit.json` for full counts.

In the reconstructed set, restricting inference to the first window removed every annotated occurrence for 10 of the 24 questions. Five of those answers changed from correct to wrong, four were already wrong and one remained correct through another occurrence of the same string. Of the 14 with an annotation still present, one answer became correct and 13 remained correct. Predicted offsets changed on 11 questions and raw answer strings changed on 10. These counts agree across both padding modes and all five repetitions. They describe the same 24 questions each time.

## Input coverage across the validation set

With all windows available, at least one annotated answer fits inside a window for each of the 10,570 questions in both settings. In the original contexts, 217 questions use multiple windows (10,822 windows total). Keeping only the first window excludes every annotated occurrence for 31 questions (0.29%). After grouping consecutive paragraphs in blocks of up to four, 9,943 questions use multiple windows (28,216 windows total) and the same restriction excludes every annotation for 3,865 questions (36.57%). This tokenizer-only audit measures the availability of annotated spans. The model was evaluated on the pilot subset only. See [coverage.json](coverage.json) for counts and the pinned tokenizer revision.
