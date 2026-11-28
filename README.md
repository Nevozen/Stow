# Stow

Stow is a Windows-first, local desktop workspace for collecting download links
in batches and choosing what to download later. It opens directly to Batches.

## Current features

- Create automatically numbered batches, then rename, search, or delete them.
- Save HTTP/HTTPS links offline, including Google Drive and MediaFire share
  pages. Add labels, search by label or host, reorder links, and switch between
  list and card views. Exact duplicates require explicit confirmation.
- Copy the original link or explicitly open it in your default browser.
- Persist batches, links, order, theme, and layout in local SQLite.

Saving links does not contact the host or start any transfer. Use Download on
one link, Download now from the add dialog, or confirm Download selected/all.
Finished links stay in their batches. Stow keeps attempts separate from saved
links and does not start any transfers on reopen.

Direct HTTP/HTTPS transfers currently use the Windows Downloads folder. File
names are sanitized and collisions get a new name. Share pages and HTML
responses are not downloaded as files; explicitly open them in a browser or
copy their original link. Browser downloads are not tracked in Stow.

Pause is available in the same session when the server supplies a known length,
byte ranges, and a strong ETag. If it cannot confirm the same file on resume,
retry starts over. Stow cleans up its partial files on cancellation or normal
exit. A hard process termination can leave `.stow-*.part` files in the
destination. The next launch records interrupted attempts without touching
those files or recontacting the host.

## Develop on Windows

- Node.js 24 and npm.
- Stable Rust (1.90 or newer), with `rustfmt` and `clippy`.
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
`npm run test:desktop`. The test starts and stops its own process and temporary
library and WebView2 profile. Run it in an interactive Windows desktop session.
Set `STOW_CAPTURE_SCREENSHOTS=1` to capture test fixtures in `test-results/`.

Run `npm run tauri build -- --ci` to build the Windows NSIS installer. This is
a local build, not a distribution or release step. No distribution license has
been designated for Stow; dependencies have their own licenses.

The application ID is `com.nevozen.stow`. On Windows the library is
`%LOCALAPPDATA%\com.nevozen.stow\stow.sqlite3`. It includes original URLs,
including query strings, in unencrypted local storage. Protect the app data
directory as you would any file containing private links. Preserve the app ID
across upgrades so Stow can find the existing library.
