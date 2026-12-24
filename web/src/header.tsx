import type { ComponentChildren } from 'preact'
export function Header({
  children,
  offline = false,
}: {
  children: ComponentChildren
  offline?: boolean
}) {
  return (
    <header class="mast">
      <a href={offline ? undefined : '/'} class="logo" aria-label="Baseline Profiler">
        <svg width="28" height="27" viewBox="0 0 30 28" fill="currentColor" aria-hidden="true">
          <path d="M0 22 7 6h6L6 22zm9 4L20 2h6L15 26zm10-4 7-12h4l-5 12z" />
        </svg>
        prof
      </a>
      {children}
    </header>
  )
}
