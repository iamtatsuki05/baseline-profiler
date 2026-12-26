# Open your first run

Build Baseline Profiler, open the browser, and load recorded results. This tutorial uses local files and does not require an account or a model download.

For PowerShell commands and the portable Windows build, see [Windows](windows.md).

## Build the app

Start in a checkout of this repository. You need Make, Rust with Cargo and Bun 1.5.0.

```sh
make build
```

The executable is `target/release/prof`. The build installs locked web dependencies, bundles the viewer and embeds it in the Rust binary. Run `make build` again after changing the browser code.

## Start a local server

```sh
./target/release/prof serve --data-dir .prof
```

Leave this terminal open. The server listens at `http://127.0.0.1:8787` and prints the admin key's file location. The `.prof` directory stores the workspace and its credentials. Keep it out of version control.

Open [http://127.0.0.1:8787/?demo](http://127.0.0.1:8787/?demo). This route opens the browser without workspace authentication.

## Load recorded results

The demo loads `research/qa/demo.json`, which contains four recorded runs and authored sample text. To open the same file manually, click **Import** and select it from the checkout. Local import displays the file in your browser without saving it to the server's workspace.

The run names identify the two choices in the example:

| Run | Input windows | Padding |
| --- | --- | --- |
| `all_fixed` | All windows | Fixed length |
| `all_dynamic` | All windows | Longest sequence in each batch |
| `first_fixed` | First window only | Fixed length |
| `first_dynamic` | First window only | Longest sequence in each batch |

Select the checkboxes for `all_fixed` and another run, then click **Compare selected**. Compare recorded metrics and arguments. Select a run and open **Profile** or **QA** to inspect its details. The long example, `synthetic-late`, places its annotated answer beyond the first window.

Retain different numbers of windows to inspect the selected answer. The browser chooses among saved scores. It does not rerun the model, and an unmeasured prefix has no measured latency. See the [browser guide](web.md) for the controls.

## Load your own metrics

Create `my-run.json` with the following contents:

```json
{
	"name": "batch-8",
	"args": {"batch_size": 8, "precision": "fp32"},
	"metrics": {"elapsed_s": 12.5, "items_per_s": 80},
	"status": "success"
}
```

These numbers are example values. Replace them with your own measurements before using the record in a comparison. Click **Import** and select the file. The run supports metric comparison without a profile.

For a persistent workspace, use the authenticated import flow in the [CLI and server guide](cli-server.md). For Python capture, continue with [Capture a Python program](capture.md).

## Stop the server

Press `Ctrl+C` in the server terminal. Files in `.prof` remain for the next start. A local browser import is not a workspace backup; keep the original JSON file.
