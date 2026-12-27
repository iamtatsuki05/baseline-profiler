import type { Rollup } from 'vite'

export const onwarn: Rollup.WarningHandlerWithDefault = (warning, warn) => {
  if (warning.code === 'INVALID_ANNOTATION') {
    throw new Error(`${warning.code}: ${warning.message}`)
  }
  warn(warning)
}
