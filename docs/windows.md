# Windows

## Open an existing run

View a recording without installing Python, running a server, or creating an account.

1. Save the [offline viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html) as HTML.
2. Open the file in Edge or Chrome.
3. Choose **Import** and select a Run JSON file.

To explore before importing a file, open the [recorded examples](https://iamtatsuki05.github.io/baseline-profiler/demo/).

## Get the Windows CLI

The Windows x64 CLI is an unsigned preview. Python package releases currently
target macOS and Linux.

1. Sign in to GitHub and open a successful main run of the [CI workflow](https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml).
2. Download and extract the `prof-windows-x64` artifact.
3. Find the executable at `target\release\prof.exe`. It embeds the viewer. A separate HTML viewer is under `web\offline`.

### Build from source

Install the MSVC Rust toolchain, Visual Studio C++ Build Tools with a Windows SDK, and Bun. From the repository root in PowerShell, run each command after the preceding one succeeds.

```powershell
bun install --cwd web --frozen-lockfile
bun run --cwd web build
cargo build --release --locked
```

## View or collect a profile

Run these commands from the checkout or the extracted artifact directory. Replace the JSON path with your recording.

```powershell
$prof = ".\target\release\prof.exe"
& $prof view --input .\run.json
```

Open the private URL printed in the terminal. Press Ctrl+C to stop the server.

### Keep a local workspace

For a persistent workspace, use a new directory under your local application data folder.

```powershell
& $prof serve --data-dir "$env:LOCALAPPDATA\BaselineProfiler"
```

Keep the data directory private. The server validates Windows permissions and will reject an incompatible directory. It does not change permissions on an existing directory. The [server guide](cli-server.md) covers access keys and sharing.

### Capture Python

With Python 3.9 or later installed, you can capture Python calls. Choose a private output folder and an unused filename.

```powershell
& $prof --trace python --python python --output .\run.json .\app.py
& $prof hotspots --input .\run.json --json
```

For [command capture](capture.md#capture-a-python-command), run the executable from
the active environment. PowerShell passes the separator to the native CLI.

```powershell
& $prof run --output .\tests.json -- python -m pytest tests
```

Choose a private folder for exported recordings.

### Monitoring on Windows

The monitor aligns host and process observations with Python events using the Windows performance counter. Python 3.9 pairs its process-relative performance clock with an absolute counter reading at capture startup. Python 3.10 and later provide a shared performance-counter origin directly.

Very short scripts may finish between samples. Use `--no-system` before the script path to disable collection. Linux-specific GPU and sensor queries do not run on Windows.

## Trace Rust on Windows

For [Cargo capture](rust.md#trace-a-cargo-project-without-editing-source), use the MSVC x64 toolchain, `llvm-symbolizer` on PATH and an existing project configured for aborting panics. The default MSVC unwind policy is unsupported. The SDK and viewer have no such restriction.
