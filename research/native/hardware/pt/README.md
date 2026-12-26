# Intel Processor Trace and explicit boundary times

**We recovered the complete test path from synthetic packets. We could not measure hardware recording speed.** All three Linux machines advertised Intel Processor Trace (PT). Their kernels denied user-space recording of the child process. No machine setting was changed. The [hardware checks](data/access.csv) and [offline checks](data/offline.json) have different scopes.

The production recorder continues to take an operating-system timestamp at every instrumented entry and return. These diagnostics only operate on the fixed Rust fixture in this directory.

## Why a complete path can still lack times

Intel PT describes control flow in compressed packets. A decoder needs the corresponding executable to recover direct branches. A time-stamp counter (TSC) packet anchors time. A Mini Time Counter (MTC) packet adds timing information. A cycle count (CYC) packet can accompany another packet. Even the smallest cycle threshold does not require a packet for each entry and return. [Linux perf describes this limitation](https://github.com/torvalds/linux/blob/v6.8/tools/perf/Documentation/perf-intel-pt.txt). [Intel's decoder](https://github.com/intel/libipt/blob/v2.0.6/libipt/include/intel-pt.h.in) reports the time at the preceding timing packet.

[The packet experiment](packet_time.c) supplies the decoder with a small, fixed x86-64 instruction image. It never executes the image. Two calls to an outer function each make one nested call and return. The decoder checked all 11 instructions, including the eight boundaries, in every stream. The cases differ in the way they encode returns and in whether they include cycle counts. One initial TSC value is common to all four. In the CYC cases the nominal and core/bus ratios are equal.

| Return encoding | CYC | Bytes | Boundaries | Distinct decoder times |
| --- | --- | ---: | ---: | ---: |
| Explicit target packets (TIP) | Off | 82 | 8 | 1 |
| Compressed returns (TNT) | Off | 47 | 8 | 1 |
| Explicit target packets (TIP) | On | 91 | 8 | 5 |
| Compressed returns (TNT) | On | 54 | 8 | 3 |

[All 32 decoder readings](data/packet_time.csv) came from libipt 2.0.6. No MTC or CYC losses were reported. The packet schedule is synthetic. This demonstrates ambiguity under a permitted packet schedule. It does not establish the frequency of repeated times in physical traces or a lower bound on hardware overhead.

## Recording on a suitably configured machine

Use a full checkout on Linux x86-64 GNU with Rust 1.100.1, Python 3.9 or newer, GNU binutils and perf with Intel PT support. From the repository root, run the two probes separately. Neither accepts an executable, process ID or arbitrary recording flags. They use a private temporary directory, request only user events of a newly launched fixture and remove the temporary data on exit.

```sh
python3 research/native/hardware/pt/check.py
python3 research/native/hardware/pt/stamped.py --transport ptwrite
```

Commands return JSON and exit with 0 for a passed check, 2 for an unavailable prerequisite or denied recording, and 1 for a failed check. A blocked result is not an empty successful recording. Inspect `physical_trace` before interpreting a pass. An unexpected decoder format, nonempty decoder error output or missing event fails the check. These probes neither attach to other programs nor request elevated privileges.

### Branch recording

[check.py](check.py) uses `perf record -e intel_pt//u` and decodes calls, returns and errors with `--itrace=cre --show-lost-events -F hw:ip,addr,flags`. Restricting the fields to hardware events matters because the parent PT event may lack an address field. The check verifies all seven calls and seven returns in the [fixture](fixture.rs), including direct, indirect and recursive calls. It compares function entry addresses, actual call and return instructions, and the return address immediately after each call. An interruption inside the checked region is a failed trial. Startup and teardown outside the region are excluded.

### Timestamped recording

[stamped.py](stamped.py) compiles the [Rust hooks](marker.rs) separately from the target. LLVM inserts them at function entry and exit. They issue two PTWRITE instructions for each transition. The first word has bit 63 set and holds the entry site or zero for a return. The second holds a checked nonnegative `CLOCK_MONOTONIC` reading in nanoseconds. The hook aborts on an unrepresentable address or time. The program is single-threaded, without signal handlers. Two words are not an indivisible event on an arbitrary concurrent or reentrant program.

Branch tracing is disabled for this path. The driver requests `intel_pt/branch=0,ptw=1,fup_on_ptw=0/u` and reads the payloads with `--itrace=ew --show-lost-events -F synth`. It requires PTWRITE capability and compares the resulting transition count with the control. A timestamp carried in a payload comes from the software clock. PTWRITE changes the transport, not the price of reading that clock.

[Independent readings](brackets.rs) surround 64 calls to a wrapper. Each entry must fall between the caller's first reading and the first reading inside the wrapper. The return must fall between the last reading inside and the caller's last reading. All 14 inner transitions must lie inside the inner interval. The check also validates the sequence, nesting, monotonicity and output. It does not establish that every timestamp equals a simultaneous independent clock reading.

Both probes first inspect the regular little-endian [perf.data v2 records](pt_records.py) for loss, throttle, AUX flags, truncated buffers and missing payloads. They reject compressed files. This is a consistency check on a fixed workload. It cannot prove complete execution history for arbitrary source code.

## Reproduce without recording privileges

The following commands do not open performance events. The control sends the two software words through a pipe. The second check uses the installed perf decoder with [synthetic perf.data streams](offline.py). It derives branch targets from the compiled fixture, encodes the known recursion outcomes and checks the real decoder output. For the timestamped case it wraps the control's words in synthetic PTWRITE packets and checks that the decoder returns the identical values.

```sh
cd research/native/hardware/pt
python3 -B -m unittest discover
python3 -B stamped.py --transport control
python3 -B offline.py
```

The synthetic perf test requires GNU readelf and perf. It was checked with perf 6.8.12. It depends on the instruction shape produced by the specified toolchain. The control needs neither perf nor libipt. With the libipt development headers and C compiler available, run two additional checks against Intel's public C API.

```sh
python3 -B stamped.py --transport synthetic
tmp=$(mktemp -d)
cc -std=c11 -O2 -Wall -Wextra -Werror packet_time.c -lipt -o "$tmp/packet-test"
"$tmp/packet-test"
```

The [payload check](ptw_roundtrip.c) encoded and decoded 2,064 words from 1,032 actual hook transitions. The fixture contains 1,024 transitions in its named regions, plus eight outside them on this toolchain. The software clock checks found no reversals or out-of-bracket events. Neither offline path measures physical packet production, buffer pressure, decode completeness under load or target slowdown.

## Sources

- [Intel libipt guide](https://github.com/intel/libipt/blob/master/doc/howto_libipt.md) covers return compression and time queries.
- [Linux perf Intel PT](https://github.com/torvalds/linux/blob/v6.8/tools/perf/Documentation/perf-intel-pt.txt) defines PTWRITE, the branch filter and timing limitations.
- [perf script output](https://github.com/torvalds/linux/blob/v6.8/tools/perf/builtin-script.c) defines branch flags and the printed payload.
- [perf.data](https://github.com/torvalds/linux/blob/v6.8/tools/perf/Documentation/perf.data-file-format.txt), [event layouts](https://github.com/torvalds/linux/blob/v6.8/tools/lib/perf/include/perf/event.h) and [AUX flags](https://github.com/torvalds/linux/blob/v6.8/include/uapi/linux/perf_event.h) define the event container and loss indicators.
