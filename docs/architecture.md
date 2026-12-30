# Architecture

Open a JSON file directly or import it into a private workspace. Both paths use the same [run format](data-format.md).

## Components

| Part | Responsibility |
| --- | --- |
| [Command launcher](capture.md#capture-a-python-command) | Run the original command, register Python processes and assemble their private recordings. |
| [Python recorder](capture.md) | Sample stacks, trace calls or time explicit spans. |
| [Rust instrumentation](rust.md) | Trace compiled functions through Cargo or record spans and async tasks with the SDK. |
| [System monitor](monitor.md) | Align available host and device samples with the recorded program. |
| `prof` | Inspect JSON locally and serve the workspace through axum and Tokio. |
| Browser | Render TypeScript and Preact views. Bun installs the locked dependencies and runs Vite. |
| SQLite | Store runs, groups, scoped keys and share snapshots through rusqlite. |

`make build` embeds the production web assets in the Rust binary. Rebuild after viewer changes. The server runs without Bun or Node.js.

## Data flow

```text
Python, Rust or application results
                  |
                  v
              Run JSON
               /    \
              v      v
    Local browser    Authenticated HTTP API
      inspection              |
                              v
                            SQLite
                              |
                              v
                     Private workspace
                              |
                    selected public fields
                              v
                      Share snapshot
```

A run holds a name, scalar arguments, and numeric metrics. Optional context, profiles, and evidence add detail without changing the metric columns. The [data format reference](data-format.md) describes those fields.

The browser reads source text embedded in the profile. Recorded file paths identify source locations. They do not authorize file access on the server or the viewer's computer.

## Workspace and API boundaries

The server listens on loopback. Remote use requires a separately configured secure connection, such as a TLS reverse proxy. The server's admin key controls the workspace. Project-scoped keys restrict API operations to one project and the scopes granted to that key.

The v2 API uses numeric project, group, and run IDs. It requires projects and groups to exist before importing runs. The earlier v1 API remains available for its existing administrative and share contracts. Project-scoped keys do not authorize v1 operations.

Without `private`, a scoped read returns empty `args` and omits context, profiles and evidence. The `read`, `write`, and `share` scopes grant their corresponding operations. See the [server reference](cli-server.md) for exact routes, authentication, and migration steps.

## Public shares

A share contains a snapshot of selected metrics, selected arguments, and optionally run names. Context, profiles, evidence, and source bodies are excluded.

Share links are bearer credentials. Anyone who has an active link can read its snapshot. Expiration and revocation stop subsequent server access, but cannot retract a copy a viewer has already saved.

## Measurements and interpretation

Trace events, samples, and explicit spans describe different observations. They must not be interpreted as interchangeable call counts or exact durations. System series use the same relative time axis as the profile, with a device identifier and unit on each series.

Question-answering records contain input windows and saved answer candidates. Selecting a prefix of windows chooses among recorded scores. It does not perform new inference, estimate a runtime, or establish why a prediction changed.

The [roadmap](roadmap.md) keeps planned capture coverage and evaluation claims separate from these data paths.

## License and data

The code and authored QA example use the MIT license. The [answer reversal demo](https://iamtatsuki05.github.io/baseline-profiler/demo/?sample=reversal) loads two SQuAD v1.1 examples as a separate, on-demand asset under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). The CLI, self-hosted viewer and offline file exclude those passages. See the [source and credits](https://github.com/iamtatsuki05/baseline-profiler/tree/main/web/project/demo/squad). The full dataset and model weights stay outside the distribution.
