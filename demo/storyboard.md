# Rehearsal storyboard for the silent UI capture

Target: approximately 120 seconds, silent, English captions, actual application interaction.

1. Overview: “A faster run can hide a smaller input. Inspect the evidence before accepting the gain.” Show actual imported run metrics, no causal claim.
2. Compare: “These recorded runs process the same questions, but not the same number of windows.” Contrast all-window and first-window variants.
3. QA: “This redistributable synthetic example puts the annotated answer in a later window.” Select synthetic-late; identify measured model-derived candidates.
4. K=1: “With only the first window, the annotated answer is outside the retained input.” Focus annotated passage; outcomes remain visible.
5. K=2: “Restore another window: the replayed answer changes, but the annotation is still missing.” Actually move retained-window control.
6. K=3: “The third window restores Mira Chen and reproduces the full-window prediction.” Actually move control; capture paper figure without video caption.
7. Evidence: “Replay selects among frozen scores. It does not rerun inference or estimate intermediate latency.” Open candidate table.
8. Source: “Follow a recorded stage to its captured source location.” Open real source, only when source body is present.
9. Agent: “The same recorded evidence is available through the local interface.” Show actual app's agent/API instructions; no fabricated agent response.
10. Close: “Baseline Profiler connects timing, input coverage, predictions, and code.” Return to QA full-window state.

Captions may be tightened to match the implemented view. Every substantive claim must match the loaded artifacts.
