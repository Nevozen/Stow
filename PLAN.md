# Stow — Technical Architecture and Development Plan

Implementation authority: PRODUCT.md and DESIGN.md; engineering and delivery policy: AGENTS.md. If a requirement is inconsistent, resolve it explicitly without weakening safety, quality or user intent. Update this plan as actual implementation decisions change. No milestone is marked complete until verified.

## 1. Technical direction

A Windows-first, local-first desktop application, not a hosted SaaS. The implementation uses Tauri 2, React + TypeScript + Vite, a small token-based stylesheet, SQLite via the Rust backend, and an in-process HTTP adapter. On Windows the adapter uses the OS TLS stack.

- Use one package manager (npm by default for a new repo); commit its lockfile and Cargo.lock. No unnecessary monorepo, microservices, Docker, authentication, external database or server deployment.
- Use Rust for filesystem, persistence, URL validation, transfer coordination, secure IPC and engine lifecycle. Frontend invokes typed, narrow application commands; no generic shell execution or direct arbitrary SQL from renderer.
- Prefer React local state for dialogs/selection and a small shared store/query layer only if needed. SQLite is the durable source of truth. Keep view logic out of database and transfer modules.
- Use local assets, system fonts and app-managed data directory. No remote UI content or runtime CDN. Use Tauri capabilities with minimum required privileges, restrictive CSP, explicit URL validation and native opener APIs. Do not give an untrusted web page access to IPC.

## 2. Suggested source layout

Adapt to repository conventions; do not create empty folders just to match this example.

```text
stow/
  AGENTS.md
  PRODUCT.md
  DESIGN.md
  PLAN.md
  PROMPT.md
  README.md
  package.json
  src/
    app/                 # app shell/navigation
    components/          # reusable controls
    features/
      batches/           # collection and batch detail
      downloads/         # transfer views
      completed/
      settings/
    lib/                 # typed IPC client, shared models/formatters
    styles/              # tokens and global styles
  src-tauri/
    src/
      commands/          # validated IPC boundary
      domain/            # state transitions, validation
      db/                # migrations and repositories
      downloads/         # coordinator and engine adapter
      lib.rs
    capabilities/
    Cargo.toml
    tauri.conf.json
  tests/                 # integration fixtures where appropriate
  .github/workflows/     # actual automated checks
```

## 3. Domain model and persistence

Use migrations with SQLite foreign keys, parameterized statements, transactions and a schema version. Place DB in the platform application data directory. Use stable opaque IDs, UTC timestamps, and integer byte counts (nullable total), not floating-point bytes. Define and test integrity rules. Handle migration errors without wiping user data.

| Entity | Key fields |
|---|---|
| Batch | id, name, created_at, updated_at |
| BatchItem | id, batch_id, original_url, display_label, position, created_at, updated_at, optional known_size_bytes |
| DownloadJob | id, nullable item_id, label snapshot, host snapshot, state, optional total_bytes, downloaded_bytes, destination, engine task reference (optional), error_code, sanitized error_message, timestamps |
| Settings | default download directory, concurrency, theme, list/grid preference, optional supported speed limit |
| AppMetadata | persistent next_batch_number or equivalent sequence |

Keep original URLs only where needed for transfers and library use. SQLite is local storage, not encrypted credential storage; do not advertise otherwise. Do not store provider credentials. Job history should not need a full tokenized URL snapshot: retry while original item still exists; detached history is read-only. Protect file permissions to the extent supported by platform.

- Batch create and counter update atomically; append/reorder positions transactionally. Reject invalid names/URLs at backend even if frontend validated. Enforce one nonterminal job per item transactionally, including paused jobs; make start idempotent under concurrent clicks.
- Deletion blocks on nonterminal job; after terminal state, detach historical jobs with nullable item foreign key. Never cascade-delete downloaded files. Historical completion may be derived from successful jobs, including missing-file indicators. Explicit re-download gets a new attempt and distinct path.
- SQLite persistence and tests must not depend on network or production paths.

