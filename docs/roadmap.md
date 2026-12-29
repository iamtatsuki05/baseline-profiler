# Roadmap

The guides describe current behavior. These questions remain open. No release date is set.

## Comparable performance results

[Verification](agent.md#handoff-next-and-verify) checks fixed pairs against a saved policy. Evaluate how reliably independent evidence can establish equivalent inputs and outputs across real workloads. Preserve the measured time even when an input mismatch disqualifies a speedup.

## Capture quality and cost

[Python and GPU measurements](performance.md) and the
[native studies](rust.md#timing-and-benchmark-references) show how
overhead varies by workload. Reduce per-call cost while checking
output, call counts, timing and memory on each supported platform.

## System measurements

[Multi-GPU checks](performance.md#device-readings) covered device
assignments and recovery after a failed query. Compare temperature,
power and utilization against independent measurements on more devices.

## Question-answering evidence

Repeat timings under fixed model and data versions. Independently verify saved candidates, character offsets and predictions for each workload. An annotated answer can fall inside a retained window and still be unanswerable. Keep [synthetic replay](web.md#compare-recorded-answers) separate from dataset results.

## Distribution and remote workflows

Extend [installation checks](releasing.md) across more platforms. Test offline and remote workflows against the same privacy and access rules. Exercise failures before enabling unattended notifications or agent-triggered actions.
