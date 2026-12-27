import { useEffect, useState } from 'preact/hooks'
import { z } from 'zod'
import { Header } from './header'
import { formatValue } from './console/run-values'
import './workspace.css'

const snapshot = z.object({
  expires_at: z.number().int(),
  snapshot: z.object({
    schema: z.literal(1),
    title: z.string(),
    runs: z.array(
      z.strictObject({
        name: z.string(),
        args: z.record(z.string(), z.union([z.string(), z.number(), z.boolean()])),
        metrics: z.record(z.string(), z.number()),
      }),
    ),
  }),
})
export function Shared({ token }: { token: string }) {
  const [data, setData] = useState<z.infer<typeof snapshot>>()
  const [failed, fail] = useState(false)
  useEffect(() => {
    let live = true,
      timer: number | undefined
    async function refresh() {
      try {
        if (!/^[a-f0-9]{64}$/.test(token)) throw Error()
        const response = await fetch('/api/v1/shared', {
          headers: { Authorization: 'Bearer ' + token },
          redirect: 'error',
          cache: 'no-store',
        })
        if (!response.ok) throw Error()
        const result = snapshot.parse(await response.json())
        if (!live) return
        setData(result)
        timer = window.setTimeout(refresh, 60000)
      } catch {
        if (live) {
          setData(undefined)
          fail(true)
        }
      }
    }
    void refresh()
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [token])
  const rows = data?.snapshot.runs ?? []
  const [query, setQuery] = useState('')
  const [metric, setMetric] = useState('')
  const metrics = Array.from(new Set(rows.flatMap((r) => Object.keys(r.metrics))))
  const keys = Array.from(new Set(rows.flatMap((r) => Object.keys(r.args))))
  const focus = metric || metrics[0]
  const max = Math.max(1, ...rows.map((r) => Math.abs(r.metrics[focus] ?? 0)))
  return (
    <>
      <Header>Read-only snapshot</Header>
      <main class="public">
        {failed ? (
          <p role="alert">This link is unavailable or expired.</p>
        ) : !data ? (
          <p>Loading…</p>
        ) : (
          <>
            <h1>{data.snapshot.title}</h1>
            <p>Available until {new Date(data.expires_at * 1000).toLocaleString()}</p>
            <div class="manage">
              <input
                aria-label="Filter"
                placeholder="Filter runs…"
                value={query}
                onInput={(e) => setQuery(e.currentTarget.value)}
              />
              <select
                value={focus}
                aria-label="Metric"
                onChange={(e) => setMetric(e.currentTarget.value)}
              >
                {metrics.map((k) => (
                  <option key={k}>{k}</option>
                ))}
              </select>
            </div>
            <div class="scroll">
              <table>
                <thead>
                  <tr>
                    <th>Run</th>
                    <th>{focus}</th>
                    {keys.map((k) => (
                      <th key={k}>--{k}</th>
                    ))}
                    {metrics
                      .filter((k) => k !== focus)
                      .map((k) => (
                        <th key={k}>{k}</th>
                      ))}
                  </tr>
                </thead>
                <tbody>
                  {rows
                    .filter((r) => JSON.stringify(r).toLowerCase().includes(query.toLowerCase()))
                    .map((r, i) => (
                      <tr key={i}>
                        <td>{r.name}</td>
                        <td>
                          <span class="meter">
                            <i
                              style={{ width: (Math.abs(r.metrics[focus] ?? 0) / max) * 100 + '%' }}
                            />
                          </span>
                          {r.metrics[focus] ?? '—'}
                        </td>
                        {keys.map((k) => (
                          <td key={k}>{formatValue(r.args[k])}</td>
                        ))}
                        {metrics
                          .filter((k) => k !== focus)
                          .map((k) => (
                            <td key={k}>{r.metrics[k] ?? '—'}</td>
                          ))}
                      </tr>
                    ))}
                </tbody>
              </table>
            </div>
          </>
        )}
      </main>
    </>
  )
}
