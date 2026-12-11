# LinuxDM Browser Integration — Chrome Web Store Listing

**Last Updated:** 2026-12-10
**Extension Version:** 1.0.0
**Manifest Version:** 3

## Store Listing Details

- **Name:** LinuxDM Download Manager Integration
- **Short Summary:** Hand off browser downloads directly to the native LinuxDM desktop download manager for faster multi-connection downloads and reliable resuming.
- **Category:** Productivity
- **Language:** English

### Detailed Description

LinuxDM Download Manager Integration connects your Chromium browser to the native LinuxDM desktop application on Linux.

- **Automatic download handoff:** Clicking a matching download link sends the file directly to LinuxDM so it downloads across multiple connections with reliable resume support.
- **Authenticated downloads work seamlessly:** Sends your active browser session cookies and referrer exclusively to your local LinuxDM desktop app so downloads behind logins work just like in the browser.
- **Safe automatic fallback:** If LinuxDM is not installed or unavailable, downloads automatically continue in your browser without losing any file.
- **Right-click context actions:** Send individual links, images, videos, or audio files to LinuxDM, or open the batch link picker for all downloadable links on a page.
- **Customizable capture rules:** Control captured file extensions, minimum file sizes, MIME types, site allow/block lists, silent mode, and Alt-click bypass from the options page.

## Permissions Justification

| Permission | Plain-English Justification |
|---|---|
| `downloads` | Detects when the user starts a browser download so LinuxDM can take over matching files and cancel the duplicate browser download after LinuxDM confirms receipt. |
| `cookies` | Reads cookies for the exact download URL and sends them locally to the user's LinuxDM desktop app so downloads behind logins succeed. Cookies are never sent to any external server and are deleted by LinuxDM when the download finishes. |
| `contextMenus` | Adds "Download with LinuxDM" and "Download all links on this page with LinuxDM" items to the browser's right-click menu. |
| `storage` | Saves the user's capture rules (file extensions, minimum size, allow/block lists) locally in the browser. |
| `nativeMessaging` | Communicates locally with the installed `com.linuxdm.host` helper binary on the user's computer to hand off download links and display connection status. |
| `notifications` | Displays a one-time setup help message if LinuxDM is not reachable and confirms right-click handoffs when needed. |
| `tabs` | Reads the active tab's URL and title to pass referrer context and collect links when the user clicks "Download all links on this page". |
| `webRequest` | Observes (never blocks or modifies) the response headers of the page's media requests to notice HLS/DASH video manifests and large video/audio files, so the user can download the video they are watching. For manifest requests it also reads the request headers the page sent (e.g. `Origin`, authorization tokens) so LinuxDM can fetch the stream the same way. Nothing leaves the computer: detected items are kept in session storage per tab and are only sent to the local LinuxDM app when the user clicks a quality. Can be turned off in the options page. |
| `host_permissions` (`http://*/*`, `https://*/*`) | Required so the extension can read cookies for any website from which the user initiates a download and track Alt-click bypasses across websites. |

## Privacy & Data Use Disclosure

- **Zero external data transmission:** The extension never sends browsing history, URLs, cookies, or telemetry to any remote server.
- **Local-only transfer:** Download URLs, cookies, and referrer headers are passed strictly over local Chromium Native Messaging to the user's local LinuxDM desktop app.
- **No analytics or ads:** Contains no tracking, analytics, or third-party scripts.

## Pre-Publish Checklist

- [x] Manifest V3 with real generated PNG icons (`16x16`, `48x48`, `128x128`)
- [x] Every permission has a specific, plain-English justification above
- [ ] Capture 1280×800 screenshots of Popup, Options page, and LinuxDM main window before store upload
- [ ] Host live privacy policy URL matching the disclosure above
- [ ] Exclude `node_modules/`, `src/`, `tests/`, and `CHROMEWEBSTORE.md` from store upload ZIP (zip `extension/dist/` only)

## Version History

- **1.0.0 (2026-12-10):** Initial v1.0 release with automatic download capture, fallback to browser, cookie/referrer context passing, Alt-click bypass, context menus, batch link collector, popup status, and configurable capture rules.
