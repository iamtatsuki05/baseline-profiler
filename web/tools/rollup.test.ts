import { expect, it, vi } from 'vitest'
import { onwarn } from './rollup'

it('fails a build on invalid annotations and keeps the diagnostic', () => {
  const warning = { code: 'INVALID_ANNOTATION', message: 'module.js (4:1): misplaced annotation' }
  expect(() => onwarn(warning, vi.fn())).toThrow('INVALID_ANNOTATION: ' + warning.message)
})

it('passes other warnings to the bundler unchanged', () => {
  const warn = vi.fn()
  const warning = { code: 'PLUGIN_WARNING', message: 'plugin diagnostic' }
  onwarn(warning, warn)
  expect(warn).toHaveBeenCalledExactlyOnceWith(warning)
})
