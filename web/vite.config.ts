import { defineConfig } from 'vite'
import { fileURLToPath } from 'node:url'
import { onwarn } from './tools/rollup'
export default defineConfig({
  server: {
    host: '127.0.0.1',
    fs: {
      allow: [
        fileURLToPath(new URL('.', import.meta.url)),
        fileURLToPath(new URL('../research/qa/demo.json', import.meta.url)),
      ],
    },
    proxy: { '/api': 'http://127.0.0.1:8787' },
  },
  build: { target: 'es2022', manifest: true, rollupOptions: { onwarn } },
})
