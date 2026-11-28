# Stow

Stow is a Windows-first, local desktop workspace for collecting download links
in batches and choosing what to download later. The initial build opens the
native Batches shell. Library persistence and transfers are not yet available.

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
WebView2 profile. Run it in an interactive Windows desktop session.

Run `npm run tauri build -- --ci` to build the Windows NSIS installer. This is
a local build, not a distribution or release step. No distribution license has
been designated for Stow; dependencies have their own licenses.

The application ID is `com.nevozen.stow`. Preserve the ID across updates so future
builds can find existing application data.
