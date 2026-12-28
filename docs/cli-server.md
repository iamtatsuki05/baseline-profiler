# Server command reference

`prof` calls the same HTTP API as the dashboard. Server commands never start workloads or choose a workspace implicitly.

## Connection and output

Set `--server URL` after the top-level command, or set `PROF_SERVER`.

- Use an origin without a path, query, fragment, or embedded credentials.
- Remote connections require HTTPS.
- HTTP is accepted for `localhost`, `127.0.0.1`, and `::1`, including an SSH tunnel.
- Redirects are rejected.

Set exactly one credential environment variable.

- `PROF_KEY_FILE` points to a private file containing the admin key or scoped token.
- `PROF_TOKEN` contains a token supplied by your secret manager or process environment.

There is no token command-line argument, stored login, or implicit key-file search. `auth status` never prints the credential. `key create` and `share create` print the newly issued token once. Their output is sensitive.

```sh
export PROF_SERVER=http://127.0.0.1:8787
export PROF_KEY_FILE=.prof/admin.key
prof auth status --json
prof capabilities --json
```

### Response format

`--json` emits one JSON object to standard output.

- Success returns `{"schema":1,"ok":true,"data":...}`.
- Operation failure returns `{"schema":1,"ok":false,"error":{"code":...,"message":...,"retryable":...}}` and exits nonzero. HTTP failures include `status`.
- Diagnostics go to standard error. Command-line syntax errors use the top-level parser's error output.

Stable operation errors include `invalid_input`, `unauthorized`, `forbidden`, `not_found`, `conflict`, `rate_limited`, `server_error`, `connection_failed`, and `local_error`. The client does not retry automatically. It omits raw server error bodies because those bodies could contain private data.

