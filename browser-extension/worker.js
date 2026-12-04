import { connectionStatus, follow, holdFilename, isNewDownload } from './handoff.js'

// The browser also reports its whole download history here when it starts.
chrome.downloads.onCreated.addListener((download) => {
  if (isNewDownload(download)) void follow(chrome, download.id)
})

// Keep the browser's Save As dialog closed while Stow asks what to do.
chrome.downloads.onDeterminingFilename.addListener((download, suggest) => holdFilename(download, suggest))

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
  // Stow takes this one, so the browser doesn't ask where to save it.
  void chrome.downloads.download({ url, saveAs: false }).then((id) => {
    if (id !== undefined) void follow(chrome, id)
  })
})
