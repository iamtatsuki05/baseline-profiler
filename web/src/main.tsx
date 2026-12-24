import { render } from 'preact'
import './base.css'
const target = document.getElementById('app')!
const query = new URLSearchParams(location.search)
function fail() {
  target.textContent = 'Unable to open this view. Check the link or restart the server.'
}
async function start() {
  if (location.hash.startsWith('#share')) {
    const { Shared } = await import('./shared')
    render(<Shared token={location.hash.slice(7)} />, target)
  } else if (query.has('demo') || query.has('local') || location.hash.startsWith('#view=')) {
    const { Local } = await import('./local')
    render(<Local demo={query.has('demo')} token={location.hash.slice(6)} query={query} />, target)
  } else {
    const { Admin } = await import('./admin')
    render(<Admin />, target)
  }
}
window.addEventListener('hashchange', () => location.reload())
start().catch(fail)