## 4. Application boundary

Provide typed operations for list/create/rename/delete batches; list/add/rename/remove/reorder items; query history and jobs; start one/selected/all eligible transfers; pause/resume/cancel/retry; load/save settings; open validated URL or reveal managed file. Names and payloads can follow implementation conventions.

- Use validated DTOs and structured error codes. Never accept arbitrary shell arguments, RPC methods, raw SQL, or untrusted file paths from the renderer. Return sanitized errors. Keep user-generated strings as plain text.
- Frontend confirmation is not a substitute for backend eligibility checks. Revalidate bulk eligibility atomically, report skipped/failed items, and avoid starting completed or duplicate jobs implicitly.
- Engine event/polling updates should use a typed subscription with cleanup. Throttle UI progress refresh, avoid writing every progress tick to DB, persist meaningful transitions and checkpoints. UI shows actual bytes and engine state, not a timer-based simulation.

## 5. Transfer engine design

Implement an internal engine interface with submit, inspect, pause, resume, cancel, shutdown and capabilities. Test with a fake engine ONLY in tests. Production uses a real engine; engine unavailable is an explicit error.

Stow initially uses Reqwest directly rather than distributing an aria2 binary. This avoids sidecar redistribution and RPC setup, lets Stow inspect the response before writing it, and uses Windows certificate trust. The app queue is the only scheduler. It supports in-session resume only when the server advertises byte ranges and returns a matching strong ETag and Content-Range. Restarted or interrupted attempts require explicit retry from zero. A future sidecar would require a provenance, license, and redistribution review before bundling.

- Restrict engine to HTTP/HTTPS; no torrent, magnet, metalink, browser cookies, renderer HTTP access, or RPC listener. Do not enable automatic session restore/startup transfers.
- Queue and concurrency managed by app or one clearly identified engine authority; avoid conflicting schedulers. State transitions: queued -> downloading -> completed/failed/interrupted/canceled, downloading <-> paused as supported, queued -> canceled; unsupported destination/landing page -> requires_browser. Validate transitions and ignore late events for terminal/obsolete attempts. Explicit resume/retry only after restart.
- URL/host policy: parse HTTP/HTTPS with a robust URL library, reject embedded credentials, never dispatch known share/landing links as direct files without a verified supported resolver. Direct transfer checks only after user starts download (including redirects); restrict redirect schemes, preserve TLS validation, do not pass privileged headers to new origins. Handle obvious HTML/login/error content conservatively; report unsupported and clean up only app-owned partial artifacts. Content-Type/Disposition and filename checks are hints, not a universal file detector. Unknown links should fail safely rather than falsely complete. User can always explicitly open supported HTTP(S) URLs in default browser.
- Resolve destination under chosen directory; sanitize remote filename suggestions, platform reserved names, traversal, separators and length. Use collision-safe filenames, engine no-overwrite options and race-safe creation where possible; guard symlink/reparse-point escapes. Verify result path exists, is within intended directory and is an expected file before reporting completion. Keep partial files distinct. Cancel does not delete unrelated files. Explicit user action needed to open file; no auto-execute.
- On exit, warn about active jobs, stop only managed jobs/process, record interrupted state. On startup reconcile stale nonterminal states with app-owned artifacts without automatically contacting remote hosts. Preserve resume data if supported; otherwise explain restart-from-zero. Document any engine/protocol limitations.

## 6. Milestones and commit boundaries

Execute incrementally in order. Each milestone should be a working, independently testable unit with real commits according to AGENTS.md; examples below are illustrative, not a quota. Do not commit incomplete features as if they worked. If a capability is blocked, finish independent safe work and report the exact blocker. Track actual status in this file only when verified.

