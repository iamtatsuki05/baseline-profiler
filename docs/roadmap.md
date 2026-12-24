# Roadmap

This page describes development goals. It is not a support matrix, a release schedule, or a report of completed experiments. The command guides describe the available interfaces.

## Comparable performance results

A useful comparison needs more than two timing values. Planned work includes immutable comparison records that bind repeated runs, input checks, prediction checks, measurement rules, and the versions of those rules.

The intended result distinguishes a measured gain from an incompatible workload, insufficient evidence, and an inconclusive timing difference. A faster run that omits required input must retain its observed timing without becoming evidence for an equivalent-work speedup.

## Capture quality and cost

Capture modes need separate evaluations for Python work, waiting, and long native calls. The evaluation must measure coverage, missing observations, recorder overhead, output preservation, and failure behavior on each supported environment.

Planned work includes broader interpreter coverage, bounded storage for long captures, and clearer reporting of missing intervals. A target overhead is not a measured property of the current recorder.

## System measurements

Broader device support needs validation against independent readings on real hardware. Priorities include device identity, multi-GPU assignments, unavailable sensors, and alignment with process events.

A simulated series cannot validate a physical GPU's utilization, temperature, power, or memory counters. Each device path needs its own evidence before it is advertised as supported.

## Question-answering evidence

The question-answering workflow is intended to show how input coverage and predictions change when a candidate processes fewer windows. Saved scores support inspection of window prefixes without model inference.

Further evaluation needs fixed data and model versions, independent checks of saved candidates and character offsets, repeated timing measurements, and results separated by workload. Synthetic examples remain distinct from model and dataset benchmarks.

Input coverage does not prove that a model can answer a question. An annotated span can be covered while token boundaries or missing context still prevent the expected answer.

## Distribution and remote workflows

Future packaging work includes clean-environment installation checks, explicit compatibility matrices, and offline artifacts with tested source and data boundaries. Remote workflows need the same operation and privacy rules as local use.

Automated external notifications and agent-triggered actions need explicit configuration and tested failure behavior before they become part of a routine workflow.
