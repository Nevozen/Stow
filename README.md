<div align="center">
  <img src="src-tauri/icons/icon.png" width="112" alt="Stow app icon" />
  <h1>Stow</h1>
  <p><strong>Collect now. Download later.</strong></p>
  <p>A local-first, batch-first download manager for Windows.</p>
  <p>
    <a href="https://github.com/Nevozen/Stow/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Nevozen/Stow/actions/workflows/ci.yml/badge.svg" /></a>
    <img alt="Platform: Windows x64" src="https://img.shields.io/badge/platform-Windows%20x64-0078D4" />
    <img alt="Built with Tauri 2" src="https://img.shields.io/badge/built%20with-Tauri%202-24C8DB" />
  </p>
</div>

Stow keeps collecting links separate from downloading files. Save links into
batches as you find them, label and sort them, and start only the downloads
you want, when you want them. Saving a link never contacts the host and
nothing downloads in the background on launch, which helps when your data,
time, or storage is limited.

Everything stays on your machine: no account, no cloud sync, no telemetry.

## Screenshots

<div align="center">
  <img src="docs/screenshots/batch-light.png" width="49%" alt="A batch of saved links in grid view" />
  <img src="docs/screenshots/downloads-light.png" width="49%" alt="Downloads list with active and completed transfers" />
</div>

## Features

- **Batches of links.** Auto-numbered batches you can rename, search, and give
  a cover image. Show the overview as a list or a grid.
- **Quick capture.** Add a single link or paste many at once. Stow catches
  duplicates and invalid URLs before saving.
- **Fast downloads.** Up to 16 connections per file when the server supports
  byte ranges. Finished connections take over work from slower ones.
- **Resumes instead of failing.** Dropped connections reconnect on their own,
  and a failed or interrupted download keeps its downloaded part so Resume
  continues where it stopped, even after Stow or Windows restarts.
- **Full queue control.** Pause, resume, and retry. Set High/Normal/Low
  priority, run 1–5 downloads at a time, and set a global speed limit that
  applies immediately.
- **Live dashboard.** Current speed chart, a speed-limit gauge, queue counts,
  and per-transfer speed and time remaining.
- **File management.** Open, reveal, rename, move, or send finished files to
  the Recycle Bin. Every row has a right-click menu.
- **Share links.** Public Google Drive and MediaFire links resolve straight to
  the file. No browser needed.
- **Browser downloads (optional).** Catch downloads you start in Chrome,
  Edge, or Brave: take them over in Stow, save them to a batch, or keep them in
  the browser. For sites that need a sign-in or confirmation, Stow can use the
  confirmed session and remember it encrypted with Windows DPAPI.
- **Runs in the notification area.** Start with Windows, keep Stow running
  when you close its window, and quit from its tray icon when you're done.
- **Signed updates.** Stow checks GitHub releases for updates, verifies their
  signatures, and installs them only when you choose.
- **Light and dark themes** that can follow Windows.

## Installation

