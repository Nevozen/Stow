import { connectionStatus } from './handoff.js'

const messages = {
  ready: ['Connected', 'Not waiting yet. In Stow, choose Download via browser on a saved link, then Continue in browser.'],
  watching: ['Waiting for a download', 'Start the file download on the site. Stow will ask before tracking it.'],
  busy: ['Handoff in progress', 'Check Stow for the confirmation or transfer progress.'],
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
