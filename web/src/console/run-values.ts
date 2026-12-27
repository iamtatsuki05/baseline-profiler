import type { SavedRun, Scalar } from '../types'

export function formatNumber(n: number): string {
  if (Number.isInteger(n)) return n.toLocaleString('en-US')
  return Math.abs(n) < 1e-4 ? n.toExponential() : String(n)
}

export function formatValue(v: Scalar | undefined): string {
  return v === undefined ? '—' : typeof v === 'number' ? formatNumber(v) : JSON.stringify(v)
}

// Preserve measured values verbatim. Round only the derived annotation to
// avoid presenting binary subtraction noise as measured precision.
export function formatDelta(base: number, current: number): string {
  const difference = current - base
  const label = (n: number) => formatNumber(Number(n.toPrecision(6)))
  const absolute = (difference > 0 ? '+' : '') + label(difference)
  const percent = (difference / Math.abs(base)) * 100
  return Number.isFinite(percent) ? `${absolute} (${label(percent)}%)` : absolute
}

function tokens(query: string): string[] {
  const result: string[] = []
  let token = '',
    quoted = false,
    escape = false
  for (const c of query) {
    if (escape) {
      token += c
      escape = false
    } else if (quoted && c === '\\') {
      token += c
      escape = true
    } else if (c === '"') {
      quoted = !quoted
      token += c
    } else if (/\s/.test(c) && !quoted) {
      if (token) result.push(token)
      token = ''
    } else token += c
  }
  if (quoted || escape) throw Error('Unterminated JSON string in search.')
  if (token) result.push(token)
  return result
}

type Field = { namespace: 'args' | 'metrics'; key: string; name: string }
export function compileRunFilter(rows: SavedRun[], query: string): (row: SavedRun) => boolean {
  const fields = new Map<string, Field>()
  for (const row of rows) {
    for (const namespace of ['args', 'metrics'] as const) {
      for (const key of Object.keys(row.run[namespace])) {
        const name = `${namespace}.${key}`
        fields.set(name, { namespace, key, name })
      }
    }
  }
  function resolve(key: string): Field {
    const exact = key.includes('.') ? fields.get(key) : undefined
    if (exact) return exact
    const found = [...fields.values()].filter(
      (f) => (key.includes('.') ? f.name : f.key).replaceAll('-', '_') === key.replaceAll('-', '_'),
    )
    if (found.length === 1) return found[0]!
    if (!found.length) throw Error(`Unknown field: ${key}`)
    throw Error(`Ambiguous field: ${key}. Use exact args.KEY or metrics.KEY.`)
  }
  const parts = tokens(query)
  const checks: ((row: SavedRun) => boolean)[] = []
  for (let i = 0; i < parts.length; i++) {
    const token = parts[i]!
    let key: string, op: string, raw: string
    if (token.startsWith('--') && !/[=<>!]/.test(token)) {
      key = `args.${token.slice(2)}`
      op = '='
      raw = parts[++i] ?? ''
    } else {
      const comparison = token.startsWith('"')
        ? null
        : token.match(/^([^=<>!]+)(<=|>=|!=|=|<|>)(.*)$/)
      if (!comparison) {
        if (/[=<>!]/.test(token) && !token.startsWith('"'))
          throw Error('Expected field operator JSON-value.')
        const text: string = token.startsWith('"') ? JSON.parse(token) : token
        checks.push((row) =>
          JSON.stringify([row.run.name, row.run.args, row.run.metrics, row.group])
            .toLowerCase()
            .includes(text.toLowerCase()),
        )
        continue
      }
      key = comparison[1]!
      op = comparison[2]!
      raw = comparison[3]!
    }
    let wanted: unknown
    try {
      wanted = JSON.parse(raw)
    } catch {
      throw Error('Filter values must be JSON scalars; quote strings.')
    }
    if (
      !['string', 'boolean', 'number'].includes(typeof wanted) ||
      (typeof wanted === 'number' &&
        (!Number.isFinite(wanted) || Math.abs(wanted) > Number.MAX_SAFE_INTEGER))
    )
      throw Error('Filter values must be finite JSON numbers, strings or booleans.')
    if (op !== '=' && op !== '!=' && typeof wanted !== 'number')
      throw Error('Ordering requires numbers.')
    const field = resolve(key)
    checks.push((row) => {
      if (!Object.hasOwn(row.run[field.namespace], field.key)) return false
      const actual = row.run[field.namespace][field.key]
      if (actual === undefined) return false
      if (op !== '=' && op !== '!=' && typeof actual !== 'number')
        throw Error(`Ordering requires numbers: ${field.name}`)
      if (typeof actual !== typeof wanted) return false
      if (op === '=') return actual === wanted
      if (op === '!=') return actual !== wanted
      const a = actual as number,
        b = wanted as number
      return op === '<' ? a < b : op === '<=' ? a <= b : op === '>' ? a > b : a >= b
    })
  }
  return (row) => checks.every((check) => check(row))
}
