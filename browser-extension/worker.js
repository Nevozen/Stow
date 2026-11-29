import { connectionStatus, follow } from './handoff.js'

chrome.downloads.onCreated.addListener((download) => {
  if (!download.incognito && !download.byExtensionId) {
    void follow(chrome, download.id)
  }
})

// Say hello once when the companion is installed or updated, so an open Stow
// setup dialog can confirm the connection straight away.
chrome.runtime.onInstalled.addListener(() => {
  void connectionStatus(chrome)
})
