# Privacy policy

Last updated: 29 November 2026

This policy covers the Stow desktop app and the **Stow Browser Handoff**
extension for Chrome, Microsoft Edge, and Brave. Both are made by Nevozen.

## Summary

Stow and its extension don't send any data to Nevozen or to any other server.
There is no account, analytics, advertising, or telemetry. Everything stays on
your computer.

## What the extension handles, and when

The extension exists for one purpose: handing a download that you confirmed on
a website over to the Stow app on the same computer.

- **For every new download**, the extension asks the local Stow app whether it
  is waiting for one. This question contains no information about the
  download.
- **Only when Stow is waiting**, because you chose *Continue in browser* in
  Stow within the last three minutes, the extension tells Stow the download's
  site, file name, and size, so Stow can ask whether you want it.
- **Only after you choose Download in Stow**, the extension gives Stow the
  file's address, the cookies your browser holds for that exact address, your
  browser's user agent, and the origin of the page that started the download.
  Stow uses them to download the file itself. The browser's own copy is then
  cancelled.

The extension doesn't read your browsing history or page contents, and it
doesn't run on private (incognito) windows. All communication happens through
your browser's native messaging channel to the Stow app on your computer.

## What the Stow app stores

Stow keeps your batches, links, download history, and settings in a local
database at `%LOCALAPPDATA%\com.nevozen.stow\stow.sqlite3`. If **Remember
browser sessions** is on (the default), Stow also stores the file address,
cookies, user agent, and referrer of a handed-over download, so the same link
can download again without the browser. That session data is encrypted with
Windows DPAPI for your Windows account. You can forget one session or all of
them in Stow, or turn the setting off.

Stow sends a saved cookie only to the host it was captured from, and contacts
a file's host only when you start a download.

## Your choices

- Remove the extension from your browser at any time.
- Forget saved sessions in **Settings → Forget saved sessions**.
- Uninstall Stow and choose to delete the application data to remove
  everything it stored.

## Contact

Questions about this policy: open an issue at
<https://github.com/Nevozen/Stow/issues>.
