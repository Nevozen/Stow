# Browser handoff

Optional, Windows-only integration that lets Stow take over a download you
confirmed in Chrome, Edge, or Brave. For a feature overview, see the
[README](../README.md).

## Set up and use

Browser handoff is optional and Windows-only. It needs this repo's unpacked
companion; nothing is installed into your browser by Stow or its installer.

1. Connect Stow to your browser. In an installed Stow, use **Settings →
   Browser downloads → Set up → Connect**, which registers the running
   executable for every installed browser and keeps it up to date. For a
   development build, you can instead build the app, keep it open, and
   register the exact executable from PowerShell in the repo:

   ```powershell
   npm run tauri build -- --debug --no-bundle --ci
   .\scripts\Register-StowBrowser.ps1 -StowExe .\src-tauri\target\debug\stow.exe -Browser Brave
   ```

   Use `-Browser Chrome`, `-Browser Edge`, or `-Browser Brave` for the browser
   you use. Without `-Browser`, the script registers Chrome and Edge only.
   Registration is per Windows user; Brave uses the Chromium host lookup.
   Run the script again if the executable moves.
2. In `chrome://extensions`, `edge://extensions`, or `brave://extensions`, turn
   on Developer mode, choose **Load unpacked**, and select the
   `browser-extension` folder: the one the setup dialog shows (installed with
   Stow), or this repo's for a development build. Use the configured browser and profile that
   Windows opens by default.
3. For a saved link that needs the browser, use **Download now** in Stow, then
   **Continue in browser**. You can also use **Download via browser** in the
   link's actions after a browser-required attempt. In the browser, sign in
   or confirm the download (for example **Tetap download** on Drive) if the site
   asks. When the browser offers the matching file, choose **Download** in
   Stow. With companion 0.2.0 or newer, Stow then takes over the transfer: the
   companion sends the confirmed file's final URL, the cookies for that exact
   URL, the browser's User-Agent, and the referrer page's origin to Stow on
   this machine, and Stow's own engine downloads the file with full
   pause/resume and speed-limit control. The browser download is cancelled
   and erased. If the takeover check fails — the site still answers with a
   page, an error status, or the connection can't be validated — Stow falls
   back to tracking the browser transfer instead, and Pause/Resume then ask
   the browser to pause and resume it. A finished file offers
   **Add to history** instead. **Keep in browser** leaves it untracked.

If the Stow dialog does not appear, open **Stow Browser Handoff** from the
browser Extensions menu. Its toolbar popup shows whether Stow is connected,
waiting for a download, handling a handoff, or unavailable. **Connected** does
not mean Stow is waiting; choose **Continue in browser** before confirming the
file. When catching is off, choose **Continue in browser** before confirming
the file. If another download-manager extension takes the download first, Stow has
no browser transfer to track. When testing Stow, disable that extension in
the same browser profile. Reload the unpacked Stow extension after updates.

Only the next matching HTTP(S) download is eligible, for three minutes after
you choose **Continue in browser**. Stow does not import browsing history or
bypass access controls, download warnings, or provider confirmations. On a
takeover, the companion asks the browser only for the cookies of the exact
confirmed file URL and sends them — with the User-Agent and the referrer
origin — to Stow over the local native-messaging pipe. In memory they are
never logged, never shown in the interface, and are dropped when the
transfer ends or Stow closes. They are accepted only for the capture you
just approved, and only the referrer's origin leaves the browser, never the
full page address. Stow sends the saved Cookie only to the host it was
captured from — the original share-page host never sees it, though the
User-Agent and referrer still apply everywhere. A retry after a failure or
a restart uses the saved link without those headers unless a session was
saved (below), so a signed-in transfer may need the browser again. When Stow
tracks a browser transfer instead, the browser remains the transfer engine
and uses its own local download folder; its speed limit is the browser's.
Browser bytes may start arriving before the companion can pause the
transfer, and pause/resume is then forwarded to the browser. Stow can
request cancellation. If the companion or Stow disconnects, check the
browser's Downloads: an approved browser transfer may keep running, but
Stow marks its own attempt interrupted and does not start it again.

