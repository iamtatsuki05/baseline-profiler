import { useCallback, useEffect, useState, useRef } from 'preact/hooks'
import { z } from 'zod'
import type { ComponentChildren } from 'preact'
import { Console } from './console'
import { parseFile, saved } from './data'
import type { SavedRun } from './types'
import { Header } from './header'
import { formatValue } from './console/run-values'
import './workspace.css'

const identity = z.object({ admin: z.boolean(), scopes: z.array(z.string()) })
const entity = z.object({ id: z.number(), name: z.string(), archived: z.boolean().optional() })
const links = z.array(
  z.object({ id: z.number(), title: z.string(), count: z.number(), expires_at: z.number() }),
)
const runPage = z.object({
  runs: saved.extend({ has_qa: z.boolean() }).array(),
  total: z.number().int().nonnegative(),
  next_after: z.number().int().positive().nullable(),
})
type Entity = z.infer<typeof entity>
type DialogState =
  | { kind: 'project' | 'group' | 'import' | 'links' | 'renameProject' | 'renameGroup' }
  | { kind: 'share'; rows: SavedRun[] }
function describe(error: unknown) {
  return error instanceof Error ? error.message : 'Request failed'
}
async function request(key: string, path: string, method = 'GET', body?: string): Promise<unknown> {
  const response = await fetch('/api/v2/' + path, {
    method,
    headers: {
      Authorization: 'Bearer ' + key,
      ...(body ? { 'Content-Type': 'application/json' } : {}),
    },
    body,
    redirect: 'error',
    cache: 'no-store',
  })
  if (!response.ok)
    throw Error(
      (
        {
          400: 'Invalid data or selection',
          401: 'Check your access key',
          403: 'Permission denied',
          404: 'Item not available',
          409: 'Conflict or duplicate name',
          413: 'File too large',
          422: 'Invalid input',
        } as Record<number, string>
      )[response.status] ?? 'Request failed (' + response.status + ')',
    )
  return response.status === 204 ? undefined : response.json()
}
function Modal({ children, close }: { children: ComponentChildren; close: () => void }) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    ref.current?.showModal()
  }, [])
  return (
    <dialog class="modal" ref={ref} onCancel={close}>
      <button class="x" onClick={close} aria-label="Close">
        ×
      </button>
      {children}
    </dialog>
  )
}
export function Admin() {
  const [key, setKey] = useState(''),
    [scopes, setScopes] = useState<string[]>([])
  const [error, report] = useState(''),
    [dialog, show] = useState<DialogState>()
  const [projects, setProjects] = useState<Entity[]>([]),
    [groups, setGroups] = useState<Entity[]>([])
  const [pid, setProject] = useState(0),
    [gid, setGroup] = useState(0)
  const [records, setRows] = useState<SavedRun[]>([])
  const [total, setTotal] = useState(0)
  const [nextAfter, setNextAfter] = useState<number | null>(null)
  const [qaRunIds, setQaRunIds] = useState<number[]>([])
  const [shares, setShares] = useState<z.infer<typeof links>>([])
  const [busy, setBusy] = useState(false)
  const version = useRef(0)
  const loadDetails = useCallback(
    async (id: number) => saved.parse(await request(key, 'runs/' + id)),
    [key],
  )
  const can = (k: string) => scopes.includes(k)
  const project = projects.find((p) => p.id === pid),
    group = groups.find((g) => g.id === gid)
  const api = (path: string, method?: string, data?: unknown) =>
    request(key, path, method, data ? JSON.stringify(data) : undefined)
  async function perform(job: () => Promise<unknown>) {
    if (busy) return
    setBusy(true)
    report('')
    try {
      await job()
    } catch (err) {
      report(describe(err))
    } finally {
      setBusy(false)
    }
  }
  async function reload(token = key, projectId = pid, groupId = gid) {
    const tag = ++version.current
    const all = entity
      .array()
      .parse(await request(token, 'projects'))
      .filter((p) => !p.archived)
    const id = all.find((p) => p.id === projectId)?.id ?? all[0]?.id ?? 0
    const g = id ? entity.array().parse(await request(token, 'projects/' + id + '/groups')) : []
    const selected = g.some((x) => x.id === groupId) ? groupId : 0
    const query = 'runs?project_id=' + id + (selected ? '&group_id=' + selected : '')
    const page = id
      ? runPage.parse(await request(token, query + '&page_size=50'))
      : { runs: [], total: 0, next_after: null }
    if (tag !== version.current) return
    setProjects(all)
    setProject(id)
    setGroups(g)
    setGroup(selected)
    setRows(page.runs)
    setTotal(page.total)
    setNextAfter(page.next_after)
    setQaRunIds(page.runs.filter((r) => r.has_qa).map((r) => r.id))
    return page
  }
  async function loadMore() {
    if (nextAfter === null) return
    const tag = version.current
    const query = 'runs?project_id=' + pid + (gid ? '&group_id=' + gid : '')
    const page = runPage.parse(
      await api(query + '&page_size=50' + (nextAfter ? '&after=' + nextAfter : '')),
    )
    if (tag !== version.current) return
    setRows((rows) =>
      [...rows, ...page.runs.filter((r) => !rows.some((old) => old.id === r.id))].sort(
        (a, b) => a.id - b.id,
      ),
    )
    setTotal(page.total)
    setNextAfter(page.next_after)
    setQaRunIds((ids) => [
      ...new Set([...ids, ...page.runs.filter((r) => r.has_qa).map((r) => r.id)]),
    ])
  }
  function open(state: DialogState) {
    report('')
    show(state)
  }
  const close = () => {
    if (!busy) {
      report('')
      show(undefined)
    }
  }
  if (!key)
    return (
      <>
        <Header>
          <a href="/?demo">Demo</a>
          <a href="/?local">Local files</a>
        </Header>
        <form
          class="gate"
          onSubmit={(e) => {
            e.preventDefault()
            const form = e.currentTarget,
              token = String(new FormData(form).get('key') ?? '').trim()
            form.reset()
            void perform(async () => {
              const user = identity.parse(await request(token, 'auth/status'))
              if (!user.scopes.includes('read')) throw Error('This dashboard requires read access.')
              await reload(token)
              setScopes(user.scopes)
              setKey(token)
            })
          }}
        >
          <h1>Workspace</h1>
          <label>
            Access key
            <input name="key" autoComplete="off" type="password" required />
          </label>
          <button disabled={busy}>Connect</button>
          {error && <p role="alert">{error}</p>}
          <p>
            Inspect a recorded example with <a href="/?demo">Demo</a> or open{' '}
            <a href="/?local">local files</a> without signing in.
          </p>
        </form>
      </>
    )
  const linkList = () =>
    perform(async () => {
      setShares(links.parse(await api('shares')))
      open({ kind: 'links' })
    })
  const formKind = dialog?.kind
  return (
    <>
      <Header>
        <a href="/?demo">Demo</a>
        <a href="/?local">Local files</a>
        {can('share') && <button onClick={linkList}>Shared links</button>}
        <button onClick={() => location.reload()}>Sign out</button>
      </Header>
      <div class="manage">
        <select
          disabled={busy || !pid}
          aria-label="Workspace project"
          value={pid}
          onChange={(e) => {
            const id = Number(e.currentTarget.value)
            void perform(() => reload(key, id, 0))
          }}
        >
          {!pid && <option value={0}>No project</option>}
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        {can('admin') && <button onClick={() => open({ kind: 'project' })}>New project</button>}
        {pid > 0 && can('admin') && (
          <button onClick={() => open({ kind: 'renameProject' })}>Rename project</button>
        )}
        {pid > 0 && (
          <select
            disabled={busy}
            aria-label="Group"
            value={gid}
            onChange={(e) => {
              const id = Number(e.currentTarget.value)
              void perform(() => reload(key, pid, id))
            }}
          >
            <option value={0}>All groups</option>
            {groups.map((g) => (
              <option key={g.id} value={g.id}>
                {g.name}
              </option>
            ))}
          </select>
        )}
        {pid > 0 && can('write') && (
          <button onClick={() => open({ kind: 'group' })}>New group</button>
        )}
        {group && can('write') && (
          <button onClick={() => open({ kind: 'renameGroup' })}>Rename group</button>
        )}
        {can('write') && groups.length > 0 && !records.length && (
          <button class="primary" onClick={() => open({ kind: 'import' })}>
            Import
          </button>
        )}
      </div>
      {records.length > 0 && (
        <div class="manage">
          <span>
            {records.length} of {total} runs loaded. Filters and comparisons use loaded runs.
          </span>
          {nextAfter !== null && (
            <button disabled={busy} onClick={() => void perform(loadMore)}>
              Load more runs
            </button>
          )}
        </div>
      )}
      {!dialog && error && <p role="alert">{error}</p>}
      {records.length ? (
        <Console
          key={pid + '-' + gid}
          records={records}
          onLoadDetails={loadDetails}
          qaRunIds={qaRunIds}
          onImport={can('write') ? () => open({ kind: 'import' }) : undefined}
          onShare={can('share') ? (rows) => open({ kind: 'share', rows }) : undefined}
          onStar={
            can('write')
              ? (row) =>
                  perform(async () => {
                    const tag = version.current
                    await api('runs/' + row.id, 'PATCH', {
                      starred: !row.starred,
                    })
                    if (tag === version.current)
                      setRows((rows) =>
                        rows.map((r) => (r.id === row.id ? { ...r, starred: !row.starred } : r)),
                      )
                  })
              : undefined
          }
        />
      ) : (
        <section class="gate">
          <h1>
            {!pid ? 'Create a project' : !groups.length ? 'Create a group' : 'Import recorded runs'}
          </h1>
          <p>
            {!pid
              ? 'Choose New project to start.'
              : !groups.length
                ? 'Group runs under a name before importing.'
                : 'Use a JSON file produced by prof python.'}
          </p>
        </section>
      )}
      {dialog && (
        <Modal close={close}>
          {dialog.kind === 'share' ? (
            <Share
              rows={dialog.rows}
              issue={(spec) => api('shares', 'POST', spec)}
              privateOK={can('private')}
            />
          ) : dialog.kind === 'links' ? (
            <>
              <h2>Shared links</h2>
              {!shares.length && <p>No active links.</p>}
              {shares.map((link) => (
                <div class="link" key={link.id}>
                  <div>
                    <b>{link.title}</b>
                    <p>
                      #{link.id} · {link.count} runs ·{' '}
                      {new Date(link.expires_at * 1000).toLocaleString()}
                    </p>
                  </div>
                  <button
                    disabled={busy}
                    onClick={() => {
                      if (window.confirm('Revoke link #' + link.id + '?'))
                        void perform(async () => {
                          await api('shares/' + link.id, 'DELETE')
                          setShares(shares.filter((s) => s.id !== link.id))
                        })
                    }}
                  >
                    Revoke
                  </button>
                </div>
              ))}
            </>
          ) : dialog.kind === 'import' ? (
            <ImportForm
              groups={groups}
              groupId={gid}
              projectId={pid}
              busy={busy}
              perform={perform}
              report={report}
              api={api}
              registered={async (body, groupId) => {
                const { ids } = z
                  .object({
                    ids: z.array(z.number().int().positive()).nonempty(),
                  })
                  .parse(await request(key, 'runs', 'POST', body))
                try {
                  const visibleGroup = gid ? groupId : 0
                  const previous =
                    visibleGroup !== gid
                      ? await reload(key, pid, visibleGroup)
                      : { runs: records, next_after: nextAfter }
                  if (!previous) return
                  const tag = version.current
                  const after = Math.min(...ids) - 1
                  const query =
                    'runs?project_id=' + pid + (visibleGroup ? '&group_id=' + visibleGroup : '')
                  const page = runPage.parse(
                    await api(query + '&page_size=100' + (after ? '&after=' + after : '')),
                  )
                  if (tag !== version.current) return
                  const added = page.runs.filter((row) => ids.includes(row.id))
                  const merged = [
                    ...previous.runs,
                    ...added.filter((r) => !previous.runs.some((old) => old.id === r.id)),
                  ].sort((a, b) => a.id - b.id)
                  setRows(merged)
                  setTotal(page.total)
                  setNextAfter(
                    previous.next_after ??
                      (merged.length < page.total ? (previous.runs.at(-1)?.id ?? 0) : null),
                  )
                  setQaRunIds((current) => [
                    ...new Set([...current, ...added.filter((r) => r.has_qa).map((r) => r.id)]),
                  ])
                } catch (error) {
                  const destination = groups.find((g) => g.id === groupId)?.name
                  throw Error(
                    `Saved to ${project?.name} / ${destination}. Reload to refresh the list. ` +
                      `Do not import again. ${describe(error)}`,
                  )
                } finally {
                  show(undefined)
                }
              }}
            />
          ) : (
            <form
              onSubmit={(e) => {
                e.preventDefault()
                const name = String(new FormData(e.currentTarget).get('name')).trim()
                void perform(async () => {
                  const isProject = formKind === 'project' || formKind === 'renameProject'
                  const rename = formKind?.startsWith('rename')
                  const path = isProject
                    ? rename
                      ? 'projects/' + pid
                      : 'projects'
                    : rename
                      ? 'groups/' + gid
                      : 'projects/' + pid + '/groups'
                  const entityResult = entity.parse(
                    await api(path, rename ? 'PATCH' : 'POST', { name }),
                  )
                  show(undefined)
                  await reload(
                    key,
                    isProject ? entityResult.id : pid,
                    isProject ? 0 : entityResult.id,
                  )
                })
              }}
            >
              <h2>
                {formKind === 'project'
                  ? 'New project'
                  : formKind === 'group'
                    ? 'New group'
                    : formKind === 'renameProject'
                      ? 'Rename project'
                      : 'Rename group'}
              </h2>
              <label>
                Name
                <input
                  name="name"
                  required
                  maxLength={60}
                  defaultValue={
                    formKind === 'renameProject'
                      ? project?.name
                      : formKind === 'renameGroup'
                        ? group?.name
                        : ''
                  }
                />
              </label>
              <button class="primary" disabled={busy}>
                Save
              </button>
            </form>
          )}
          {error && <p role="alert">{error}</p>}
        </Modal>
      )}
    </>
  )
}
function ImportForm({
  groups,
  groupId,
  projectId,
  busy,
  perform,
  report,
  api,
  registered,
}: {
  groups: Entity[]
  groupId: number
  projectId: number
  busy: boolean
  perform: (job: () => Promise<void>) => Promise<void>
  report: (error: string) => void
  api: (path: string, method?: string, data?: unknown) => Promise<unknown>
  registered: (body: string, groupId: number) => Promise<void>
}) {
  const [file, setFile] = useState<File>()
  const generation = useRef(0)
  const box = useRef<HTMLTextAreaElement>(null)
  const picker = useRef<HTMLInputElement>(null)
  useEffect(
    () => () => {
      generation.current++
    },
    [],
  )
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        const data = new FormData(e.currentTarget)
        const group = Number(data.get('group'))
        const pasted = String(data.get('json'))
        generation.current++
        void perform(async () => {
          const { max_profile_bytes: profileLimit } = z
            .object({ max_profile_bytes: z.number().int().positive() })
            .parse(await api('capabilities'))
          const requestLimit = Math.max(16 * 1024 * 1024, profileLimit + 1024 * 1024)
          if (file && file.size > requestLimit)
            throw Error('File exceeds the server request limit of ' + requestLimit + ' bytes.')
          const runs = parseFile(file ? await file.text() : pasted)
          if (runs.length > 100) throw Error('Import accepts at most 100 runs.')
          const bytes = (value: unknown) => new Blob([JSON.stringify(value)]).size
          for (const run of runs) {
            if (run.profile && bytes(run.profile) > profileLimit)
              throw Error('Profile exceeds the server limit of ' + profileLimit + ' bytes.')
            if (run.evidence && bytes(run.evidence) > 4 * 1024 * 1024)
              throw Error('Evidence exceeds 4 MiB.')
          }
          const body = JSON.stringify({ project_id: projectId, group_id: group, runs })
          if (new Blob([body]).size > requestLimit)
            throw Error('Import exceeds the server request limit of ' + requestLimit + ' bytes.')
          await registered(body, group)
        })
      }}
    >
      <h2>Import runs</h2>
      <label>
        Group
        <select name="group" required disabled={busy}>
          {groups.map((g) => (
            <option key={g.id} value={g.id} selected={g.id === groupId}>
              {g.name}
            </option>
          ))}
        </select>
      </label>
      <input
        ref={picker}
        aria-label="Choose JSON"
        type="file"
        accept=".json"
        disabled={busy}
        onChange={async (e) => {
          const selected = e.currentTarget.files?.[0]
          const tag = ++generation.current
          setFile(selected)
          report('')
          if (box.current) box.current.value = ''
          if (!selected || selected.size > 256 * 1024) return
          try {
            const text = await selected.text()
            if (tag === generation.current && box.current) box.current.value = text
          } catch (error) {
            if (tag === generation.current) report(describe(error))
          }
        }}
      />
      {file && file.size > 256 * 1024 && (
        <p>
          {file.name} ({file.size.toLocaleString()} bytes). Read when registering.
        </p>
      )}
      <textarea
        ref={box}
        name="json"
        aria-label="Run JSON"
        placeholder="Paste Run JSON or select a file"
        rows={9}
        required={!file}
        disabled={busy}
        onInput={() => {
          generation.current++
          setFile(undefined)
          if (picker.current) picker.current.value = ''
          report('')
        }}
      />
      <p>Files may include source text. Review them before storing them on the server.</p>
      <button class="primary" disabled={busy}>
        Register
      </button>
    </form>
  )
}

