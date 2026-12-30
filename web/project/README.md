# Project page

Run `make docs-install` once, then `make pages` at the repository root. To preview the deployed paths, run `cd web && bun --bun vite preview --outDir ../pages --base /baseline-profiler/`. The project page and sample viewer are a separate Vite build. Neither is embedded into the workspace binary.

The example data was recorded with the release build of `prof` on CPython 3.13, without system counters. Capture in a fresh directory or choose unused output paths.

```sh
prof --trace python --no-system --output report.json python/examples/report.py
prof --trace python --no-system --output standard.json python/examples/web_api.py
prof --trace python --no-system --output compact.json python/examples/web_api.py --compact
```

The stored examples remove `capture_finished_unix_ms` and replace thread IDs by their one-based order of first observation. The two API runs use the labels `JSON · default` and `JSON · compact` in that order. Durations, arguments, content and metrics are unchanged. The original QA recording uses authored passages in `research/qa/demo.json`.

After changing a workload, check its embedded source and the displayed examples before replacing a recording. Use `bun run test:pages --preview` in `web/` to regenerate the README preview from a local build with Playwright Chromium installed.

The Rust example in `rust.json` is the unmodified output of `cargo run --release --locked --manifest-path examples/rust-tasks/Cargo.toml` run in an empty output directory with the manifest path adjusted to the checkout. It contains the source of the example program, five tracked futures, and the events observed in that particular execution. The project page checks the recorded source against the example.

The [reversal examples](demo/squad/README.md) are a separate CC BY-SA 4.0 data asset. The public demo requests it only for `?sample=reversal`. Keep its imports in `web/project/demo`, outside the CLI and offline builds.
