# Baseline Profiler 0.1.0

Unpublished release preview.

The 0.1.0 preview packages the Rust `prof` command, Python and Cargo capture, and a local browser viewer. [Explore an example](https://iamtatsuki05.github.io/baseline-profiler/demo/) without an account or model download.

## Follow a slow call

```sh
prof --trace python --output run.json app.py
prof view --input run.json
prof hotspots --input run.json --limit 5 --json
```

The timeline shows nested Python calls. Select one to see its call site, jump to a recorded definition and inspect system measurements from the same period. The default `prof python` samples stacks. Add `@profile`, `span`, `argument` and `metric` to focus on particular regions and record comparison data.

For Rust, run `prof cargo run --release` in a supported project. See [Rust recording](rust.md) for toolchain requirements, dependency coverage and the optional async SDK.

## Compare the work behind a result

- Compare typed arguments and measured values across recorded runs. Use the bundled examples to investigate a batch report, a loopback web API or extractive question answering.
- Check whether the same input reached a model. The QA example replays saved candidate scores without running inference again.
- Pass a comparison to an agent with `handoff`, inspect the remaining evidence budget with `next`, then check paired measurements with `verify`.
- Organize projects and groups in a private SQLite workspace. Expiring read-only links contain only selected fields. They exclude captured code and profiles.

## Installation and upgrades

The package name is `baseline-profiler`. Wheels require Python 3.9 or later. Source package builds require Python 3.10 or later. Binary targets are Linux x86-64 (glibc 2.28+) and macOS on Apple silicon. Until publication, use the [source quick start](quickstart.md) or [build a wheel](releasing.md).

If you used the earlier workspace prototype, [back up and migrate the stopped workspace](web.md#storage-upgrades) before starting this version. Developers building the frontend should use Bun and the committed `web/bun.lock`.

## Measurement and privacy

- Sampling can miss long native calls while the interpreter lock is held. Gaps do not establish idle time. Trace mode adds overhead. Its timeline is bounded, while whole-run summaries retain completed call totals. Use separate unprofiled measurements to evaluate speed.
- NVIDIA counters have fixture coverage. Verification on multi-GPU hardware and a general overhead target are still outstanding.
- Captures can include code. Pass `--no-source` before the script path to omit source bodies. Review names, arguments and metrics before sharing.
