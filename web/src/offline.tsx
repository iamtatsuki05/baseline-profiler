import { render } from 'preact'
import { Local } from './local'
import './base.css'

render(
  <Local demo token="" query={new URLSearchParams()} offline />,
  document.getElementById('app')!,
)
