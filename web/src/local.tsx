import { useEffect, useRef, useState } from 'preact/hooks'
import { Console } from './console'
import { asRows, parseRuns, parseFile } from './data'
import type { SavedRun } from './types'
import { Header } from './header'
export function Local({
  offline = false,
  demo,
  token,
  query,
}: {
  offline?: boolean
  demo: boolean
  token: string
  query: URLSearchParams
}) {
  const [rows, setRows] = useState<SavedRun[]>([])
  const [importId, setImportId] = useState(0)
  const [message, setMessage] = useState('')
  const file = useRef<HTMLInputElement>(null)
  useEffect(() => {
    let active = true
    async function load() {
      if (token) {
        const response = await fetch('/view-data', {
          headers: { Authorization: 'Bearer ' + token },
          redirect: 'error',
          cache: 'no-store',
        })
        if (!response.ok) throw Error('View not available')
        if (active) setRows(asRows(parseRuns(await response.json())))
      } else if (demo) {
        const data = await import('../../research/qa/demo.json')
        if (active) setRows(asRows(parseRuns(data.default), 'Extractive QA', 'Synthetic passages'))
      }
    }
    load().catch(() => setMessage('Unable to load runs. Check the data and view link.'))
    return () => {
      active = false
    }
  }, [demo, token])
  async function read(files: FileList | null) {
    if (!files?.length) return
    try {
      const all = await Promise.all(Array.from(files, async (f) => parseFile(await f.text())))
      setRows(asRows(all.flat()))
      // Local IDs start at one in each file set. Never reuse the previous selection.
      setImportId((id) => id + 1)
      setMessage('')
    } catch {
      setMessage('Cannot load file. Use Run JSON from prof.')
    }
  }
  return (
    <>
      <Header offline={offline}>
        {offline ? (
          <span>Offline</span>
        ) : (
          <>
            <a href="/?demo">Demo</a>
            <a href="/?local">Local files</a>
            <a href="/">Server</a>
          </>
        )}
      </Header>
      <input
        hidden
        type="file"
        accept=".json"
        multiple
        ref={file}
        onChange={(e) => {
          void read(e.currentTarget.files)
          e.currentTarget.value = ''
        }}
      />
      {message && <p role="alert">{message}</p>}
      {rows.length ? (
        <Console
          key={importId}
          records={rows}
          onImport={() => file.current?.click()}
          initialRun={importId === 0 ? Number(query.get('run')) || 1 : 1}
          initialEvent={importId === 0 && query.has('event') ? Number(query.get('event')) : undefined}
        />
      ) : (
        <div class="gate">
          <h1>Open a run</h1>
          <p>Explore local JSON files in this browser.</p>
          <button onClick={() => file.current?.click()}>Choose files</button>
        </div>
      )}
    </>
  )
}
