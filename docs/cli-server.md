# Server command reference

`prof` calls the same HTTP API as the dashboard. Server commands never start workloads or choose a workspace implicitly.

## Connection and output

Every server command accepts `--server URL` after its top-level command, or reads `PROF_SERVER`. The URL must be an origin without a path, query, fragment, or embedded credentials. Remote connections require HTTPS. HTTP is accepted for `localhost`, `127.0.0.1`, and `::1`, including an SSH tunnel. Redirects are rejected.

Authentication requires exactly one environment variable:

- `PROF_KEY_FILE` points to a private file containing the admin key or scoped token.
- `PROF_TOKEN` contains a token supplied by your secret manager or process environment.

There is no token command-line argument, stored login, or implicit key-file search. `auth status` never prints the credential. `key create` and `share create` print the newly issued token once. Their output is sensitive.

```sh
export PROF_SERVER=http://127.0.0.1:8787
export PROF_KEY_FILE=.prof/admin.key
prof auth status --json
prof capabilities --json
```

`--json` emits one JSON object to standard output. Success is `{"schema":1,"ok":true,"data":...}`. An operation failure is `{"schema":1,"ok":false,"error":{"code":...,"message":...,"retryable":...}}` and exits nonzero. HTTP failures include `status`. Diagnostics go to standard error. Command-line syntax errors use the top-level parser's error output.

Stable operation errors include `invalid_input`, `unauthorized`, `forbidden`, `not_found`, `conflict`, `rate_limited`, `server_error`, `connection_failed`, and `local_error`. The client does not retry automatically. It omits raw server error bodies because those bodies could contain private data.