The 0.2.0 companion adds the `cookies` permission and `<all_urls>` host
access so it can read the confirmed URL's cookies and relay the final
address; the earlier companion keeps working but only offers browser
tracking. Reload the unpacked extension after pulling this change so the
new permissions take effect.

Without the companion, **Continue in browser** simply opens the page. A
private-window download or a transfer that the browser cannot hand off remains
outside Stow. To disable integration, remove the extension from your browser;
the unprivileged native registration is only used by the companion.

## Catching browser downloads

With **Catch browser downloads** on (the default), every new HTTP(S) download
you start in the browser can be offered to Stow — not only the armed handoff
above. Stow first receives only the download's origin, file name, and size,
then asks **Download with Stow?** with three choices:

- **Download now**: Stow validates the final file address and takes the
  transfer over in its own engine, exactly like a handoff takeover. If that
  validation fails, the browser keeps downloading and Stow tracks it. These
  direct captures use a hidden Browser downloads inbox internally; it never
  appears as a batch. **Save to** shows the folder the file goes to; choose
  **Change…** to save this download somewhere else without changing the
  download folder in Settings. Downloads shows the file as **Starting** right
  away while Stow opens it.
- **Add to batch**: Stow saves the original pre-redirect link into a batch you
  choose, or into a new batch whose name you can edit. No download job starts;
  the browser copy is cancelled after the link is saved. If sessions are
  remembered, the confirmed final address and headers are saved for that link.
- **Keep in browser**: the companion resumes the browser download untouched
  and Stow forgets the offer.

If the browser is set to ask where to save each file, it doesn't open its Save
As dialog while Stow asks: the companion holds the browser's file name step
until you choose. **Download now** and **Add to batch** cancel the browser copy
before the dialog would open; **Keep in browser** lets the browser ask as usual.

The companion only asks about a download that is starting right now. Browsers
report every download in their history again each time they start, and each
question starts Stow's native host, so finished, interrupted, and older
downloads are never offered, and the companion asks about at most eight
downloads at a time.

The URL, cookies, User-Agent, and referrer are sent to Stow only after you
choose **Download now** or **Add to batch**. Finished downloads, downloads the
companion cannot control, incognito downloads, non-HTTP(S) addresses, and
browser-flagged or HTML responses are left to the browser. Turn the feature
off in **Settings → Browser handoff → Catch browser downloads**; saved-link
**Continue in browser** handoffs still work when it is off.

The extension also adds a **Download with Stow** context menu item for links,
images, video, and audio. This is useful for PDFs and media that a site would
otherwise open in the browser viewer: the menu starts them as a browser
download without asking where to save it, and the normal catch prompt takes
over from there.

## Saved browser sessions

With **Remember browser sessions** on (the default), a successful takeover
saves the confirmed file URL, that URL's cookies, the browser User-Agent, and
the referrer for the link. The record is encrypted with Windows DPAPI for
your Windows account before it reaches Stow's database, so it cannot be read
by other accounts or machines. Links that have one show a small key icon in
their batch.

The next time you start, retry, or redownload such a link, Stow asks the
saved final URL first — no browser needed. If that URL answers with a page
or a permission error, Stow tries the original link with the session's
User-Agent and referrer; the saved Cookie itself only ever goes to the host
it was captured from. If both fail, the link asks for the browser again and
the stale session is deleted. A resolver handles public Google Drive and
MediaFire share pages without any session at all.

Forget a session from the link's ⋯ menu, or all of them from **Settings →
Forget saved sessions**. Turning off Remember browser sessions deletes every
saved session too.

The connection check follows the interaction pattern in the
[official Motrix extension](https://github.com/motrixapp/motrix-extension)
(MIT) and [AB Download Manager's browser integration](https://github.com/amir1376/ab-download-manager-browser-integration)
(Apache-2.0). Stow does not bundle their code, engines, or assets.
