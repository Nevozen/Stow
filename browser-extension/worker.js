import { follow } from './handoff.js'

chrome.downloads.onCreated.addListener((download) => {
  if (!download.incognito && !download.byExtensionId) {
    void follow(chrome, download.id)
  }
})
