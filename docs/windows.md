# Windows

## Open an existing run

Open the [recorded examples](https://iamtatsuki05.github.io/baseline-profiler/demo/) in a browser. To inspect your own files, save the [offline viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html) as HTML and open it locally in Edge or Chrome. Choose **Import** and select a Run JSON file. The offline viewer needs no Python installation, server or account.

## Get the Windows CLI

On Windows x64, the [CI workflow](https://github.com/iamtatsuki05/baseline-profiler/actions/workflows/ci.yml) builds and tests a portable executable. Open a successful main run, download the `prof-windows-x64` artifact while signed in to GitHub and extract it. It includes the viewer in `target\release\prof.exe` and a separate HTML viewer under `web\offline`. The artifact is an unsigned preview. Python package releases currently target macOS and Linux.

Alternatively, install the MSVC Rust toolchain, Visual Studio C++ Build Tools with a Windows SDK, and Bun. From the repository root in PowerShell, run each command after the preceding one succeeds.

```powershell
bun install --cwd web --frozen-lockfile
bun run --cwd web build
cargo build --release --locked
```

## Trace Rust on Windows

For [Cargo capture](rust.md#trace-a-cargo-project-without-editing-source), use the MSVC x64 toolchain, `llvm-symbolizer` on PATH and an existing project configured for aborting panics. The default MSVC unwind policy is unsupported. The SDK and viewer have no such restriction.

## View or collect a profile

Run these commands from the checkout or the extracted artifact directory. Replace the JSON path with your recording.

```powershell
$prof = ".\target\release\prof.exe"
& $prof view --input .\run.json
```

Open the private URL printed in the terminal. Press Ctrl+C to stop the server. For a persistent workspace, use a new directory under your local application data folder.

```powershell
& $prof serve --data-dir "$env:LOCALAPPDATA\BaselineProfiler"
```

Keep the data directory private. The server validates Windows permissions and will reject an incompatible directory. It does not change permissions on an existing directory. The [server guide](cli-server.md) covers access keys and sharing.

With Python installed, you can also capture Python calls. Choose a private output folder and an unused filename.

```powershell
& $prof --trace python --python python --output .\run.json .\app.py
& $prof hotspots --input .\run.json --json
```

File permissions for exported runs follow Windows inheritance. The monitor aligns host and process observations with Python events using the Windows performance counter. Python 3.9 pairs its process-relative performance clock with an absolute counter reading at capture startup. Python 3.10 and later provide a shared performance-counter origin directly. Very short scripts may finish between samples. Use `--no-system` before the script path to disable collection. Linux-specific GPU and sensor queries do not run on Windows.