Download `Stow_<version>_x64-setup.exe` from the
[latest release](https://github.com/Nevozen/Stow/releases/latest) and run it.
It installs for your Windows user only, without admin rights, and keeps your
library when you upgrade. Windows 10 or 11 (x64) is required; Windows x64 is the
only tested target.

The installer isn't code-signed yet, so SmartScreen may show "Windows protected
your PC". Choose **More info**, then **Run anyway**. Each release lists SHA-256
checksums in `SHA256SUMS.txt`.

Stow installs to `%LOCALAPPDATA%\Stow`. To remove it, use **Settings → Apps**
in Windows. Your library stays in place unless you choose to delete the
application data while uninstalling.

Prefer to build it yourself? See [Development](#development).

## Getting started

1. **Batches → New batch** to create a batch, then **Add link** (or paste
   several links at once).
2. Click the download icon on a link, or select links and choose
   **Download selected**.
3. Watch progress in **Downloads**. Finished files stay there; use the
   **Completed** filter to focus on them.
4. In **Settings**, choose the download folder, how many downloads run at
   once, connections per download, and an optional speed limit.

Downloads go to your Windows Downloads folder unless you choose another one.
Download prompts also have **Save to → Change…** to put one set of downloads
somewhere else.

## Browser handoff

Some sites only release a file after you sign in or confirm in a browser. The
optional companion extension hands those downloads to Stow, which then
downloads them with its own engine. It can also catch ordinary new downloads
you start in the browser and offer **Download now**, **Add to batch**, or
**Keep in browser**; turn catching off in Settings if you only want armed
handoffs.

Stow offers to set this up the first time you open it. You can also start it
from **Settings → Browser downloads → Set up**:

1. Choose **Connect**. Stow registers itself with Chrome, Edge, and Brave for
   your Windows account. No admin rights needed.
2. Add the extension, which ships with Stow. In your browser, open the
   extensions page (Stow shows the address to copy), turn on
   **Developer mode**, choose **Load unpacked**, and select the folder Stow
   shows.
3. Stow confirms when the extension connects. Then, on a link that needs the
   browser, choose **Download now → Continue in browser** and confirm the
   download on the website.

Browsers don't let apps install extensions that aren't in their store, so step
2 stays manual until the companion is published there.

Stow doesn't install anything into your browser, import your history, or
bypass a site's access controls. See [docs/browser-handoff.md](docs/browser-handoff.md)
for the full setup, what data is shared and when, and how saved sessions work.

## Privacy and data

Your library (batches, links, transfer history, and settings) is stored in a
local SQLite database at `%LOCALAPPDATA%\com.nevozen.stow\stow.sqlite3`. Saved
links, including query strings, are stored unencrypted, so protect that folder
like any file with private links. Saved browser sessions are encrypted with
Windows DPAPI for your account. You can forget one session or all of them at
any time.

Stow and its extension have no account, analytics, or telemetry. Stow contacts
GitHub only to check for and download updates — about once a day unless turned
off, or when you ask it to. See the [privacy policy](PRIVACY.md). More detail
on the transfer engine, pause/resume behavior, and storage is in
[docs/how-it-works.md](docs/how-it-works.md).

## Development

Prerequisites (Windows):

- Node.js 24 and npm
- Stable Rust 1.90 or newer (MSVC) with `rustfmt` and `clippy`
- Visual Studio Build Tools (Desktop development with C++, a recent Windows
  SDK) and the Microsoft Edge WebView2 Runtime. See
  [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
npm ci
npm run tauri dev
```

`npm run dev` starts only the frontend dev server. Stow needs its Tauri
backend, so use `npm run tauri dev` to run the app.

To build the installer locally:

```sh
git clone https://github.com/Nevozen/Stow.git
cd Stow
npm ci
npm run tauri build -- --ci
```

The installer is written to `src-tauri/target/release/bundle/nsis/`.

### Checks

```sh
npm run lint
npm run typecheck
npm test
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
```

Desktop smoke tests drive the real WebView2 app against local HTTP fixtures.
Run them from an interactive Windows session:

```sh
npm run tauri build -- --debug --no-bundle --ci
npm run test:desktop
```

Set `STOW_CAPTURE_SCREENSHOTS=1` to save screenshots to `test-results/`. Set
`STOW_TEST_EDGE` or `STOW_TEST_BRAVE` to the browser executable to also test
the browser handoff in a throwaway profile. CI runs all of these on
`windows-latest` and builds the installer without publishing it.

### Releasing

Set the same version in `package.json`, `src-tauri/tauri.conf.json`, and
`src-tauri/Cargo.toml` (then `cargo update -p stow`), merge it to `main`, and push a
matching tag:

```sh
git tag v0.1.0
git push origin v0.1.0
```

The Release workflow checks that the tag matches all three versions, runs the
tests, builds the installer and signed updater artifacts, and publishes a
GitHub release with the installer, its `.sig` signature, `latest.json`, and
`SHA256SUMS.txt`. Publishing requires the repository secrets
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; the
workflow stops early with a clear error if either is missing. `latest.json`
lets installed copies of Stow verify and download newer releases.

### Tech stack

- [Tauri 2](https://tauri.app/) with a Rust backend (Reqwest, rusqlite)
- [React 19](https://react.dev/) + TypeScript, built with [Vite](https://vite.dev/)
- [Lucide](https://lucide.dev/) icons
- SQLite for local storage

## Contributing

Bug reports and suggestions are welcome in
[GitHub Issues](https://github.com/Nevozen/Stow/issues). Before you open a pull
request, run the checks above. Commits use
[Conventional Commits](https://www.conventionalcommits.org/) with a capitalized
subject, for example `fix(ui): Center status chips`.

## Acknowledgements

Stow's interaction design draws on [Motrix](https://github.com/agalwood/Motrix)
and [AB Download Manager](https://github.com/amir1376/ab-download-manager).
The browser connection check follows the patterns of the
[Motrix extension](https://github.com/motrixapp/motrix-extension) (MIT) and
[AB Download Manager's browser integration](https://github.com/amir1376/ab-download-manager-browser-integration)
(Apache-2.0). Stow doesn't bundle any of their code, engines, or assets.

## License

No license has been chosen for Stow yet, so all rights are reserved by the
author for now. Dependencies keep their own licenses: Tauri and Reqwest
(Apache-2.0 or MIT), React and rusqlite (MIT), Lucide (ISC), and SQLite
(public domain).
