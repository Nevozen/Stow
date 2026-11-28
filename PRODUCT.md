# Stow — Product Requirements

Status: proposed MVP specification | Product name: Stow

## 1. Vision

Collect now. Download later.

Stow is a minimal, local-first, batch-first desktop download manager. It separates collecting and organizing download links from actually transferring files. The primary experience is a persistent library of batches, not an active-download dashboard. Users can plan downloads around limited data, time and storage without starting a transfer accidentally.

Example: a user has five authorized course archives or season files on different file hosts. They create a batch, save each URL, label each item, and download only the items they want now. The remaining links stay available after restarting the app. Stow supports legitimate downloadable content; it does not bypass host access controls.

## 2. Audience and scope

- Individual desktop users managing collections of downloads, including people with limited data plans.
- Windows first; keep portable architecture for future macOS/Linux support. Do not claim support on untested OSes.
- Local first: no account, cloud database, billing, analytics, backend service, or internet dependency for library management.
- MVP supports direct HTTP/HTTPS file transfers and saving arbitrary valid HTTP/HTTPS links. Google Drive, MediaFire and similar landing/share pages can be saved; public share pages resolve in-app where possible, and everything else falls back to the browser.
- The application must work as a real desktop application, not a website-only mockup. No fake download progress or placeholder controls presented as working.

## 3. Navigation

- Batches (default): collection overview and batch detail, with search and creation.
- Downloads: actual queued, active, paused, failed and interrupted transfers.
- Completed: completed transfer history; open file or reveal folder when available.
- Settings: download directory, transfer concurrency, connections per download, a global download speed limit, remembered browser sessions, appearance, and default views.

No separate analytics dashboard or redundant navigation.

## 4. Batch workflows

### Create and organize

- `New batch` creates an empty, persistent batch with automatic name `Batch 1`, `Batch 2`, etc. A monotonically increasing counter prevents reuse after deletion. Creation opens its detail immediately, with an editable title and the Add link field available.
- User may rename the batch immediately or later. Trim input, reject empty labels, allow duplicate display names with independent IDs.
- Overview shows name, item count, completed-item count, updated date, and an optional progress indicator representing completed items / all saved items (not byte progress). Empty batches display zero progress. The overview can show as a list or a thumbnail grid; each batch may carry a user-picked cover image stored locally.
- User can search by batch title and item label/host, rename, and delete. Deletion requires confirmation if it contains items. Never delete local downloaded files as a side effect. Block deletion during nonterminal transfers until the user explicitly cancels them.

### Add links

- In a batch detail, click `Add link` (plus/link icon). Enter or paste a URL. Optional custom label. The default action is `Add to batch`; `Download now` is a distinct explicit action.
- `Add to batch` validates and saves the URL locally only. It MUST NOT enqueue, download, prefetch, probe, or contact the host. It must work offline. No background metadata fetching on add, paste, view, or restart.
- `Download now` saves the item, then requests a transfer for that item only. If a supported direct transfer cannot be determined safely, present a clear fallback rather than pretending it started.
- Reopen add-link UI or keep a clearly labeled add-another affordance after saving. Bulk paste (newline-separated) is supported in the MVP after the single-link workflow is working. Validate each line, preview invalid and duplicate entries, and add valid selected entries only; never start a download from bulk paste automatically.
- Accept only valid HTTP/HTTPS URLs. Reject credentials in URL authority and malformed URLs. Preserve original URL exactly (apart from surrounding whitespace), including query parameters and fragment. Use exact trimmed URL equality for duplicate warnings within the same batch; never normalize signed query strings or silently replace existing links. Allow explicitly confirmed duplicates or skip them. Same URL can belong to different batches.
- Default display label: safely decoded final meaningful path segment or host if none; never show a signed query token as the default label. Custom label is independent of the URL and real on-disk filename.
- Item controls: edit label, copy original URL, open in browser, remove from batch, reorder, download. URL editing is optional after core MVP; if implemented, disallow during nonterminal transfers and clear old URL-derived metadata without modifying historical jobs.
- Removing an item does not delete its local files. Historical jobs may retain a minimal detached snapshot. Block removal while an associated job is nonterminal, until explicitly canceled.

### Views and selection

- The same batch data can be viewed as List or Grid/Card. Persist preference. Both views expose the same essential actions and allow selection. Switching must not lose labels, ordering, selection, or job states.
- List is default. Each item shows label, host, optional known size, state and actions. Card view uses generic file icon (no remote images), label, host, optional size, state and actions.
- Reordering persists; provide keyboard-accessible move up/down even if drag-and-drop is added later.
- User can download one item, Download selected, or Download all. The latter two require an explicit confirmation showing number of eligible items, known sizes if any, and number with unknown sizes. Skip completed and already queued/active/paused items by default. Failed or interrupted jobs are retried explicitly; canceled ones may be started again. Never silently restart completed files.
- Completed items stay visible in their batch with a completed indicator. Batch library is not consumed by downloading. Provide an explicit re-download action, with destination collision protection.

## 5. Downloads and state

