import { build } from 'vite'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { createHash } from 'node:crypto'
import assert from 'node:assert/strict'
import { onwarn } from './rollup'

const result = await build({
  configFile: false,
  publicDir: false,
  build: {
    write: false,
    target: 'es2022',
    cssCodeSplit: false,
    rollupOptions: {
      onwarn,
      input: resolve('src/offline.tsx'),
      output: { format: 'iife', inlineDynamicImports: true },
    },
  },
})
assert(!Array.isArray(result) && 'output' in result)
const files = result.output
const scripts = files.filter((f) => f.type === 'chunk')
const styles = files.filter((f) => f.type === 'asset' && f.fileName.endsWith('.css'))
assert(scripts.length === 1 && styles.length === 1 && files.length === 2)
const script = scripts[0].code.replace(/<\/script/gi, '<\\/script')
assert(styles[0].type === 'asset')
const style = String(styles[0].source)
assert(!/<\/style/i.test(style))
const licenses = await Promise.all(
  ['../LICENSE', 'node_modules/preact/LICENSE', 'node_modules/zod/LICENSE'].map((name) =>
    readFile(name, 'utf8'),
  ),
)
const hash = createHash('sha256').update(script).digest('base64')
const document = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-${hash}'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"><title>Baseline Profiler · Offline</title><style>${style}</style></head><body><div id="app"></div><script>${script}</script></body></html>
<!--${licenses.join('\n').replaceAll('--', '- -')}-->\n`
await mkdir('offline', { recursive: true })
await writeFile('offline/baseline-profiler.html', document)
