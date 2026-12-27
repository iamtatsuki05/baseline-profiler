import { useLayoutEffect, useRef, useState } from 'preact/hooks'
import { Console } from './console'
import { asRows, parseEntries, parseLocalFile } from './data'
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
  const generation = useRef(0)
  useLayoutEffect(() => {
    const current = ++generation.current
    async function load() {
      if (token) {
        const response = await fetch('/view-data', {
          headers: { Authorization: 'Bearer ' + token },
          redirect: 'error',
          cache: 'no-store',
        })
        if (!response.ok) throw Error('View not available')
        if (current !== generation.current) return
        const data = await response.json()
        if (current === generation.current) setRows(asRows(parseEntries(data)))
      } else if (demo) {
        const data = await import('../../research/qa/demo.json')
        if (current === generation.current)
          setRows(asRows(parseEntries(data.default), 'Extractive QA', 'Synthetic passages'))
      }
    }
    load().catch(() => {
      if (current === generation.current)
        setMessage('Unable to load runs. Check the data and view link.')
    })
    return () => {
      generation.current++
    }
  }, [demo, token])
  async function read(files: FileList | null) {
    if (!files?.length) return
    const current = ++generation.current
    try {
      const all = await Promise.all(
        Array.from(files, async (f) => {
          const text = await f.text()
          return current === generation.current ? parseLocalFile(text) : []
        }),
      )
      if (current !== generation.current) return
      setRows(asRows(all.flat()))
      // A new file set must not inherit the previous selection.
      setImportId((id) => id + 1)
      setMessage('')
    } catch {
      if (current === generation.current) setMessage('Cannot load file. Use Run JSON from prof.')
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
          initialRun={importId === 0 && query.has('run') ? Number(query.get('run')) : undefined}
          initialEvent={
            importId === 0 && query.has('event') ? Number(query.get('event')) : undefined
          }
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
