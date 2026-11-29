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
Changes to the folder apply to newly queued attempts. File names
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

## Local data

Only one copy of Stow runs at a time. Opening it again brings the running
window to the front, because a second copy would treat the first copy's
downloads as interrupted.

The application ID is `com.nevozen.stow`. On Windows the library is
`%LOCALAPPDATA%\com.nevozen.stow\stow.sqlite3`. It includes original URLs,
including query strings, in unencrypted local storage. Protect the app data
directory as you would any file containing private links. Preserve the app ID
across upgrades so Stow can find the existing library.