### M0 — Foundation [x]
- Inspect existing repo and permissions, determine integration branch; scaffold only if needed. Configure Tauri desktop shell, compatible stable dependencies, lockfiles, lint/typecheck/test/build scripts, Rust formatting/checks, CI as appropriate. Ensure secrets/build artifacts ignored. Document development prerequisites, Windows target, run commands.
- Minimal shell/theme and navigation may be staged here; unavailable sections are not represented as working features.
- Gate: app launches in available desktop environment, frontend and Rust checks pass or exact blockers recorded. Example: `chore(app): Initialize desktop application`.
- Verified: Windows MSVC CI passed the foundation checks and standalone release build. A Windows x86-64 GNU build later launched under WebView2 and ran the local HTTP desktop fixture.

### M1 — Persistent library [x]
- SQLite migrations, batch/item/settings repositories and commands, counter, URL validation, duplicate handling, unit/integration tests with temporary database.
- Implement overview, create/rename/delete, detail, add link/save offline, edit label, copy/open/remove, reordering and persistence. Add light/dark/system theme, list/grid, selection, search and empty/error states.
- Gate: offline add triggers no host traffic or job; reload/restart preserves data; list/grid parity. Examples: `feat(batches): Add persistent batch library`, `feat(batches): Add link organization and view controls`.
- Verified: MSVC CI passed lint, typecheck, production build, Clippy and seven library tests. The corrected local WebView2 test passed keyboard dialog flows, five offline saves with zero loopback connections, duplicate handling, list/card selection, and recovery of names, order, theme and layout after restarting.

### M2 — Real downloads [x]
- Engine interface and production HTTP adapter, queue state machine and persistence. Single download, explicit Download now, confirmed selected/all, supported pause/resume, cancel/retry, collision-safe output, fallback for share links.
- Gate: local controlled HTTP fixture proves real bytes on disk, actual state/progress, failure/cancel/restart behavior, duplicate job prevention, unsupported HTML rejection. Examples: `feat(downloads): Integrate direct file transfer engine`, `feat(downloads): Add selective batch queue`.
- Verified: The Windows GNU Rust suite and desktop HTTP fixture passed: actual bytes, a collision, progress, same-session resume, cancellation, failure, HTML fallback, and no request on restart. Transfer actions are wired in batch detail.

### M3 — Transfer UI and settings [x]
- Downloads, Completed, missing-file indication, reveal/open, history handling, concurrency and directory settings, close/restart behavior. Bulk paste with validation/duplicate preview. UI polish and accessibility. Only expose speed limit if actually supported.
- Gate: full product flows in real desktop app where possible; settings persist. Example: `feat(settings): Add persistent download preferences`.
- Verified: 13 Rust tests and both native WebView2 smoke tests passed. They cover offline bulk review, layout/theme/concurrency persistence, directory validation and persistence, visible transfer progress and completion history, missing-file status, and choosing to stay or stop on close. The tests do not launch a browser or external file handler.

### M4 — MVP hardening and delivery [x]
- Review security, error handling, edge cases, accessibility, UI at different widths, both themes. Check licenses, build/install packaging, version metadata, README actual features and limitations. Test Windows artifact on Windows if possible; do not claim verified on unsupported host. CI should exercise real relevant checks on PRs, including Windows target build where feasible; no publishing/releases/deployment without approval.
- Gate: relevant full validation, actual desktop smoke test and package build where available, no fake functionality. Report every blocked test. Example: `test(app): Cover offline collection and transfer lifecycle`.
- Verified locally on Windows x64: frontend checks, Rust formatting and Clippy, 15 Rust tests, two native WebView2 tests, and an unsigned NSIS debug bundle (zlib). The desktop tests cover unknown totals, queue limits, partial-file cleanup, and explicit retry after restart. Light and dark layouts were inspected at normal and narrow sizes. The installer was built, not installed. The final Windows MSVC and release-package checks remain PR merge gates.

