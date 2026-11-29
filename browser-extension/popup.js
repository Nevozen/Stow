import { connectionStatus } from './handoff.js'

const messages = {
  ready: ['Connected', 'Catching browser downloads is off in Stow Settings. Saved links can still use Continue in browser.'],
  watching: ['Waiting for a download', 'Start the file download on the site. Stow will ask before tracking it.'],
  busy: ['Handoff in progress', 'Check Stow for the confirmation or transfer progress.'],
  catching: ['Connected', 'New downloads you start in this browser are offered to Stow. You can turn this off in Stow Settings.'],
  unavailable: ['Stow unavailable', 'Open Stow and try again. If it is already open, update Stow and register the companion for this browser again.'],
}

const state = document.querySelector('#state')
const guidance = document.querySelector('#guidance')
const refresh = document.querySelector('#refresh')

async function check() {
  refresh.disabled = true
  state.textContent = 'Checking connection...'
  guidance.textContent = ''
  const [title, detail] = messages[await connectionStatus(chrome)]
  state.textContent = title
  guidance.textContent = detail
  refresh.disabled = false
}

refresh.addEventListener('click', check)
void check()
