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
- See live transfers in Downloads and successful attempts in Completed. Open
  or reveal a completed file explicitly. A missing file does not erase history.
- Persist batches, links, order, transfer history, and settings in local SQLite.

Saving links does not contact the host or start any transfer. Use Download on
one link, Download now from the add dialog, or confirm Download selected/all.
Finished links stay in their batches. Stow keeps attempts separate from saved
links and does not start any transfers on reopen.

Direct HTTP/HTTPS transfers use the Windows Downloads folder by default.
Settings can choose another existing folder and a concurrency limit of 1–5
(default: 2). Changes to the folder apply to newly queued attempts. File names
are sanitized and collisions get a new name. Known share pages and detected HTML
responses are not saved as files; explicitly open them in a browser or copy
their original link. Stow doesn't use browser cookies, resolve provider links
or track downloads you start there. The engine makes direct connections
without system proxy settings and does not decode compressed HTTP responses.

Pause is available in the same session when the server supplies a known length,
byte ranges, and a strong ETag. If the server cannot confirm the same file on
resume, retry starts over. When a server doesn't report a total, Stow shows
bytes received without a percentage. On close with work in progress, choose to
stay or stop and exit. Stow cleans up its partial files on cancellation or normal
exit. A hard process termination can leave `.stow-*.part` files in the
destination. The next launch records interrupted attempts without touching those
files or recontacting the host; retry is explicit.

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
library, and WebView2 profiles. They use only local HTTP fixtures and do not
open external apps. Run them in an interactive Windows desktop session. Set
`STOW_CAPTURE_SCREENSHOTS=1` to capture test fixtures in `test-results/`.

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