Without `--json`, commands print the response data as formatted JSON. `export` returns authorized server records with their IDs, project, group, and nested `run`. It can contain private source, arguments, and evidence. You can [import the export directly](#reuse-an-export). Choose the destination project and group explicitly. Each run keeps its authorized arguments and context.

## Projects, groups, and runs

Identify projects, groups and runs by their server-issued numeric IDs. Renaming preserves IDs.

- Groups cannot move between projects.
- `run move` accepts only a group in the run's current project.
- Only empty projects and groups can be deleted.

### Create a destination

Create the project before its group. Replace example IDs with the IDs returned by your server.

```sh
prof project create demo --request-id setup-demo --json
prof group create initial --project 1 --json
```

Use the project and group IDs with [import](#import). The remaining commands below are independent reference examples.

### Inspect recorded runs

`prof run list` and `prof run show` query the workspace. To launch a command
locally, use [`prof run -- COMMAND`](capture.md#capture-a-python-command).

```sh
prof project list --json
prof project show 1 --json
prof group list --project 1 --json
prof run list --project 1 --group 1 --json
prof run show 1 --json
prof export --project 1 --json
```

### Organize records

```sh
prof project rename 1 renamed-demo --json
prof group rename 1 renamed-group --json
prof run rename 1 baseline --json
prof run star 1 --json
prof run unstar 1 --json
prof run move 1 --group 2 --json
prof project archive 1 --json
prof project unarchive 1 --json
```

The destination group for `run move` must already exist in the same project. The server has no group archive operation.

### Delete empty containers

```sh
prof group delete 3 --json
prof project delete 2 --json
```

## Import

Input can be one Run object, an array of Runs, a `runs` wrapper, or a complete CLI export. A Run contains `name`, `args`, and `metrics`. Optional `context`, `status`, `profile`, and `evidence` pass through unchanged. The server validates the complete batch atomically. Projects and groups must already exist.

```sh
prof import examples/image-batch.json --project 1 --group 1 \
  --request-id import-1 --json
printf '%s\n' '{"name":"trial","args":{"batch":2},"metrics":{"ms":10}}' |
  prof import --project 1 --group 1 --request-id import-2 --json
```

`-` selects standard input explicitly. Omitted input also selects standard input. The client rejects interactive terminal input rather than prompting. Imports accept 1 to 100 runs. See [import sizes](#import-sizes) for the client and server limits.

### Reuse an export

Both `prof export` and `prof export --json` produce input for `compare`, `diff`, `hotspots`, `qa replay`, the local viewer, and `import`.

- Regular exports keep the project and server-issued IDs for comparison.
- `--runs-only` writes a portable array without workspace IDs, projects, groups, or stars.
- `--json` adds the versioned response envelope.

Exports contain only authorized fields. Without `private` permission, they retain names and metrics, replace `args` with `{}`, and omit `context`, `profile`, and `evidence`. Private exports can contain captured source and evidence.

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

A share freezes selected metrics and arguments from 1 to 32 distinct runs in one project. Profiles, sources, context, and evidence are never included. Names are replaced with `Run 1`, `Run 2`, and so on unless `--include-names` is set. The default lifetime is 24 hours. The allowed range is 1 to 720 hours.

Preview the same fields that you intend to share. Review the snapshot before `create`.

```sh
prof share preview --runs 1,2 --metrics ms --args batch \
  --title 'Batch comparison' --json
prof share create --runs 1,2 --metrics ms --args batch \
  --title 'Batch comparison' --ttl-hours 24 \
  --request-id share-1 --json
prof share list --json
prof share revoke SHARE_ID --json
```

`preview` returns the selected snapshot without issuing a token. It checks `private` permission through server capabilities when arguments or names are requested. Metric-only preview skips that request.

Preview reports `permission_validated:false` because the server checks issuance permission at `create`.

- Scoped keys require `share` permission to create a share.
- Including arguments or names also requires `private` permission.
- `prof share preview --dry-run` prints the proposed share creation request (`POST /api/v2/shares`) without sending it. An ordinary preview only reads the selected runs and, when needed, their permissions. Only `share create` issues a link.

`share read` requires a share token through `PROF_TOKEN` or `PROF_KEY_FILE`. Unset the other credential variable before changing authentication. The command calls the public snapshot endpoint. Revocation blocks future reads but cannot retract downloaded copies.

## Dry runs and retries

All server commands accept `--dry-run`. Set `--server` or `PROF_SERVER` even for a dry run.

- The result contains the proposed method, path, body, and `validated:false`. For [share previews](#sharing), this describes the proposed creation request. Import output includes the submitted private data.
- The client checks local syntax and JSON input without contacting the server or requiring a credential.
- A dry run does not verify authorization, referenced IDs, or server acceptance.

```sh
prof run move 1 --group 2 --dry-run --json
prof import run.json --project 1 --group 2 --dry-run --json
```

`--request-id` attaches an `Idempotency-Key` of 1 to 128 printable ASCII characters without spaces.

- Mutation retries with the same principal, method, path, key, and body return the prior result. A different body conflicts.
- Token-issuing retries conflict after issuance because secrets are not shown again.

After a token-issuing retry conflicts, list keys or shares, revoke the entry if needed, and create a replacement with a new request ID.

## Verification

`cargo test --test cli_commands` exercises the CLI against loopback fixtures and a temporary server. It checks project and group creation, private import, moves, stars, preview and snapshot agreement, revocation, scoped reads, denied writes and export. The tests stop the server and remove the workspace.

## Import sizes

If a request exceeds a limit, the entire batch fails. Both API versions use the same limits.

| Item | Limit |
| --- | --- |
| Profile per run | 4 MiB by default, configurable to 64 MiB |
| Evidence per run | 4 MiB |
| Request body | The larger of 16 MiB and the configured profile limit plus 1 MiB |
| Local CLI input | 65 MiB. Server limits still apply. |
| Share snapshot | 1 MiB |

Check `max_profile_bytes` in `prof capabilities --json`. For a trusted workspace, `prof serve --max-profile-mib 16` raises the profile limit to 16 MiB. The flag accepts 4 through 64. Larger limits increase peak memory use.

Upload large runs individually, reduce the detail budget, or open the file offline. For scoped reads without `private` access, the database returns empty `args` and omits context, profile and evidence before JSON decoding.

### Browser imports

The **Import** dialog uses the active server limits.

- Files up to 256 KiB open in the editor. Larger files are read when you select **Register**.
- Editing or pasting text replaces the selected file.
- New runs appear alongside loaded summaries. Older details remain unloaded. Select **Load more runs** to fetch the next page.

### Summary pages

Request 1 to 100 summaries per page.

```sh
prof run list --project 1 --page-size 50 --json
```

A response such as `{"runs": [...], "total": 123, "next_after": 50}` gives the next cursor. Add `--after 50` and keep the same filters. Stop at `next_after: null`.

- Runs appear in increasing ID order. `total` counts authorized matches at request time. New runs can appear between requests.
- The second request is `GET /api/v2/runs?project_id=1&page_size=50&after=50`. Use `project_id` and `group_id` to filter.
- Summaries include run, project and group IDs and names, metrics, status, star state, `args` and `has_qa`. Without `private`, `args` is empty and `has_qa` is false. Context, profiles and evidence are excluded.
- `GET /api/v2/runs/<id>` returns the authorized record. Omitting `page_size` lists full records. Exports also contain full authorized records.

The workspace loads 50 summaries at a time. Search, comparison and sharing use loaded runs. **Profile**, **System** and **QA** fetch the active run's details on demand. Switching project or group clears the list and cached details.

SQLite indexes names, arguments, metrics, status and the QA field's type. Summary reads use this index without reading profile payloads. Existing v2 workspaces build it on first open. Maintaining the index costs storage and write time. The stored records and schema version stay unchanged.
