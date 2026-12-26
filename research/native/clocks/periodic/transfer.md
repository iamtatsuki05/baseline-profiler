# Can the recorder skip the extra tag?

We measured two ways to reduce the cost of sending the CPU and calibration generation to the reader. Both preserve the entire counter value within its supported range. The experiment uses the original [workload](../../workload.rs) and the [small leaf](../../transport/density.rs), with separate comparisons against the same system clock and the per-CPU reader. All experimental builds use ordered RDTSCP, the same four-CPU sampler, a nominal 10 ms update period and a short initial window. All retain the tag array so the queue allocation is comparable. Byte counts below describe the primary queue's writes per transition, not the size of the mapping.

| Transfer | Bytes | What the reader receives |
| --- | ---: | --- |
| Tagged | 24 | Full tick, program counter, CPU identifier and generation |
| Packed | 16 | Full tick plus the other three fields in a single word |
| Common | 16 | Full tick and program counter |

**Packed.** The program counter is a 32-bit offset within the executable. Zero denotes a return. The remaining two fields each use 16 bits. [The encoder](lab/packed.patch) rejects zero entry offsets, out-of-range addresses, CPU identifiers and generations. It does not wrap the generation. This limits the experiment to 65,535 publications, about 11 minutes at the nominal rate. The production recorder has no such restriction.

**Common.** [The reader](lab/common.patch) selects the most recent fit from the first CPU that is published when it reads the event and has an anchor tick at or before the event tick. Stale events outside the retained history cause capture failure. The sampler still visits all CPUs to keep that part of the experiment fixed. This method assumes a counter shared across CPUs. It cannot recover the exact generation that was active in the hook. A publication between the event and its collection can affect the selected fit.

## Timing

The table uses [24 rotated rounds](data/transfer.csv) for each build, input and configuration on the Xeon Gold 6226R. Each row has its own uninstrumented median. Body and command overheads are ratios of medians relative to the plain build for that interval. **System** is the unchanged monotonic clock at f9007ab. **Tagged** is the reader from the [primary experiment](README.md#full-recording-costs). **Test** names the alternative. No trials are pooled.

| Test | Alignment | Plain body ms | System body | Tagged body | Test body | System command | Tagged command | Test command |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| packed-pilot | default | 119.799 | +44.58% | +46.63% | +75.34% | +75.63% | +83.91% | +109.73% |
| packed-pilot | 32 | 118.513 | +46.41% | +49.06% | +49.63% | +75.26% | +79.35% | +85.65% |
| common | default | 119.253 | +45.72% | +48.24% | +44.82% | +72.46% | +80.09% | +78.04% |
| common | 32 | 118.146 | +48.15% | +48.75% | +45.74% | +80.05% | +85.79% | +83.57% |
| packed | default | 119.143 | +46.23% | +49.30% | +76.76% | +69.73% | +81.87% | +109.82% |
| packed | 32 | 118.476 | +47.31% | +49.96% | +50.38% | +75.33% | +78.89% | +88.19% |

The pilot checked all fields before storing the compact word. The repeat added a check at publication as well, so that even an unused out-of-range CPU or generation is rejected. Both versions checked every event. The initial slowdown in the pilot coincided with a change in [compiled instruction placement](data/layout.csv). The loop branch targeted an address 16 bytes past a 32-byte boundary in the packed binary and an aligned address in the other three binaries. The repeat reproduced that pattern. In the **32** rows, we requested 32-byte function alignment in all four application builds, including the plain one. We confirmed each loop target with `objdump`. This flag can change other instruction locations too. It was only used for the sensitivity check.

The common variant finished the loop faster than the system clock in 14 of 24 rounds in both configurations. Its full command was faster in 9 of 24 ordinary rounds and 6 of 24 aligned rounds. These results do not support replacing the production clock.

### Small leaf

Here the queue can fill. All numbers are median body times in milliseconds.

| Test | Alignment | Plain | System | Tagged | Test |
| --- | --- | ---: | ---: | ---: | ---: |
| packed-pilot | default | 1.432 | 73.591 | 93.524 | 95.306 |
| packed-pilot | 32 | 1.401 | 73.954 | 88.132 | 94.717 |
| common | default | 1.471 | 73.982 | 90.077 | 103.089 |
| common | 32 | 1.440 | 73.054 | 90.073 | 100.920 |
| packed | default | 1.398 | 73.836 | 87.333 | 100.843 |
| packed | 32 | 1.396 | 73.706 | 87.632 | 97.577 |

Across the six configurations and two workloads, 1,152 timed commands produced 864 profiles. The single-function counts were always one million. The total including other invocations was 1,000,006 for the original loop and 1,000,004 for the small leaf. The harness checks the output, totals, interval bounds and completion before accepting a timing. Each experimental run had an update within the measured main interval.

[Migration checks](data/transfer-migration.csv) test the two follow-up variants separately. Each comparison includes the system clock and the tagged reader, with three launches per mode and 30,000 timed calls per launch. Half the calls force a CPU change inside the function. The single-thread fixture checks event IDs, completion, counts, application output, ordering and inner and outer duration bounds. All 540,000 checked durations were within their bounds. There were no observed reversals.

## What the brackets can hide

We fed exactly the same tick to the tagged CPU-specific converter and the common lookup without timing either converter. A system-clock call on either side of each counter read provided a reference interval. We tested a short initial fit and a 200 ms initial fit. Each pass pinned the calling thread to a different CPU after every 1,024 samples. CPU 0 below means the first CPU in the permitted mask. It is the source for the common fit.

| Initial window | CPU | Readings | Outside the bracket | Estimates differ | Differ by more than 1 ns | Largest difference |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10 ms | 0 | 7,680,000 | 0 | 28 | 11 | 3 ns |
| 10 ms | Other three | 23,040,000 | 0 | 14,489,689 | 8,014,532 | 8 ns |
| 200 ms | 0 | 7,680,000 | 0 | 17 | 8 | 3 ns |
| 200 ms | Other three | 23,040,000 | 0 | 14,703,552 | 8,208,376 | 8 ns |

Across [six passes](data/same-tick.csv) both estimates stayed inside every reference interval. The intervals averaged 104.66 ns wide. The estimates still differed at 29,193,286 of 61,440,000 ticks (47.5%). The largest difference was 8 ns. This is a disagreement between estimators, **not** an 8 ns error bound. Neither the reference interval nor the disagreement identifies the more accurate estimate. Many adjacent readings use the same calibration.

Even on CPU 0, the two estimates occasionally differed. The tagged path fixes its generation just before the counter read. The shared path chooses a fit when converting the reading. That choice can change across a publication. The experiment does not isolate the contribution of publication timing from differences between fitted parameters on the other CPUs.

See the [transfer procedure](lab/README.md#fewer-bytes-per-transition) and [paired diagnostic](lab/README.md#two-estimates-from-one-tick) for reproduction.
