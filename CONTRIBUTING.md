# Contributing

Keep each change focused on a reproducible behavior, and include the check that demonstrates it. For a bug report, include the command, expected result, observed result, platform, and tool versions. Use a small synthetic record instead of private profiles or source code.

## Propose a change

Branch from the latest `main` and open a pull request for one independently testable change. Keep its implementation, fixtures and user-facing instructions together. Split unrelated changes, and merge prerequisite pull requests before the work that needs them. Use the pull request template to describe the behavior, checks and remaining limits.

Wait for CI on the current head and resolve review findings before merging through GitHub. Avoid direct pushes to `main`. A merge updates the website and checks the Python distributions. Publishing a package is a separate manual step.

## Build from source

From the repository root, run `make build` to install locked viewer dependencies and build `target/release/prof`. Use `make build-web` for the viewer alone.

| Task | Tools |
| --- | --- |
| Build the CLI | Make, Cargo with Rust 1.100.1, Bun 1.5.0 |
| Run checks | rustfmt, Clippy, Python 3.13, uv and Node.js 24 for Vitest |
| Check browser flows | Playwright Chromium |

Run `./target/release/prof serve --data-dir .prof` for a local workspace. For Windows, follow the [PowerShell guide](docs/windows.md).

## Rust SDK

The recorder in `crates/baseline-profiler` and the optional macros in `crates/baseline-profiler-macros` are independent Cargo packages. Run `make check-sdk` to check both packages and the `examples/rust-tasks` consumer without building the browser. For a preflight, run `cargo package --list` and `cargo publish --dry-run --locked` inside each crate with a clean working tree. Inspect the packaged sources and test a separate consumer before any release. The base `prof` package stays private. The Python release workflow does not publish Rust crates.

## Run checks

`make lint` checks the code without rewriting sources. It installs locked web dependencies and builds the viewer for the Rust CLI. `make format` writes formatting changes and sorts Python imports. Review the diff before committing.

```sh
make docs-install
make check
```

Install the documentation dependencies once in `.venv-docs`. Repeat `make check` after edits. It includes lint, unit tests, the production and offline viewers, and strict documentation checks.

| Area | Static checks | Tests and checks |
| --- | --- | --- |
| Python | `make lint-python` | `make check-python` |
| Viewer | `make lint-web` | `make check-web` |
| Rust CLI and SDK | `make lint-rust` | `make check-rust` |
| Rust SDK only | `make lint-sdk` | `make check-sdk` |

- Python uses pinned Ruff via `uvx` for the package, scripts, demos and research code.
- Web checks run Oxlint, strict TypeScript and Prettier. Use `make format-web`, `make format-python` or `make format-rust` to format one area.
- Rust checks run rustfmt and Clippy with warnings denied. Standalone research sources also pass through rustfmt.

CI runs `make lint-ci` with actionlint and ShellCheck. Install both tools to check workflow and shell changes locally. GitHub Actions caches Rust dependencies separately on Linux and Windows. Pull requests can restore these caches. Only successful jobs on pushes to `main` can save them.

CI also exercises the research fixtures and runs browser tests against the CLI on Linux and Windows. To run the browser suites locally after `make check`, build the debug CLI and install the Chromium headless shell if needed.

```sh
cargo build --locked
cd web
bunx playwright install --only-shell chromium
bun run browser
bun run test:workspace
```

Keep test fixtures small and redistributable. Test missing data, invalid input, and failure paths when they affect the behavior you change. Do not turn an unavailable hardware test into a passing hardware claim.

### Updating Zod

Bun applies [Zod #6729](https://github.com/colinhacks/zod/pull/6729) to two comments in Zod 4.6.7. The embedded viewer, offline viewer and Pages builds fail on invalid Rollup annotations.

When upgrading to a release with the fix, remove the patch and its `patchedDependencies` entry, regenerate `web/bun.lock` and run `make check-web pages`.

## Write documentation

Use English for code-facing documentation. Keep `README.ja.md` and `docs/quickstart.ja.md` aligned with their English counterparts when changing the introduction or first-run steps.

Put setup instructions in the quick start, tasks in the relevant guide, data contracts in reference pages, and design rationale in the architecture page. Describe current behavior in guides. Put proposed behavior in the roadmap.

Give each page one title. Keep heading levels in order and label fenced code blocks. In guides, start fences at the left margin so MkDocs renders them. Relative links keep the project site under `/baseline-profiler/`.

`make docs` checks repository Markdown, builds the site and checks rendered links and anchors. The pull request template and generated QA table are fragments. Their links are checked without requiring page titles.

```sh
make docs
make docs-serve
```

Open `http://127.0.0.1:8000`. Check the rendered page, code blocks, tables, and links before submitting a documentation change. The preview server listens on loopback.

## Change data contracts deliberately

Update producers, Rust readers, browser readers, fixtures, and documentation together when changing a record. Keep numeric IDs and text offsets consistent across languages. Question-answering offsets count Unicode code points, not UTF-8 bytes or UTF-16 units.

A public snapshot must not acquire private fields through a serializer change. Include tests for field exclusion and project-scoped access when changing imports, shares, or API responses. Use a temporary workspace for migration tests.

## Report performance results

Record the workload, versions, hardware, measurement boundary, repetitions, and missing observations. Separate the cost of the program from capture and serialization overhead. Compare runs that do the same required work, and report quality changes separately.

Synthetic demos, small exploratory measurements, and full evaluations have different purposes. Label each result accordingly. Do not describe a planned test or an untested platform as validated.

## Project page and distribution checks

`make pages` assembles the Vite landing page, recorded demo, offline HTML and MkDocs output in `pages/`. With Playwright Chromium installed, run `cd web && bun run test:pages` to exercise the site under the GitHub Pages project path. See [site sources](web/project/README.md) for the recorded fixtures.

`make dist` builds the SDK and CLI wheel from the source archive and checks it in a fresh environment. See [release preparation](docs/releasing.md) for the platform builds. Before proposing a dependency change, regenerate the bundled license notices with `python3 scripts/collect-licenses.py` and review the diff.
