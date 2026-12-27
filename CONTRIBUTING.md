# Contributing

Keep each change focused on a reproducible behavior, and include the check that demonstrates it. For a bug report, include the command, expected result, observed result, platform, and tool versions. Use a small synthetic record instead of private profiles or source code.

## Propose a change

Branch from the latest `main` and open a pull request for one independently testable change. Keep its implementation, fixtures and user-facing instructions together. Split unrelated changes, and merge prerequisite pull requests before the work that needs them. Use the pull request template to describe the behavior, checks and remaining limits.

Wait for CI on the current head and resolve review findings before merging through GitHub. Avoid direct pushes to `main`. A merge updates the website and checks the Python distributions. Publishing a package is a separate manual step.

## Build from source

You need Make, Rust with Cargo, Bun 1.5.0, and Python 3 for the Python and documentation checks. Node.js 24 is used by the Vitest test runner. Work from the repository root.

```sh
make build
```

`make build` installs locked dependencies, builds the viewer with Vite, then compiles the release binary with the viewer embedded. Use `make build-web` for just the web assets. Start a local workspace with `./target/release/prof serve --data-dir .prof`.

## Rust SDK

The recorder in `crates/baseline-profiler` and the optional macros in `crates/baseline-profiler-macros` are independent Cargo packages. Run `make check-sdk` to check both packages and the `examples/rust-tasks` consumer without building the browser. For a preflight, run `cargo package --list` and `cargo publish --dry-run --locked` inside each crate with a clean working tree. Inspect the packaged sources and test a separate consumer before any release. The base `prof` package stays private. The Python release workflow does not publish Rust crates.

## Run checks

Install documentation dependencies into a repository-local virtual environment:

```sh
make docs-install
```

Run all repository checks:

```sh
make check
```

During an edit, use the relevant target:

```sh
make check-web
make check-rust
make check-python
make docs
```

Install uv for Python checks. `make lint-python` uses the pinned Ruff version via `uvx` to check Python source, tests, demos, packaging and research scripts. `make format-python` sorts imports and formats Python files. Review the diff and rerun `make check-python`.

The web checks include type checking, tests, and a production build. Rust checks include formatting, tests, and Clippy. The documentation build treats warnings as errors and checks rendered internal links.

Keep test fixtures small and redistributable. Test missing data, invalid input, and failure paths when they affect the behavior you change. Do not turn an unavailable hardware test into a passing hardware claim.

## Write documentation

Use English for code-facing documentation. Keep `README.ja.md` and `docs/quickstart.ja.md` aligned with their English counterparts when changing the introduction or first-run steps.

Put setup instructions in the quick start, tasks in the relevant guide, data contracts in reference pages, and design rationale in the architecture page. Describe current behavior in guides. Put proposed behavior in the roadmap.

Build and preview the site:

```sh
make docs
make docs-serve
```

Open `http://127.0.0.1:8000`. Check the rendered page, code blocks, tables, and links before submitting a documentation change. The preview server is local; these commands do not publish the site.

## Change data contracts deliberately

Update producers, Rust readers, browser readers, fixtures, and documentation together when changing a record. Keep numeric IDs and text offsets consistent across languages. Question-answering offsets count Unicode code points, not UTF-8 bytes or UTF-16 units.

A public snapshot must not acquire private fields through a serializer change. Include tests for field exclusion and project-scoped access when changing imports, shares, or API responses. Use a temporary workspace for migration tests.

## Report performance results

Record the workload, versions, hardware, measurement boundary, repetitions, and missing observations. Separate the cost of the program from capture and serialization overhead. Compare runs that do the same required work, and report quality changes separately.

Synthetic demos, small exploratory measurements, and full evaluations have different purposes. Label each result accordingly. Do not describe a planned test or an untested platform as validated.

## Project page and distribution checks

`make pages` assembles the Vite landing page, recorded demo, offline HTML and MkDocs output in `pages/`. With Playwright Chromium installed, run `cd web && bun run test:pages` to exercise the site under the GitHub Pages project path. See [site sources](web/project/README.md) for the recorded fixtures.

`make dist` builds the SDK and CLI wheel from the source archive and checks it in a fresh environment. See [release preparation](docs/releasing.md) for the platform builds. Before proposing a dependency change, regenerate the bundled license notices with `python3 scripts/collect-licenses.py` and review the diff.