function Share({
  rows,
  issue,
  privateOK,
}: {
  rows: SavedRun[]
  issue: (spec: unknown) => Promise<unknown>
  privateOK: boolean
}) {
  const [url, setUrl] = useState(''),
    [busy, setBusy] = useState(false),
    [error, report] = useState('')
  const all = (field: 'args' | 'metrics') => [
    ...new Set(rows.flatMap((r) => Object.keys(r.run[field]))),
  ]
  const [metrics, setMetrics] = useState(all('metrics')),
    [args, setArgs] = useState<string[]>([]),
    [names, setNames] = useState(false)
  const linkRef = useRef<HTMLInputElement>(null)
  if (url)
    return (
      <div>
        <h2>Link created</h2>
        <input
          ref={linkRef}
          aria-label="Share URL"
          readOnly
          value={url}
          onClick={(e) => e.currentTarget.select()}
        />
        <p>Copy now. The token will not be displayed again.</p>
        <button
          class="primary"
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(url)
            } catch {
              linkRef.current?.select()
            }
          }}
        >
          Copy link
        </button>
      </div>
    )
  const invalid =
    rows.length > 32 || !rows.length || rows.some((r) => !metrics.some((m) => m in r.run.metrics))
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        const data = new FormData(e.currentTarget)
        setBusy(true)
        issue({
          title: String(data.get('title')),
          ttl_hours: Number(data.get('hours')),
          run_ids: rows.map((r) => r.id),
          include_names: names,
          metrics,
          args,
        })
          .then((body) =>
            setUrl(
              location.origin + '/#share=' + z.object({ token: z.string() }).parse(body).token,
            ),
          )
          .catch((err) => report(describe(err)))
          .finally(() => setBusy(false))
      }}
    >
      <h2>Read-only link</h2>
      <label>
        Title
        <input name="title" required maxLength={80} defaultValue="Run comparison" />
      </label>
      <label>
        Expires after
        <select name="hours">
          <option value={1}>1 hour</option>
          <option value={24} selected>
            24 hours
          </option>
          <option value={168}>7 days</option>
        </select>
      </label>
      {(['metrics', 'args'] as const).map((field) => {
        if (field === 'args' && !privateOK) return null
        const picked = field === 'metrics' ? metrics : args,
          set = field === 'metrics' ? setMetrics : setArgs
        return (
          <div key={field}>
            <small>{field}</small>
            <div class="tags">
              {all(field).map((k) => (
                <label key={k}>
                  <input
                    type="checkbox"
                    disabled={busy}
                    checked={picked.includes(k)}
                    onChange={() =>
                      set(picked.includes(k) ? picked.filter((x) => x !== k) : [...picked, k])
                    }
                  />
                  {k}
                </label>
              ))}
            </div>
          </div>
        )
      })}
      {privateOK && (
        <label>
          <input
            type="checkbox"
            disabled={busy}
            checked={names}
            onChange={() => setNames(!names)}
          />{' '}
          Include run names
        </label>
      )}
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th>Run</th>
              {metrics.map((k) => (
                <th key={k}>{k}</th>
              ))}
              {args.map((k) => (
                <th key={k}>--{k}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map(({ run, id }, i) => (
              <tr key={id}>
                <td>{names ? run.name : 'Run ' + (i + 1)}</td>
                {metrics.map((k) => (
                  <td key={k}>{run.metrics[k] ?? '—'}</td>
                ))}
                {args.map((k) => (
                  <td key={k}>{formatValue(run.args[k])}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p>
        Anyone with this link can read the selected values. Source, evidence and traces stay
        private.
      </p>
      {invalid && <p role="alert">Select up to 32 runs and at least one metric per run.</p>}
      {error && <p role="alert">{error}</p>}
      <button class="primary" disabled={busy || invalid}>
        Create link
      </button>
    </form>
  )
}
