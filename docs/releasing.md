# Prepare a release

The current version is an unpublished preview. Installing from PyPI will become available after a maintainer publishes the package. Building this project, pushing a commit or deploying the website does not upload anything to a package index.

The distribution contains the Python SDK, the `prof` executable and the dashboard embedded in that executable. The initial binary targets are Linux x86_64 with glibc 2.28 or later and macOS 11 or later on Apple silicon. Wheels run on Python 3.9 or later. Building from the source archive requires Python 3.10 or later for the packaging tools. The release workflows build on Python 3.13 and install each wheel on both 3.9 and 3.13. The executable does not link to Python's extension ABI, so each platform wheel serves the supported Python versions. Other operating systems and architectures have no prepared binary wheel.

## Build and inspect locally

Use uv, Bun 1.5.0, Rust 1.100.1 and a C build toolchain. From the repository root, run `make dist` or build the UI before the distribution.

```sh
cd web
bun install --frozen-lockfile
bun run build
cd ..
RUSTFLAGS="--remap-path-prefix=$HOME=/build/home --remap-path-prefix=$PWD=/build/source" uv build --no-sources --python 3.13
uvx --from twine==6.2.0 twine check --strict dist/*
uv run --no-project --python 3.13 scripts/check-package.py --dist dist --python 3.13
uv run --no-project --python 3.13 scripts/check-package.py --dist dist --python 3.9
```

`uv build` builds a source archive and then builds a wheel from that archive. The archive includes the Rust sources, `Cargo.lock`, the Python SDK and the compiled dashboard. A source build therefore needs Rust and a C toolchain, while a wheel install needs neither a frontend toolchain nor Rust. The check installs the wheel into a temporary virtual environment outside the checkout and exercises the SDK, CLI, capture and embedded UI.

The local wheel matches the machine that built it. Use the **Distributions** workflow to prepare both advertised platforms. Its Linux job uses cibuildwheel's manylinux 2.28 container and repairs the wheel's shared-library dependencies. Its macOS job runs on an arm64 runner. Both build from their source archives, run installed-package checks and validate metadata. The workflow also runs through the main CI pipeline.

```sh
gh workflow run distributions.yml --ref main
gh run list --workflow distributions.yml --limit 1
gh run watch RUN_ID --exit-status
gh run download RUN_ID --name python-distributions --dir candidate
```

Replace `RUN_ID` with the successful run's numeric ID. The `python-distributions` artifact contains two platform wheels, one source archive and `build-manifest.json`. The manifest binds the filenames and SHA-256 digests to the build commit. Artifacts are retained for 30 days. Download and preserve them before expiry if a release is planned later.

## Prepare the version and notes

Keep the version in `pyproject.toml`, `Cargo.toml` and the frontend package aligned. Update `Cargo.lock` with Cargo when the Rust package version changes. Use the [release notes](release-notes.md) to describe the shipped interfaces, installation path, verified environments and remaining limitations. A physical GPU test and a sampling-overhead study are distinct from compilation and package-installation checks.

After review and explicit release approval, create the matching `vMAJOR.MINOR.PATCH` Git tag and publish its GitHub Release with the prepared notes. The tag must identify the exact commit of a successful Distributions or main CI run. The publication workflow requires that released tag and the original build run ID. It reuses the tested files without rebuilding them.

## Configure package-index authentication

Set up the `testpypi` and `pypi` GitHub environments with required reviewers. In each index, configure a Trusted Publisher for the owner `iamtatsuki05`, repository `baseline-profiler`, workflow `publish.yml` and corresponding environment name. For a first upload, use the index's pending-publisher setup. A successful local build does not reserve a package name.

Only the final publication job has `id-token: write`; package verification has read access to repository contents and Actions artifacts. No stored PyPI API token is needed. See the official [Trusted Publishing instructions](https://docs.pypi.org/trusted-publishers/using-a-publisher/) for account setup.

## TestPyPI, then PyPI

The **Publish Python package** workflow is manual. Run it from `main`, select `testpypi` first, and supply the published tag and build run ID.

```sh
gh workflow run publish.yml --ref main \
  -f tag=v0.1.0 -f build_run_id=RUN_ID -f index=testpypi
```

After the upload succeeds, install only from TestPyPI in a fresh environment. The package has no Python runtime dependencies.

```sh
uv venv /tmp/prof-testpypi --python 3.13
uv pip install --python /tmp/prof-testpypi/bin/python \
  --index-url https://test.pypi.org/simple/ --only-binary :all: \
  --no-deps baseline-profiler==0.1.0
/tmp/prof-testpypi/bin/prof --version
/tmp/prof-testpypi/bin/python -c 'from baseline_profiler import span, metric, argument'
```

Use an unused environment path. Confirm capture and the dashboard with the examples in [Capture Python](capture.md). Test on both binary platforms before approving the production upload. The package-index name and version in these commands are examples for the planned first release.

For the production upload, dispatch the same workflow with the same tag and run ID and `index=pypi`. It checks that every candidate filename and digest already appears in that version on TestPyPI. It then uploads those exact artifacts using the `pypi` environment's Trusted Publisher. Existing files are never silently skipped. A failed upload should be inspected before another dispatch because uploaded package files cannot be replaced in place.

After publication, install the released wheel from PyPI in a fresh environment and confirm that the metadata, `prof --version`, capture and dashboard match the release notes. Record the successful workflow links and package URLs with the release. Website publishing and GitHub Releases remain separate operations.
