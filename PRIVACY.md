# Privacy policy

Last updated: 1 December 2026

This policy covers the Stow desktop app and the **Stow Browser Handoff**
extension for Chrome, Microsoft Edge, and Brave. Both are made by Nevozen.

## Summary

Stow and its extension don't send any data to Nevozen. There is no account,
analytics, advertising, or telemetry. Everything in your library stays on your
computer.

One exception is software updates: Stow contacts github.com to check for and
download new releases. It does this automatically about once a day unless you
turn off **Check for updates automatically**, and whenever you choose **Check
for updates**. These requests carry only the normal information needed for an
HTTPS download, such as your IP address and the updater client’s user
agent/version header. GitHub processes these requests under its own privacy
policy.

## What the extension handles, and when

The extension exists for one purpose: offering downloads you start in your
browser to the Stow app on the same computer, including downloads you confirmed
on a website.

- **For every new download**, the extension asks the local Stow app whether it
  may offer it. This question contains no information about the download. If
  Stow may offer it, the extension sends only the download's origin, file name,
  and size so Stow can show the choice.
- **Only after you choose Download now or Add to batch in Stow**, the extension
  gives Stow the file's address, the cookies your browser holds for that exact
  address, your browser's user agent, and the origin of the page that started
  the download. Stow uses them to download the file itself or to save the link
  for later. The browser's own copy is then cancelled.
- **If you choose Keep in browser**, the extension resumes the browser download
  untouched and sends nothing more.
- You can turn this catching off in Stow Settings. With it off, only a download
  matching *Continue in browser* (chosen in Stow within the last three minutes)
  is offered.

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

To resume an unfinished download, Stow keeps the downloaded part as a
`.stow-*.part` file in your download folder and stores a resume record with the
file's confirmed address, encrypted with Windows DPAPI. Both are deleted when
the download finishes, when you cancel it or start it over, or when you remove
it from the list. For a handed-over download with **Remember browser sessions**
off, the resume record stays in memory and is gone when Stow quits.

Stow sends a saved cookie only to the host it was captured from, and contacts
a file's host only when you start or resume a download.

## Your choices

- Turn **Catch browser downloads** off in Settings.
- Turn **Check for updates automatically** off in Settings.
- Remove the extension from your browser at any time.
- Forget saved sessions in **Settings → Forget saved sessions**.
- Uninstall Stow and choose to delete the application data to remove
  everything it stored.

## Contact

Questions about this policy: open an issue at
<https://github.com/Nevozen/Stow/issues>.
