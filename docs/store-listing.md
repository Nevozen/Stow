# Publishing the companion extension

Publishing **Stow Browser Handoff** to the Chrome Web Store and Microsoft Edge
Add-ons turns setup into one click. Brave installs from the Chrome Web Store.
This page has everything the dashboards ask for.

## 1. Build the upload

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\Package-StowExtension.ps1
```

This writes `dist-extension/stow-browser-handoff-<version>.zip`. It's the
`browser-extension` folder without the manifest `key`, which the stores reject.
Don't load that zip as an unpacked extension.

## 2. Accounts

- Chrome Web Store: <https://chrome.google.com/webstore/devconsole>. One-time
  US$5 registration.
- Microsoft Edge Add-ons: <https://partner.microsoft.com/dashboard/microsoftedge/overview>.
  Free.

## 3. Listing

**Name:** Stow Browser Handoff

**Summary** (132 characters max):

> Hand downloads you confirm on a website over to the Stow download manager, with full speed, pause, and resume.

**Description:**

> Stow Browser Handoff connects your browser to Stow, a local-first download manager for Windows.
>
> Some sites only release a file after you sign in or confirm in the browser. Choose "Continue in browser" on a link in Stow, confirm the download on the site, and Stow asks whether to take it over. Stow then downloads the file with its own engine (multiple connections, pause and resume, speed limit) and the browser's copy is cancelled.
>
> • Works only with the Stow desktop app on the same computer. Get it at https://github.com/Nevozen/Stow/releases/latest
> • Acts only on a download you started from Stow in the last three minutes, and only after you confirm it in Stow
> • Sends nothing to any server: data goes from your browser to Stow on your computer
> • Doesn't run in private windows
>
> Privacy policy: https://github.com/Nevozen/Stow/blob/main/PRIVACY.md

**Category:** Tools (Chrome: Productivity → Tools; Edge: Productivity)

**Language:** English

**Privacy policy URL:** <https://github.com/Nevozen/Stow/blob/main/PRIVACY.md>

**Homepage / support URL:** <https://github.com/Nevozen/Stow>

**Assets:**

- Icon: `browser-extension/icons/icon-128.png`
- At least one screenshot, 1280×800 or 640×400 (PNG or JPEG). Suggested: the
  Stow "Download in Stow?" prompt next to the site, and the companion popup
  showing *Connected*.

## 4. Privacy practices (Chrome) / Properties (Edge)

**Single purpose:**

> Hand a download that the user confirmed on a website over to the Stow desktop app on the same computer, so Stow can download or track it.

**Permission justifications:**

| Permission | Justification |
|---|---|
| `downloads` | Notices a new download, pauses it while Stow asks the user, then cancels and removes the browser's copy once Stow takes over, or pauses/resumes it when Stow tracks it instead. |
| `nativeMessaging` | The only way the extension talks to the Stow desktop app on the same computer. It sends nothing over the network. |
| `cookies` | After the user chooses Download in Stow, reads the cookies for that one confirmed file address so Stow can download a signed-in file without the browser. Never read otherwise. |
| Host permission `<all_urls>` | Downloads can come from any site, and the confirmed file's final address isn't known in advance. Needed to read that one address's cookies; the extension injects no scripts and reads no page content. |

**Remote code:** No, I am not using remote code.

**Data usage** (check these):

- Authentication information (cookies for the confirmed file address)
- Web history: only the address and origin of the confirmed download

Certify:

- I do not sell or transfer user data to third parties, outside of the approved use cases.
- I do not use or transfer user data for purposes that are unrelated to my item's single purpose.
- I do not use or transfer user data to determine creditworthiness or for lending purposes.

## 5. After approval

Each store assigns the extension a permanent ID, shown in the dashboard and in
the listing address. Send both IDs so Stow can be updated to:

1. Accept them in `ORIGINS` in `src-tauri/src/browser/transport.rs`, which goes
   into the native messaging manifest that setup writes.
2. Replace the Load unpacked steps in the setup dialog with an
   **Add to Chrome / Add to Edge** button that opens the listing.

Keep `browser-extension/manifest.json` and the store version in step. Bump
`version` there for every store update.
