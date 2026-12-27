# Roadmap

The guides describe current behavior. These questions remain open. No release date is set.

## Comparable performance results

[Verification](agent.md#handoff-next-and-verify) checks fixed pairs against a saved policy. Evaluate how reliably independent evidence can establish equivalent inputs and outputs across real workloads. Preserve the measured time even when an input mismatch disqualifies a speedup.

## Capture quality and cost

Measure coverage, missing calls, memory, output preservation and failure behavior across interpreters, operating systems and workloads. Include long native calls, waits and long recordings. [Existing benchmarks](rust.md#timing-and-benchmark-references) do not establish a general overhead bound.

## System measurements

Validate device IDs, GPU assignments, temperatures, power and utilization against independent physical readings. Check unavailable sensors and timestamp alignment on multi-GPU servers.

## Question-answering evidence

Repeat timings under fixed model and data versions. Independently verify saved candidates, character offsets and predictions for each workload. An annotated answer can fall inside a retained window and still be unanswerable. Keep [synthetic replay](web.md#compare-recorded-answers) separate from dataset results.

## Distribution and remote workflows

Extend [installation checks](releasing.md) across more platforms. Test offline and remote workflows against the same privacy and access rules. Exercise failures before enabling unattended notifications or agent-triggered actions.
