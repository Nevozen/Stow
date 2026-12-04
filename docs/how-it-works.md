# How Stow downloads

Details of the transfer engine, pause and resume, share-page handling, and
local storage. For a feature overview, see the [README](../README.md).

## Transfers

Saving links does not contact the host or start any transfer. Use Download on
one link, Download now from the add dialog, or confirm Download selected/all.
Finished links stay in their batches. Stow keeps attempts separate from saved
links and does not start any transfers on reopen.

Direct HTTP/HTTPS transfers use the Windows Downloads folder by default.
Settings can choose another existing folder, a concurrency limit of 1–5
(default: 2), up to 16 connections per download (default: 8), and a download
speed limit (16 KiB/s to 1 GiB/s or unlimited) that applies to running
transfers immediately and is shared across all of them.
Changes to the folder apply to newly queued attempts. The **Start downloads**
prompt for Download selected/all and the browser **Download now** prompt show
where the files go under **Save to**; **Change…** picks another folder for just
those downloads. File names
are sanitized and collisions get a new name. Pending transfers start
highest-priority first, FIFO within a priority; priority changes never
interrupt a running transfer.

When a fresh response reports a total of at least 2 MiB, advertises
`Accept-Ranges: bytes`, carries a strong validator, and uses identity encoding,
the transfer splits into as many segments as the connections setting allows,
preallocates the partial file, and lets finished connections steal halves of
the slowest remaining segment. A server that refuses extra connections simply
gets fewer; the download continues on the connections that work. That includes
extra connections answered with 403, 416, or a plain 200 for the same file;
503, 429, and similar busy answers are retried with backoff first. Resumed
transfers reopen every unfinished segment with a checked Range request.

The preallocated partial is an NTFS sparse file, so a connection writing near
the end of a large file doesn't make Windows zero-fill everything before it.
On volumes without sparse files (FAT32, exFAT), Stow downloads over a single
sequential connection instead. File writes and the final flush run off the
interface threads. Pause and Cancel take effect within a moment; the row shows
"Pausing…" or "Canceling…" until the transfer has stopped.

Known share pages and detected HTML responses are not saved as files. Public
Google Drive and MediaFire share links are resolved in-app (confirmation forms
and scrambled download buttons), so many public files download without a
browser; anything the resolver cannot turn into a file still asks for the
browser. The direct engine makes
connections without system proxy settings and does not decode compressed HTTP
responses.

Any direct transfer can pause, including queued ones. When the server supplies
a known length, byte ranges, and a validator (a strong ETag or a Last-Modified
date), the download is resumable: its partial file is kept and resume continues
with a range request checked against that validator. Otherwise pause is still
available: the partial is discarded and resume restarts from the beginning,
with a warning before you confirm. When a server doesn't report a total, Stow
shows bytes received without a percentage.

### Dropped connections and resume

When a connection drops, stalls for 30 seconds, or the server answers that it
is busy (408, 429, or 5xx), Stow reconnects on its own and continues from the
last byte it received, like IDM, FDM, and aria2. It tries up to 12 times in a
row, waiting 2, 4, 8, 15, 30, and then 60 seconds between tries (about eight
minutes in all); any progress resets the count. The row shows "Connection
lost, reconnecting in …" meanwhile. A download that can't resume is never
restarted silently: it fails instead.

A resumable download that still fails, or that stops because Stow quits or the
computer shuts down, keeps its partial file. Its row shows how much was kept,
and **Resume** continues the same job from there, also after Stow restarts.
**Start over** deletes the kept part and downloads again from zero; removing
the job from the list or cancelling it deletes the part too. If the server no
longer has the same file (its validator changed), the kept part is discarded
rather than mixed with the new file, and the job asks you to start over.

While a download runs, Stow records how far it got about every five seconds,
after flushing those bytes to disk, so even a crash or power loss resumes from
close to where it stopped. Partial files are named `.stow-*.part` and sit next
to the finished files in the download folder. Their resume records (the file's
confirmed address, its validator, and the progress of each connection) are
encrypted with Windows DPAPI in the library. A browser takeover with **Remember
browser sessions** off keeps its record in memory only, so it can resume until
Stow quits. Stow never contacts a host on launch; resuming is your choice.

Closing the window hides Stow in the notification area; quitting from the tray
with work in progress asks whether to keep Stow open or stop and quit.

## Windows integration

Closing Stow's window never quits the app: the window hides and Stow keeps
running from the notification area (the tray, often behind the ^ overflow). The
minimize button remains a normal taskbar minimize. To quit, right-click the
Stow tray icon and choose **Quit Stow**. If transfers are still active, Stow
shows the window and asks before stopping them.

Stow's window is a WebView2 page, and WebView2 can keep rendering when only its
window is hidden. So Stow in the tray runs without one: a launch at sign-in
doesn't create the window until you open it (from the tray, a second launch, or
a browser download offer), and closing the window also hides its WebView so the
page stops rendering until you open it again.

**Start with Windows** is on by default. At sign-in Windows launches Stow with
`--background`, which keeps it in the tray instead of opening its window. The
setting writes the current executable to Stow's per-user Run registry entry,
refreshes it on every launch, and removes it when turned off or when Stow is
uninstalled. Launching Stow normally still opens its window, and opening a
second copy focuses the running one.

Stow checks GitHub releases for updates. If automatic checks are on, the first
silent check runs shortly after launch and then about once a day; **Check for
updates** in Settings or the tray checks immediately. When you choose
**Update now**, the downloaded installer is verified against the release
signature before installation, and automatic checks never install anything by
themselves. Installing an update stops active transfers, closes Stow, and
relaunches it after the installer finishes; interrupted downloads can be
retried afterwards.

## Local data

Only one copy of Stow runs at a time: the library is locked while it's open,
and opening Stow again brings the running window to the front.

The application ID is `com.nevozen.stow`. On Windows the library is
`%LOCALAPPDATA%\com.nevozen.stow\stow.sqlite3`. It includes original URLs,
including query strings, in unencrypted local storage. Protect the app data
directory as you would any file containing private links. Preserve the app ID
across upgrades so Stow can find the existing library.