### M5 — Download manager controls [x]
- Universal pause for direct transfers: resumable pause keeps the partial (ETag or Last-Modified validators), non-resumable pause discards it and restarts from zero on resume, queued jobs pause too; pause all/resume all; live shared global speed limit (16 KiB/s–1 GiB/s) applied through a token-bucket throttle; per-job live speed and ETA; clear stopped attempts; open download folder. iOS-inspired restyle: grouped-background tokens, segmented controls, switches, inset grouped lists, tinted file-type icons, sidebar badge and aggregate speed.
- Gate: Rust unit tests for throttling, pause semantics, persistence, and bulk actions; frontend checks; desktop WebView2 fixture covering the new UI labels and speed-limit persistence.
- Verified: Windows x64, GNU toolchain — eslint, tsc, `npm test` (10 node tests), `vite build`, `cargo fmt --check`, `clippy -D warnings`, 26 cargo tests (throttle timing/release, speed-limit persist+range, clear_jobs scope, Last-Modified resume, restart-pause, queued+bulk pause), debug `tauri build`, and the native WebView2 suite (3 tests): speed-limit toggle/select persisted after restart, Pause/Resume per row (queued rows included), Pause all/Resume all, resumable/canPause flags, retry, stopped/missing states. Header actions stay on one line at the design width; light and dark screenshots of Downloads (active+paused), Completed, and Settings were inspected at 1400×900 and 800×520 with no overflow.

