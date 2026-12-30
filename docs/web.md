# Web dashboard

Build the web assets and Rust executable with the [quickstart](quickstart.md), then start `prof serve`. Open the printed loopback address. By default the address is `http://127.0.0.1:8787/`. Do not expose it directly to a network.

## Open a local file

1. Choose **Local files**.
2. Select **Choose files** and open one or more Run JSON files.
3. Choose **Profile** or **System**, then select a run from the **Run** menu.

After loading files, use **Import** to replace the current file set. The [standalone viewer](https://iamtatsuki05.github.io/baseline-profiler/baseline-profiler.html) opens the QA example offline. Select **Import** there to open your own recordings.

The browser reads the files locally. To serve one file on an ephemeral port, run `prof view --input trace.json` and open the private URL printed by the CLI. Anyone who can reach that process and has that URL can read the file. Close the process with Ctrl+C.

Saved rows from CLI exports retain their ID, project, group, and starred state in local files and `prof view`.

- The first saved row with each ID keeps it.
- Raw runs and later duplicate IDs receive unused local IDs after all saved IDs are reserved.
- Raw runs appear under **Local / Files**.
- Server imports create new IDs in the selected project and group.

Profile extension fields are retained when downloading or importing runs. Unknown fields on the Run object itself are rejected, matching the CLI contract. Event `line` and optional `definition_line` must be positive integers.

## Filter and compare runs

Enter free text and typed conditions in search. Free text is case-insensitive.

| Search | Selection |
| --- | --- |
| `training args.batch_size>=32 metrics.loss<0.1` | Text matching `training`, a numeric batch size of at least 32, and numeric loss below 0.1. |
| `args.chunk=32` | Numeric argument `32`. |
| `args.chunk="32"` | String argument `"32"`. |
| `--pool-size 4` | `args.pool_size=4` when the alias is unambiguous. |

Values use JSON syntax. Use double quotes for strings containing spaces or comparison symbols. Numeric ordering never converts strings to numbers.

Unqualified keys must resolve uniquely across arguments and metrics in the current project. Use exact `args.KEY` or `metrics.KEY` for collisions. Invalid conditions show an error instead of selecting runs. Missing fields do not match. Equality and inequality skip values of a different type, including with `!=`. Ordering a nonnumeric field reports a type error.

Comparison displays preserve numeric precision and quote string arguments so small values and types remain distinguishable. Tiny numbers use scientific notation. Change annotations show up to six significant digits.

## Inspect a dense system chart

The chart draws the first, last, lowest and highest readings in each screen column. You can inspect every saved sample. A compaction label means the recorder thinned the series before saving.

| Action | Control |
| --- | --- |
| Inspect a sample | Point at the chart, or focus it and use the arrow keys |
| Go to the first or last reading | `Home` or `End` |
| Jump to the recorded call at that time, if available | `Enter` or `Space` |

Switch between **Profile** and **System** to keep the current call and zoom. Selecting a different run resets the view.

## Compare recorded answers

1. Choose **Demo**, then select **QA**.
2. Choose `all_fixed` in **Run** and `synthetic-late` in **Question**.
3. Press **3** under **KEEP THE FIRST**, or move the **Retained window count** slider to three.

The prediction changes to "Mira Chen" when the viewer ranks the saved candidates. The model does not run again, and the run metrics stay fixed. Unmeasured prefixes have no measured latency. Replay the same example from the CLI.

```sh
prof qa replay --input research/qa/demo.json --run all_fixed \
  --example synthetic-late --prefix 3 --json --text
```

This command runs from the repository root. The winner is window three. The span covers code points 3071 through 3079. Omit `--text` to return offsets without the answer string. The measured run covers two authored questions.

### Replay a correct answer that disappears

In [Answer reversals](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal), select **Q4268 · Year**. Choose **2** and then **3** under **Windows kept**. The predicted year switches from 2003 to 2009. Both years were already in the second window.

Select **Q4265 · Span** to see the other failure. The answer starts at the same character but grows from 9 to 94 characters. The longer span fails exact match.

Use **Replay** or the arrow keys on the slider. Select a row to keep the windows through that row. The bars show the window spans and the white ticks mark their candidates. **Original passage** highlights the prediction and underlines reference spans. Copy the URL to share the current step.

This public example loads [two licensed SQuAD excerpts](https://github.com/iamtatsuki05/baseline-profiler/tree/main/web/project/demo/squad). Each step ranks the saved scores. It does not run inference or estimate elapsed time.

## Store and share results

Check for source bodies, paths, and sensitive input before sending data to the server.

1. Connect with an access key from the server's local data directory.
2. Use **New project**, then **New group**.
3. Choose **Import** and paste JSON or load a file.

The workspace loads runs in pages. Search, comparison, and sharing use the loaded runs. Use **Load more runs** to include the next page. See [summary pages](cli-server.md#summary-pages) for details.

If registration succeeds but the list cannot refresh, reload the page. Do not import the runs again.

To share a snapshot, select runs, check the preview and expiry, then copy the issued link. Only authorized metrics, arguments, and optional names are included.

- Links use the origin where you opened the workspace. Loopback links require access to that loopback address.
- For remote use, use a private TLS reverse proxy at the origin root.
- Keep keys and links out of logs.
- Revoke access through **Shared links**. Previously downloaded data cannot be recalled.

## Storage upgrades

1. Stop the server and preserve a private copy of the version 1 workspace.
2. Run `prof migrate --data-dir .prof` once. The migration checks the schema, takes another backup, and populates project and group IDs.
3. Before exposing restored data, reconcile revocations and permissions. Older backups can contain links revoked since the backup.

The [CLI guide](cli-server.md) lists permissions and non-interactive alternatives.
