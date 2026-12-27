export const colors = ['#c2f87a', '#71cafa', '#b29aff', '#ffa36f', '#f1cc71']
export function download(name: string, data: unknown) {
  const url = URL.createObjectURL(
    new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' }),
  )
  const a = document.createElement('a')
  a.href = url
  a.download = name
  a.click()
  URL.revokeObjectURL(url)
}
export function Empty({ children }: { children: string }) {
  return <div class="pc-empty">{children}</div>
}
