import { connectionStatus, follow } from './handoff.js'

chrome.downloads.onCreated.addListener((download) => {
  if (!download.incognito && !download.byExtensionId) {
    void follow(chrome, download.id)
  }
})

// Say hello once when the companion is installed or updated, so an open Stow
// setup dialog can confirm the connection straight away.
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({
    id: 'download-with-stow',
    title: 'Download with Stow',
    contexts: ['link', 'image', 'video', 'audio'],
  })
  void connectionStatus(chrome)
})

chrome.contextMenus.onClicked.addListener((info) => {
  if (info.menuItemId !== 'download-with-stow') return
  const url = info.linkUrl ?? info.srcUrl
  try {
    const parsed = new URL(url)
    if (!['http:', 'https:'].includes(parsed.protocol) || parsed.username || parsed.password) return
  } catch {
    return
  }
  void chrome.downloads.download({ url }).then((id) => {
    if (id !== undefined) void follow(chrome, id)
  })
})