- A saved item is not a download job. Keep link records and transfer attempts distinct.
- Job states: queued, downloading, paused, completed, failed, canceled, interrupted, requires_browser. Use explicit engine events and valid state transitions; store real byte counts and errors. Show unknown totals as unknown and progress as indeterminate; never invent estimates.
- Downloading supports actual progress, pause/resume, cancel, retry, and completion. Pause applies to any queued or running direct (HTTP) job. When the server provides a known length, byte ranges, and a validator (strong ETag or Last-Modified), pause keeps the partial file and resume continues with a checked range request; otherwise pause discards the partial and resume restarts from the beginning — the user confirms before losing progress. Pause all/Resume all act on every direct transfer at once. Do not promise resumability for every server. Retrying creates a new attempt or an explicitly documented resumable continuation; retain prior history. Enforce no more than one nonterminal job per item.
- Default concurrency: 2 transfers, adjustable to a conservative supported range (1–5). Queue starts only after explicit user download action. On restart, never silently resume/start transfers; mark previous nonterminal jobs interrupted and offer explicit resume/retry. On close with active jobs, warn and offer stay or stop/exit; no hidden background transfer in MVP.
- An optional global speed limit (16 KiB/s–1 GiB/s, unlimited by default) is shared across all running direct transfers and takes effect immediately when changed. Browser handoffs are not limited.
- A fresh response with a known total of at least 2 MiB, `Accept-Ranges: bytes`, a strong validator, and identity encoding may be split across up to the configured connections per download (1–16, default 8): the partial is preallocated, extra connections take checked Range requests, finished workers steal halves of the slowest remaining segment, and servers that refuse extra connections simply get fewer. Resumed transfers reopen unfinished segments with checked ranges. Everything else stays single-connection.
- Pending transfers start highest-priority first (High/Normal/Low, FIFO within a level); priority never preempts a running transfer. Transfers can be renamed at the Stow prompt or from the row menu, and completed files can be renamed in place, moved to another folder, or deleted to the Recycle Bin — never permanently deleted by Stow.
- Right-click context menus expose the same row actions everywhere they make sense; the ⋯ button opens the same list. Completed rows open on double-click or Enter, except program-type files which always ask first.
- Direct file transfers must write to a user-controlled directory using safe filenames, no path traversal and no silent overwrite. Never execute a file automatically. Only mark complete when engine reports success and expected output exists. If the local file is later missing, display that fact, without rewriting history.
- For unsupported host pages, show `Requires browser` with an explicit way to continue or copy the link. An ordinary browser download is not tracked or marked complete. The post-MVP Windows companion can offer one matching, user-initiated Chrome, Edge, or Brave download after the user explicitly continues a saved link; track it in the same batch only after confirmation in Stow. With the 0.2.0+ companion, an approved offer becomes a takeover: the companion sends the confirmed file's final URL, that exact URL's cookies, the browser User-Agent, and the referrer's origin (never the full referrer) to Stow over local native messaging, and Stow's engine downloads the file — bypassing the queue limit for that one confirmed file — then cancels and erases the browser transfer. In memory these session values are never logged, never shown to the renderer, dropped on terminal state, shutdown, or capture end; accepted only for the capture the user just approved. The captured Cookie is only ever sent back to the host it was captured from; the User-Agent and referrer may travel with every request. If validation fails, Stow falls back to browser tracking and forwards pause/resume to the browser; the browser then owns its network session and download location, and its transfers ignore Stow's speed limit. Never treat an HTML login/error/landing page as a successful file download. No CAPTCHA bypass, scraping private links, credential harvesting, or unauthorized provider access.
- With Remember browser sessions on (default), a successful takeover may also persist that session — final URL, cookies, User-Agent, referrer — encrypted with Windows DPAPI (user scope) in the local database, so later attempts on the same link download directly. The saved final URL is tried first, then the original link with the session; if both fail the job asks for the browser and the stale session is deleted. Sessions can be forgotten per link, in bulk, or by turning the setting off (which deletes them all).
- Public share pages resolve in-app without a browser: Google Drive file/open/uc links and confirmation forms, and MediaFire download buttons (including the scrambled-URL form). Anything unresolvable still becomes `Requires browser`.
- User-facing errors should distinguish invalid URL, unsupported host, missing permission, network failure, storage failure, engine unavailable, and unknown failure where detectable. Do not log full tokenized URLs.

## 6. Data budget (optional after MVP)

The original motivation is data allowance. MVP should show known file sizes and unknown-count warnings when available from previous actual transfer metadata, with no background network calls. Do not require sizes for saving links. A future opt-in metadata check, selected-size budget calculator and scheduling/Wi-Fi policies are separate milestones; no hard quota guarantee when sizes are unknown or network overhead/retries occur.

## 7. Acceptance criteria

- First launch opens a clean Batches view, without fake content.
- Create two batches, rename one, restart; both names and empty batch persistence work.
- Add five mixed direct and share-page URLs while offline, label them, switch list/card, reorder and restart; no network calls, labels and ordering preserved.
- Duplicate warning works without destroying data; malformed and non-HTTP URLs rejected.
- Single download starts only the chosen item; selected/all confirmation excludes active/completed items and warns about unknown sizes.
- A controlled HTTP fixture verifies actual bytes written, progress, completion, failure, cancellation, and pause/resume where supported.
- Unsupported landing pages do not become false completed files; explicit browser fallback works.
- Closing/reopening does not secretly resume transfers; saved links and transfer history survive.
- Renaming/removing a link does not rename/delete existing files; completed items remain in batches; file collisions do not overwrite.
- Settings and view preference persist; functional light/dark themes and keyboard navigation.

## 8. Explicit non-goals

No torrent/magnet support, automatic clipboard monitoring, provider account integrations, download acceleration claims, background service, cloud sync, SaaS subscription, public sharing, AI features, auto-updater, or scraping in MVP. Do not add these speculatively. Browser handoff is a separately requested, optional post-MVP extension, not a required part of setup or collection.
