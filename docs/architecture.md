# Architecture

Baseline Profiler has two ways to inspect a run. A browser can read a selected local JSON file. A private server can store runs in SQLite and expose them through an authenticated HTTP API. Both paths use the same run and profile fields.

## Components

The Rust `prof` binary provides the command-line entry point and the HTTP server. The server uses axum and Tokio. The data store uses rusqlite with bundled SQLite.

The web app uses TypeScript and Vite. Its production build is embedded in the Rust binary, so Node.js is required to build the app but not to serve the built binary. Rebuild the web assets before rebuilding Rust after a browser change.

Python capture produces run JSON with an optional profile. A profile records events, source bodies when enabled, and any available system series. Inspection commands and the browser read those records. See the [capture guide](capture.md) for each mode's coverage and limitations.

## Data flow

```text
Python capture or application results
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

The browser reads source text embedded in the profile. A recorded file path is a label and a location, not permission to read a path on the server or the viewer's computer.

## Workspace and API boundaries

The server listens on loopback. Remote use requires a separately configured secure connection, such as a TLS reverse proxy. The server's admin key controls the workspace. Project-scoped keys restrict API operations to one project and the scopes granted to that key.

The v2 API uses numeric project, group, and run IDs. It requires projects and groups to exist before importing runs. The earlier v1 API remains available for its existing administrative and share contracts. Project-scoped keys do not authorize v1 operations.

A scoped read without the `private` scope omits arguments, context, profiles, and evidence. The `read`, `write`, and `share` scopes grant their corresponding operations. See the [server reference](cli-server.md) for exact routes, authentication, and migration steps.

## Public shares

A share is a snapshot of selected result fields. It is not a public view of the workspace. A snapshot contains selected metrics, selected arguments, and optionally run names. Context, profiles, evidence, and source bodies are excluded.

Share links are bearer credentials. Anyone who has an active link can read its snapshot. Expiration and revocation stop subsequent server access, but cannot retract a copy a viewer has already saved.

## Measurements and interpretation

Trace events, samples, and explicit spans describe different observations. They must not be interpreted as interchangeable call counts or exact durations. System series use the same relative time axis as the profile, with a device identifier and unit on each series.

Question-answering records contain input windows and saved answer candidates. Selecting a prefix of windows chooses among recorded scores. It does not perform new inference, estimate a runtime, or establish why a prediction changed.

The [roadmap](roadmap.md) keeps planned capture coverage and evaluation claims separate from these data paths.

## License and data

The software and authored example text use the MIT license. The separately downloaded SQuAD data and DistilBERT model are not bundled or relicensed. The evaluation directory includes fixed model identifiers, input digests, aggregate measurements and prediction offsets. The replay demo uses authored text.