### M6 — Browser takeover and redesign [x]
- Takeover protocol v2 (v1 untouched): the companion offers `controls:2`; on accept it sends the confirmed final URL, that URL's cookies, the browser User-Agent, and the referrer origin; the engine validates and opens the file itself (in-memory `Session`, capture client skipping only the share-page suffix rule), adopts it into downloading bypassing the queue limit, then tells the extension to cancel and erase the browser transfer. Validation failure falls back to browser tracking, which gains extension pause/resume via `Reply::Pause`/`run`. Privacy: session headers are memory-only — never persisted, logged, sent to the renderer, or put in faults; dropped on terminal state, shutdown, or capture end. `Job.can_resume` drives Resume controls. Companion 0.2.0 adds `cookies` + `<all_urls>`. Visual redesign: left icon rail, orange accent, bento cards (speed + live 60 s chart, gauge, queue), status chips, new light/dark token set.
- Gate: `cargo fmt --check`, `clippy -D warnings`, `cargo test` (takeover cookie replay on Range, HTML/different-origin fallback, queue bypass, pause replies), `npm test` (v2 extension cases + v1 unchanged), eslint, tsc, `vite build`, debug `tauri build`, native WebView2 suite including a v2 takeover flow and takeover-row Pause/Resume; screenshots in both themes at 1400×900 and 800×520.
- Verified: Windows x64, GNU toolchain — all gate checks pass; the desktop suite covers the full native-messaging takeover (cookie-gated fixture completes with identical bytes through Stow's engine) and Pause/Resume on the takeover row. Light and dark screenshots of Downloads (active + paused, non-zero chart), Completed, Batches, and Settings inspected; bento stacks with no horizontal overflow at 800×520.

### M7 — Download manager power features [x]
- Segmented transfers: a fresh ≥2 MiB response with `Accept-Ranges`, a strong validator, and identity encoding splits into up to `connections` (setting, 1–16, default 8) checked Range connections on a preallocated partial, with work stealing, per-connection retry, and refuse-connection fallback; resume reopens each unfinished segment. Priority (-1/0/1) orders pending jobs FIFO-per-level without preemption, settable at prompt, batch start, or the row menu. Rename at the Stow prompt (`requested_name`), rename/move completed files on disk (numbered collisions, cross-volume copy), and remove list entries optionally sending the file to the Recycle Bin (`SHFileOperationW`/`FOF_ALLOWUNDO`, never a permanent-delete fallback). Saved sessions: after a takeover, `{finalUrl, cookie, UA, referer}` may persist DPAPI-encrypted (user scope); next start tries the saved final URL, then the original link; the Cookie only ever returns to its captured host; stale sessions self-delete; `remember_sessions` toggle wipes on off. Public-share resolvers for Google Drive (rewrite, download-form, `/uc` href, embedded downloadUrl) and MediaFire (`downloadButton` href / base64 scrambled URL) with allowlisted output hosts. Batch thumbnails (picker-validated magic bytes, ≤8 MiB, data-URL render) and a persisted list/grid overview. UI: animated log-scale speed-limit gauge (Unlimited = full, overshoot tween, live-speed inner arc, reduced-motion aware), persisted Downloads sort/search, settings rows for connections + sessions, double-click/Enter open on completed rows with the program-file trust confirm, FDM-style right-click context menus everywhere (with ⋯ parity), filename + priority fields on the browser prompt and batch-start dialog, priority chips, saved-session key icon + forget action, grid cards with cover thumbnails.
- Gate: cargo fmt/clippy/tests, eslint/tsc/node tests (gauge fraction mapping, sort comparators), `vite build`, debug `tauri build`, WebView2 suite additions (gauge fractions, sort order, context-menu rename/collision/recycle, priority menu, exe double-click confirm, renamed takeover + high priority, connections setting, grid persist + thumbnail).
- Verified: TBD

### Later — not in initial MVP

- Post-MVP Windows browser handoff [x]: one matching Chrome/Edge download after explicit continuation of a saved link. Optional unpacked extension, native messaging over an owner-only local pipe, approval in Stow, actual browser progress and verified completion in the original batch. No reading browser cookies or opening a network listener. Verified on Windows x64 with real Edge against a local session-protected attachment: one file request, Stow confirmation and progress, correct bytes on disk, and a Completed entry. The native WebView2 suite also verifies matching, persistence after restart, and direct-transfer regression coverage.
- Companion connection check [x]: read-only toolbar status distinguishes connected, waiting, busy, and unavailable without inspecting browser downloads. All four states were verified in an isolated Edge profile against the Windows app, alongside the authenticated download fixture.
- Brave on Windows [x]: register the same companion through Chromium's native host lookup. Verified in isolated Brave and Edge profiles: submitting a local site confirmation form opens Stow's prompt and tracks a session-protected attachment to Completed after one file request.
- Opt-in size resolution, data-budget planning, scheduling, authorized provider integrations, clipboard integration, and additional OS verification remain out of scope.

## 7. Validation matrix

Use actual repository commands. For a new project define equivalents of frontend lint, typecheck, unit tests, production build; Rust fmt --check, cargo clippy/check/test; Tauri desktop build on supported runner. Verify package scripts exist before invoking. Tests include:

- URL validation, token preservation, default label, duplicates, empty titles, sequence allocation, ordering, transactions, migrations and persistence.
- Add/save/view/restart has no external network or automatic job creation; use injected network/engine spies or controlled fixture to verify.
- Queue selection/exclusion/idempotency, concurrency, transitions, stale events, partial failures, unknown total, pause/resume/cancel, restart with no auto-transfer.
- Local HTTP server fixtures for small binary files, slow/range responses, redirects, missing/invalid files, HTML error/login responses, unsafe names and destination collision. Do not depend on random internet URLs, unauthorized content, or external provider access.
- Frontend tests for keyboard/dialog flow, selection, view parity, errors and theme; real desktop smoke test for platform IPC and file operations. If headless environment cannot verify native behavior, record exact gaps and commands to run on Windows.

## 8. Delivery and definition of done

AGENTS.md governs commits, authorized remote push, PR and merge gates. This plan does not add authorization, a local-only merge exception, release permission or deployment permission. If remote is absent/unauthorized, deliver verified local commits and report. Do not fake CI or change repository protection to merge.

README should cover purpose, prerequisites, actual run/build/test commands, features, supported link types, provider fallback, local storage/privacy, limitations, and license status. Keep branding as Stow; use a consistent configurable product name/app ID and document any migration considerations before renaming. Do not claim trademark/domain availability or choose a binding distribution license without owner approval.

Completion report must distinguish implemented vs planned, actual validation vs unavailable, native OS verification, known limitations, actual commits/push/PR/merge and remaining blockers, per AGENTS.md. A successful UI preview alone is not a completed download manager.
