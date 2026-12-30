import { build } from 'vite'
import { basename, resolve } from 'node:path'
import { cp, copyFile } from 'node:fs/promises'
import { onwarn } from './rollup'
const dest = resolve('../pages')
await build({
  configFile: false,
  root: resolve('project'),
  base: './',
  build: {
    outDir: dest,
    emptyOutDir: true,
    target: 'es2022',
    rollupOptions: {
      onwarn,
      input: [resolve('project/index.html'), resolve('project/demo/index.html')],
    },
  },
})
await cp('../site', dest + '/docs', {
  recursive: true,
  filter: (source) => basename(source) !== '.vite',
})
// GitHub Pages serves 404s at arbitrary depths. MkDocs assumes the domain root.
await copyFile(dest + '/404.html', dest + '/docs/404.html')
for (const [source, file] of [
  ['project/report.json', 'report.json'],
  ['../demo/preview.png', 'poster.png'],
  ['../demo/baseline-profiler-demo.mp4', 'demo.mp4'],
  ['../demo/baseline-profiler-demo.vtt', 'demo.vtt'],
  ['../demo/baseline-profiler-demo.ja.vtt', 'demo.ja.vtt'],
  ['offline/baseline-profiler.html', 'baseline-profiler.html'],
  ['node_modules/@fontsource-variable/manrope/LICENSE', 'Manrope-LICENSE.txt'],
  ['node_modules/@fontsource/ibm-plex-mono/LICENSE', 'Plex-LICENSE.txt'],
  ['node_modules/preact/LICENSE', 'Preact-LICENSE.txt'],
  ['node_modules/zod/LICENSE', 'Zod-LICENSE.txt'],
])
  await copyFile(source, dest + '/' + file)