Without `--json`, commands print the response data as formatted JSON. `export` returns authorized server records with their IDs, project, group, and nested `run`. It can contain private source, arguments, and evidence. You can [import the export directly](#reuse-an-export). Choose the destination project and group explicitly. Each run keeps its authorized arguments and context.

## Projects, groups, and runs

All references use server-issued numeric IDs. Project names and group names are not IDs. Renaming preserves IDs. Groups cannot be moved between projects. `run move` accepts a group in the run's current project. Empty projects and groups can be deleted. Nonempty deletion fails.

```sh
prof project list --json
prof project create demo --request-id setup-demo --json
prof project show 1 --json
prof project rename 1 renamed-demo --json
prof project archive 1 --json
prof project unarchive 1 --json
prof group create initial --project 1 --json
prof group list --project 1 --json
prof group rename 1 renamed-group --json
prof run list --project 1 --group 1 --json
prof run show 1 --json
prof run rename 1 baseline --json
prof run star 1 --json
prof run unstar 1 --json
prof run move 1 --group 2 --json
prof export --project 1 --json
prof group delete 3 --json
prof project delete 2 --json
```

IDs in these reference examples are placeholders for returned IDs. The server has no group archive operation.

## Import

Input can be one Run object, an array of Runs, a `runs` wrapper, or a complete CLI export. A Run contains `name`, `args`, and `metrics`. Optional `context`, `status`, `profile`, and `evidence` pass through unchanged. The server validates the complete batch atomically. Projects and groups must already exist.

```sh
prof import examples/image-batch.json --project 1 --group 1 --request-id import-1 --json
printf '%s\n' '{"name":"trial","args":{"batch":2},"metrics":{"ms":10}}' |
  prof import --project 1 --group 1 --request-id import-2 --json
```

`-` selects standard input explicitly. Omitted input also selects standard input. The client rejects interactive terminal input rather than prompting. Imports accept 1 to 100 runs. See [import sizes](#import-sizes) for the client and server limits.

### Reuse an export

Both `prof export` and `prof export --json` produce input for `compare`, `diff`, `hotspots`, `qa replay`, the local viewer and `import`. The regular export keeps the project and server-issued IDs for comparison. With `--runs-only` the CLI writes a portable array without workspace IDs, projects, groups or stars. Add `--json` for the versioned response envelope. Only authorized fields are exported. Without `private` permission, exports retain run names and metrics, replace `args` with `{}`, and omit `context`, `profile`, and `evidence`. A private export can contain captured source and evidence.

```sh
prof export --project 1 --json > workspace.json
prof hotspots --input workspace.json --run-index 0 --json
prof export --project 1 --runs-only > recordings.json
prof import recordings.json --project 2 --group 3 --json
```

Import creates fresh IDs in the specified destination and leaves stars unset. Run names must be unique across that destination project. A name conflict rejects the batch. A failed CLI response or paginated summary is not a complete export. Existing import count and byte limits apply.

## Scoped keys

Only administrators can list, create, and revoke scoped keys. Key lists contain metadata, not tokens. Scope names are `read`, `write`, `share`, and `private`. Without `private`, run reads omit arguments, context, profile, and evidence. A revoked token cannot read or mutate its project.

```sh
prof key create agent-reader --project 1 --scopes read --json
prof key create collector --project 1 --scopes read,write,private --json
prof key list --json
prof key revoke 1 --json
```

## Sharing

A share freezes selected metrics and arguments from 1 to 32 distinct runs in one project. Profiles, sources, context, and evidence are never included. Names are replaced with `Run 1`, `Run 2`, and so on unless `--include-names` is set. The default lifetime is 24 hours; the allowed range is 1 to 720 hours.

```sh
prof share preview --runs 1,2 --metrics ms --json
prof share create --runs 1,2 --metrics ms --args batch --title 'Batch comparison' --ttl-hours 24 --request-id share-1 --json
prof share list --json
prof share revoke SHARE_ID --json
```

`preview` reads the selected runs and returns the projected snapshot without issuing a token. When arguments or names are requested, it first checks `private` permission through the server capabilities. Metric-only preview does not make that extra request. Preview still reports `permission_validated:false`; the server checks issuance permission when `create` is called. Creating a share with a scoped key requires `share` permission. Including arguments or names also requires `private` permission. `--dry-run` does not contact the server or check permissions.

`share read` uses a share token through `PROF_TOKEN` or `PROF_KEY_FILE`, not an admin key. Unset the other credential variable before changing authentication. The command calls the public snapshot endpoint. Revocation blocks future reads but cannot retract downloaded copies.

`prof share preview --dry-run` prints the proposed share creation request (`POST /api/v2/shares`) without sending it. An ordinary preview only reads the selected runs and, when needed, their permissions. Only `share create` issues a link.

## Dry runs and retries

All server commands accept `--dry-run`. The result contains the HTTP method, path, body, and `validated:false`. The client does not contact the server or require a credential. A dry run validates local syntax and JSON input only. It does not prove that the operation is authorized, that referenced IDs exist, or that the server accepts the body. Dry-run import output includes the submitted private data.

```sh
prof run move 1 --group 2 --dry-run --json
prof import run.json --project 1 --group 2 --dry-run --json
```

`--request-id` attaches an `Idempotency-Key` to a request. The ID must contain 1 to 128 printable ASCII characters without spaces. Mutation retries with the same principal, method, path, key, and body return the prior result. A different body conflicts. Token-issuing retries conflict after issuance because secrets are not shown again. Recover by listing keys or shares, revoking the issued entry if needed, and creating a replacement with a new request ID.

## Verification

`cargo test --test cli_commands` runs the compiled CLI against loopback HTTP fixtures and a temporary real server. The real-server test creates projects and groups, imports private data, moves and stars runs, compares a share preview with its issued snapshot, revokes a share and a key, checks scoped reads and denied writes, and exports the recorded run. It stops its server and removes its temporary workspace on completion.

## Import sizes

By default, both API versions accept request bodies up to 16 MiB. Each profile and evidence object remains limited to 4 MiB. A request that exceeds either limit fails without partially importing its runs. For larger local recordings, use the offline viewer or reduce the retained detail budget.

Scoped readers without private access receive projected records. Their arguments, context, profile and evidence are removed in the database query before JSON decoding.

For a trusted workspace that needs profiles larger than 4 MiB, start it with
`prof serve --max-profile-mib 16`. The value accepts 4 through 64 MiB and applies
to each run's profile on both API versions. The default remains 4 MiB. Evidence
objects remain limited to 4 MiB. The request budget is the larger of 16 MiB and
the configured profile limit plus 1 MiB, so upload large runs individually.
This option increases peak request memory. Shared snapshots remain limited to 1 MiB.
Check `max_profile_bytes` in `prof capabilities --json` to see the active profile limit.

The import CLI reads at most 65 MiB. The receiving server enforces its configured
request and profile limits, including when a CLI uses the higher local ceiling.

The workspace Import dialog uses the server's active limits. Files larger than
256 KiB stay out of the text editor and are read when you select Register.
Smaller files appear in the editor; editing or pasting replaces the file selection.
Newly imported runs appear alongside loaded summaries without fetching older run
details. The remaining pages are still available through Load more runs.

### Summary pages

`prof run list --project 1 --page-size 50 --json` requests one summary page.
Use `--after <next_after>` with the same filters to continue. Page sizes are 1–100.
The response data has the shape `{ "runs": [...], "total": 123, "next_after": 50 }`.
The last page has `next_after: null`. Runs are ordered by increasing ID.
`total` counts all authorized runs matching the project and group filters at request time.
New runs can appear between page requests.

The API equivalent is `GET /api/v2/runs?page_size=50&after=50`, with optional
`project_id` and `group_id`. Summaries contain names, metrics, status and authorized
arguments, plus run/project/group IDs, names, star state and a `has_qa` flag.
They never include context, profiles or evidence. Arguments and QA availability
require `private` scope. `GET /api/v2/runs/<id>` returns the authorized full record.
Without `page_size`, the existing run list and export keep returning full records.

Summary pages use a SQLite expression index containing names, arguments, metrics,
status, and the QA value's type. They do not read the stored profile payload.
The first open of an existing v2 workspace builds the index by scanning its runs.
Later opens reuse it. Imports and payload updates maintain the index, adding write
cost and storage for those summary fields. Stored records and the schema version
remain unchanged.

The workspace loads 50 summaries at a time. **Load more runs** adds the next page.
Search, comparison and sharing operate on loaded runs. Opening Profile, System
or QA loads that run's authorized details on demand. The viewer reuses only the active run's details
when switching tabs. Changing project or group starts a new list and clears those details.
