# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

- **Everyday Linux desktop users:** Want fast, reliable downloads of large files (ISOs, installers, archives, videos) that capture automatically from the browser without friction.
- **Power users:** Rely on multiple queues, scheduled off-peak windows with post-completion power actions, global and per-download speed limits, category folder rules, checksum verification, and keyboard shortcuts (`Ctrl+N`, `Ctrl+F`, `Ctrl+,`, `Space`, `Delete`).
- **Users on unstable or metered connections:** Need crash-safe resuming across network drops and sleep/wake cycles, expired-link address refreshing without losing partial bytes, and quick bandwidth throttling so browsing stays responsive.

## Product Purpose

LinuxDM is a native, offline-first Linux download manager (Tauri 2 desktop app + Rust dynamic-segmentation engine + Manifest V3 browser extension) that accelerates and reliably manages HTTP/HTTPS files and HLS/DASH/`yt-dlp` video streams. Success means a user can glance at the window and immediately understand live transfer speed, per-segment progress, and queue state without digging through modal dialogs, while every surface—main window, modals, and browser extension—feels cohesive and effortless.

## Positioning

Unlike single-connection browser download bars or cross-platform wrappers with thin engine integration, LinuxDM pairs a native Rust dynamic-segmentation engine (positional `fallocate`/`pwrite`, SQLite WAL crash-safe resume, automatic secret cleanup, D-Bus network/sleep/logind hooks) with a thin Chromium/Firefox Native Messaging extension over a `0600` local Unix socket—with zero telemetry and full offline operation.

## Operating Context

- Runs on Linux desktop environments (GNOME, KDE Plasma, XFCE, Cinnamon) under Wayland and X11, often tiled or floating at `1160×740` (minimum `820×540`) alongside a browser, terminal, or file manager, and persists in the system tray when closed.
- Browser extension popup (`340px` wide) and options page sit directly inside Chromium/Firefox, capturing clicks, right-click actions, batch links, and media/stream URLs.
- Used under both bright daytime lighting and dark late-night workspaces; users expect seamless `system`, `light`, and `dark` theme switching.

## Capabilities and Constraints

- **Unified redesign scope:** Desktop app (`app/`: main window, sidebar, virtualized download table, live transfer inspector, and all modals—New Download, Progress/Segments, Queue, Settings, Batch Picker, Refresh Address, Delete/Countdown) AND browser extension (`extension/`: popup and options page, plus in-page media capture UI where applicable).
- **Theme support (binding):** Must preserve `system`, `light`, and `dark` theme modes controlled via `data-theme` / `color-scheme`.
- **Offline & privacy constraints (binding):** Strict Tauri CSP (`default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`), zero telemetry, zero external runtime network requests (any custom fonts must be bundled locally or use local/system stacks).
- **Performance & ergonomics:** Row-virtualized download list remaining responsive at 10,000 items (`< 100ms`), full keyboard shortcut coverage, drag-and-drop queue priority reordering, native `<dialog>` modal accessibility, and clear handling of non-resumable servers, expired links, and DRM/live stream limitations.
- **Live transfer visibility priority:** Active speed, per-segment dynamic progress, and queue status should be legible at a glance without hunting through modals.

## Brand Commitments

- Name: **LinuxDM**.
- Open to refreshing the visual identity and brand mark so the desktop app and browser extension form a single uniform system.

## Evidence on Hand

- Requirements specification: `LinuxDM-Project-Requirements.md`
- Architecture & stream documentation: `README.md`
- Desktop app frontend: `app/src/App.tsx`, `app/src/styles.css`, `app/src/components/*`
- Browser extension UI: `extension/src/popup/*`, `extension/src/options/*`, `extension/src/content.ts`
- Existing app icons: `app/src-tauri/icons/*`, `extension/icons/*`
- No real user testimonials or external benchmarks exist; never fabricate metrics, claims, or downloads beyond clearly labeled preview/demo fixtures if used during local UI verification.

## Product Principles

1. **Live visibility without modal hunting:** Transfer speed, dynamic segment activity, and queue progress stay legible directly in the primary workspace.
2. **One uniform grammar across every surface:** Main window, sidebar, tables, all dialogs, and browser extension popup/options share the exact same tokens, controls, states, and rhythm.
3. **Earn trust through native Linux craft:** Respect system/light/dark themes, strict offline CSP, keyboard-first workflows, and crisp scannable density.
4. **Honest technical telemetry:** Surface resumability, active connections, byte-range segments, errors, and speed limits clearly with tabular precision and calm state hierarchy.
