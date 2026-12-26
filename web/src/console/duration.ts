export function duration(ns: number, step?: number): string {
  if (ns < 1e3) return `${Math.round(ns)} ns`
  const [scale, unit, digits] =
    ns >= 1e9 ? [1e9, 's', 2] : ns >= 1e6 ? [1e6, 'ms', 2] : [1e3, 'µs', 1]
  const precision = step
    ? Math.max(digits, Math.ceil(Math.log10(scale / Math.max(1, step))))
    : digits
  return `${(ns / scale).toFixed(precision)} ${unit}`
}
