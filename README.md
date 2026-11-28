# Stow

Stow is a Windows-first, local desktop workspace for collecting download links
in batches and choosing what to download later. It opens directly to Batches.

## Current features

- Create automatically numbered batches, then rename, search, or delete them.
- Save HTTP/HTTPS links offline, including Google Drive and MediaFire share
  pages. Add one link or review a newline-separated paste before saving. Single
  duplicates require confirmation; bulk paste skips duplicates and invalid URLs.
- Label, search, and reorder links. Switch between list and card views without
  losing selection. Copy the original link or open it in your default browser.
- See live transfers in Downloads and successful attempts in Completed. Pause
  and resume transfers, pause or resume them all, filter by state, sort and
  search the list, set a live global speed limit, watch per-transfer speed and
  ETA, clear stopped attempts, and open the download folder. Open or reveal a
  completed file explicitly, or double-click a row (program-type files still ask
  first). A missing file does not erase history.
- Speed transfers up with multiple connections per download (1–16, default 8)
  when the server allows ranges; workers share the limit and steal work.
  Reorder the queue with per-transfer High/Normal/Low priority — running
  transfers are never preempted.
- Rename a transfer at the Stow prompt or later from its menu; rename or move a
  completed file on disk, or delete it to the Recycle Bin. Every row has a
  right-click context menu with the same actions as its ⋯ menu.
- Optionally hand off a Chrome, Edge, or Brave download to Stow after confirming
  it on the website. Stow shows its own confirmation, progress, and batch
  history, and can remember the session so the next attempt needs no browser.
  Public Google Drive and MediaFire share links resolve directly.
- Persist batches, links, order, transfer history, and settings in local SQLite.
  The Batches overview shows as a list or a grid with optional cover thumbnails.

Saving links does not contact the host or start any transfer. Use Download on
one link, Download now from the add dialog, or confirm Download selected/all.
Finished links stay in their batches. Stow keeps attempts separate from saved
links and does not start any transfers on reopen.

Direct HTTP/HTTPS transfers use the Windows Downloads folder by default.
Settings can choose another existing folder, a concurrency limit of 1–5
(default: 2), up to 16 connections per download (default: 8), and a download
speed limit (16 KiB/s to 1 GiB/s or unlimited) that applies to running
transfers immediately and is shared across all of them.
Changes to the folder apply to newly queued attempts. File names
are sanitized and collisions get a new name. Pending transfers start
highest-priority first, FIFO within a priority; priority changes never
interrupt a running transfer.

When a fresh response reports a total of at least 2 MiB, advertises
`Accept-Ranges: bytes`, carries a strong validator, and uses identity encoding,
the transfer splits into as many segments as the connections setting allows,
preallocates the partial file, and lets finished connections steal halves of
the slowest remaining segment. A server that refuses extra connections simply
gets fewer; the download continues on the connections that work. Resumed
transfers reopen every unfinished segment with a checked Range request.

Known share pages and detected HTML responses are not saved as files. Public
Google Drive and MediaFire share links are resolved in-app (confirmation forms
and scrambled download buttons), so many public files download without a
browser; anything the resolver cannot turn into a file still asks for the
browser. The direct engine makes
connections without system proxy settings and does not decode compressed HTTP
responses.

Any direct transfer can pause in the same session, including queued ones. When
the server supplies a known length, byte ranges, and a validator (a strong ETag
or a Last-Modified date), pause keeps the partial file and resume continues
with a range request checked against it. Otherwise pause is still available:
the partial is discarded and resume restarts from the beginning, with a warning
before you confirm. If the server cannot confirm the same file on resume, retry
starts over. When a server doesn't report a total, Stow shows bytes received
without a percentage. Pause is in-session only: after Stow exits, retry the
interrupted attempt instead. On close with work in progress, choose to
stay or stop and exit. Stow cleans up its partial files on cancellation or normal
exit. A hard process termination can leave `.stow-*.part` files in the
destination. The next launch records interrupted attempts without touching those
files or recontacting the host; retry is explicit.

## Track a browser download

Browser handoff is optional and Windows-only. It needs this repo's unpacked
companion; nothing is installed into your browser by Stow or its installer.

1. Build the current app and keep it open. From PowerShell in the repo, register
   the exact executable you are running. For a regular debug build:

   ```powershell
   npm run tauri build -- --debug --no-bundle --ci
   .\scripts\Register-StowBrowser.ps1 -StowExe .\src-tauri\target\debug\stow.exe -Browser Brave
   ```

   Use `-Browser Chrome`, `-Browser Edge`, or `-Browser Brave` for the browser
   you use. Without `-Browser`, the script registers Chrome and Edge only.
   Registration is per Windows user; Brave uses the Chromium host lookup.
   Run the script again if the executable moves.
2. In `chrome://extensions`, `edge://extensions`, or `brave://extensions`, turn
   on Developer mode, choose **Load unpacked**, and select this repo's
   `browser-extension` folder. Use the configured browser and profile that
   Windows opens by default.
3. In Stow, use **Download now** on a saved URL that needs the browser, then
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
file. If another download-manager extension takes the download first, Stow has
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

Without the companion, **Continue in browser** simply opens the page. An
ordinary browser download, a private-window download, or a transfer that the
browser cannot hand off remains outside Stow. To disable integration, remove
the extension from your browser; the unprivileged native registration is
only used by the companion.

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

## Develop on Windows

- Node.js 24 and npm.
- Stable Rust (1.90 or newer) for Windows MSVC, with `rustfmt` and `clippy`.
- Visual Studio Build Tools with Desktop development with C++ and a recent
  Windows SDK, and Microsoft Edge WebView2 Runtime. See
  [Tauri's Windows prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
npm ci
npm run tauri dev
```

`npm run dev` starts the frontend development server only. Stow needs its
Tauri backend; use `npm run tauri dev` for the actual application.

## Checks and builds

```sh
npm run lint
npm run typecheck
npm test
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
npm run tauri build -- --no-bundle --ci
```

To smoke-test the native WebView2 app locally, run
`npm run tauri build -- --debug --no-bundle --ci` followed by
`npm run test:desktop`. The tests start and stop their own process, temporary
library, and WebView2 profiles. They use local HTTP fixtures and exercise
native messaging without installing anything in the browser. Run them in an
interactive Windows desktop session. Set
`STOW_CAPTURE_SCREENSHOTS=1` to capture test fixtures in `test-results/`.
Set `STOW_TEST_EDGE` to the full path to `msedge.exe` or `STOW_TEST_BRAVE`
to `brave.exe` to also run the corresponding browser test. Each uses a fresh
profile, a temporary test-only native messaging registration, and a local
attachment that requires a browser session and site confirmation. These tests
check the companion popup and handoff without using your normal browser profile.

Run `npm run tauri build -- --ci` to build the unsigned Windows NSIS installer
under `src-tauri/target/release/bundle/nsis/`. Windows CI runs the desktop smoke
tests and builds the installer without publishing it. Windows x64 is the tested
target; other platforms are not supported yet. No distribution license has been
designated for Stow. Dependencies have their own licenses: Tauri and Reqwest
offer Apache-2.0 or MIT, React and rusqlite use MIT, Lucide uses ISC, and SQLite
is public domain.

The application ID is `com.nevozen.stow`. On Windows the library is
`%LOCALAPPDATA%\com.nevozen.stow\stow.sqlite3`. It includes original URLs,
including query strings, in unencrypted local storage. Protect the app data
directory as you would any file containing private links. Preserve the app ID
across upgrades so Stow can find the existing library.
