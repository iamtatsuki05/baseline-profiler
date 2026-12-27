# Web dashboard

After building the web assets and Rust executable, start `prof serve`. Open the printed loopback address. By default the address is `http://127.0.0.1:8787/`. Do not expose it directly to a network.

## Open a local file

Choose **Local files** and select one or more Run JSON files. The browser reads them locally. To serve a specific file on an ephemeral port, run `prof view --input trace.json` and open the private URL printed by the CLI. Anyone who can reach that process and possess that URL can read the file. Close it with Ctrl+C.

Saved rows from CLI exports retain their original ID, project, group and starred state in local files and `prof view`. When opening multiple files, the first saved row with each ID keeps it. Raw runs and later rows with a duplicate ID receive unused local IDs; all saved IDs are reserved before those IDs are assigned. Raw runs appear under **Local / Files**. These local IDs do not change server import behavior: importing creates new server IDs in the selected project and group.

Profile extension fields are retained when downloading or importing runs. Unknown fields on the Run object itself are rejected, matching the CLI contract. Event `line` and optional `definition_line` must be positive integers.

## Filter and compare runs

Search combines case-insensitive free text with typed conditions, for example `training args.batch_size>=32 metrics.loss<0.1`. Values use JSON syntax. `args.chunk=32` and `args.chunk="32"` select different types. Use double quotes for strings containing spaces or comparison symbols. Numeric ordering never converts strings to numbers.

`--pool-size 4` means `args.pool_size=4` when that alias is unambiguous. Unqualified keys must resolve uniquely across arguments and metrics in the current project. Use exact `args.KEY` or `metrics.KEY` for collisions. Invalid conditions show an error instead of selecting runs. Missing fields do not match. Equality and inequality skip values of a different type, including with `!=`. Ordering a nonnumeric field reports a type error.

Comparison displays preserve numeric precision and quote string arguments so small values and types remain distinguishable. Tiny numbers use scientific notation. Change annotations show up to six significant digits.

## Inspect a dense system chart

A long series keeps all saved samples. To draw it, the viewer uses the first, last,
lowest and highest readings in each screen column. Move the pointer to inspect a
reading or focus the chart and use the arrow keys to step through the original
samples. Home and End go to the first and last samples. Enter or Space jumps to
the recorded call at that time when one is available. The compacted-capture label
indicates that the recorder already thinned the series before saving it.

## Compare recorded answers

Choose **Demo**, select **QA**, then choose the question about the observatory. Increase the retained window count from one to three. The answer changes when the viewer ranks the saved candidates. The run metrics stay fixed.

```sh
prof qa replay --input research/qa/demo.json --run all_fixed --example synthetic-late --prefix 3 --json --text
```

This command runs from the repository root. The winner is window three. The span covers code points 3071 through 3079. Omit `--text` to return offsets without the answer string. The measured run covers two authored questions.

## Store and share results

Connect with an access key from the server's local data directory. Use **New project**, then **New group**. Choose **Import** and paste JSON or load a file. Check for source bodies, paths and sensitive input before sending any data to the server.

Select the runs to share. Check the preview and expiry. Only authorized metric and argument fields and optional names are included. Copy the link when it appears. Its origin is the one you used to open the workspace. Loopback links only work for clients with access to that loopback address. Use a private TLS reverse proxy at the origin root for remote use. Keep keys and links out of logs. Use **Shared links** to revoke access. Previously downloaded data cannot be recalled.

## Storage upgrades

Stop the server and preserve a private copy of the workspace before upgrading a version 1 database. Run `prof migrate --data-dir .prof` once. The migration checks the schema, takes an additional backup, and populates project and group IDs. An older backup can contain links revoked since the backup. Do not expose restored data until you reconcile revocations and permissions.

The [CLI guide](cli-server.md) lists permissions and non-interactive alternatives.
