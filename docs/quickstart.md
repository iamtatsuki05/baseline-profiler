# Open your first run

Record the included Python batch job and follow `make_csv` to its definition. To try the viewer without a build, open the [batch demo](https://iamtatsuki05.github.io/baseline-profiler/demo/).

[日本語](quickstart.ja.md) · [Windows and PowerShell](windows.md) · [Rust capture](rust.md)

## Build the app

Version 0.1.0 is in preparation. On macOS or Linux, install Make, Rust with Cargo, Bun 1.5.0 and Python 3.9 or later.

```sh
git clone https://github.com/iamtatsuki05/baseline-profiler
cd baseline-profiler
make build
export PATH="$PWD/target/release:$PATH"
```

`make build` installs locked web dependencies and embeds the viewer in `target/release/prof`. Rebuild after editing the viewer.

## Record a Python run

Run these commands from the repository root. To inspect your own script, replace the final path.

```sh
prof --trace python --output run.json python/examples/report.py
prof view --input run.json
```

1. Open the private URL printed by `prof view` and select **Profile**.
2. Select `make_csv` in **Calls**.
3. Click the file location under **Definition** to highlight the definition.
4. Press `Ctrl+C` in the terminal to stop the viewer.

`run.json` includes source code. Review it before sharing. Choose a new output name for each capture.

## Inspect from the terminal

```sh
prof hotspots --input run.json --limit 5 --json
prof calls --input run.json --json
```

`hotspots` returns function totals. `calls` returns individual events and their IDs. Give an agent the same recording and event ID to inspect the same call. Use unprofiled runs for speed comparisons.

[Inspect calls](inspect.md) · [Compare with an agent](agent.md) · [Python coverage](capture.md) · [Integrations](integrations.md)

## Start a local server

The remaining steps are optional. Use a workspace to compare multiple runs.

```sh
prof serve --data-dir .prof
```

Leave the server running and open the [recorded demo](http://127.0.0.1:8787/?demo). The demo needs no authentication. Keep `.prof` out of version control. It stores workspace data and credentials.

## Load recorded results

The demo opens four runs from `research/qa/demo.json`. Select `all_fixed` and `first_fixed`, then **Compare selected** to see how input window counts and metrics differ.

Open `synthetic-late` under **QA**. The annotated answer is outside the first window. Changing the window count replays saved scores without running the model. Unmeasured prefixes have no measured latency. See [dashboard controls](web.md).

## Load your own metrics

Save this example as `my-run.json` and choose **Import**. Replace the illustrative values with your measurements.

```json
{
  "name": "batch-8",
  "args": {"batch_size": 8, "precision": "fp32"},
  "metrics": {"elapsed_s": 12.5, "items_per_s": 80},
  "status": "completed"
}
```

Metrics alone support comparison. Browser imports stay local. Use [authenticated import](cli-server.md#import) to save runs to a project.

## Stop the server

Press `Ctrl+C`. The workspace remains in `.prof`. Keep the original JSON files for local browser imports.
