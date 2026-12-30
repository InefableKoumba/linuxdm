---
name: "LinuxDM"
description: "Native Linux download manager and browser extension visual system built on Swiss railway timetable clarity, a committed dark Alpine-Slate anchor, and live multi-segment telemetry."
colors:
  signal-primary: "#c8281e"
  signal-primary-dark: "#d13329"
  signal-primary-hover: "#ae2017"
  signal-primary-hover-dark: "#e04137"
  signal-primary-text: "#ffffff"
  track-active: "#1b5299"
  track-active-dark: "#6ba6ff"
  track-active-bg: "#dce8f8"
  track-active-bg-dark: "#182a46"
  state-ok: "#146e44"
  state-ok-dark: "#4bd693"
  state-ok-bg: "#dcf2e7"
  state-ok-bg-dark: "#123024"
  state-warn: "#945500"
  state-warn-dark: "#f5b942"
  state-warn-bg: "#fef0d6"
  state-warn-bg-dark: "#33250c"
  state-err: "#b4231a"
  state-err-dark: "#ff8078"
  state-err-bg: "#fce1df"
  state-err-bg-dark: "#3b1718"
  rail-bg: "#19202b"
  rail-bg-dark: "#0f141c"
  rail-surface: "#11161e"
  rail-surface-dark: "#0a0e14"
  rail-hover: "#222b3a"
  rail-hover-dark: "#18202d"
  rail-active: "#2a3649"
  rail-active-dark: "#212c3e"
  rail-border: "#2c3748"
  rail-border-dark: "#232d3d"
  rail-text: "#f2f5f9"
  rail-muted: "#a4b2c4"
  rail-muted-dark: "#99a8bc"
  rail-count-bg: "#11161e"
  rail-count-bg-dark: "#0a0e14"
  rail-count-text: "#c2cedd"
  rail-count-text-dark: "#b2c0d2"
  bg-canvas: "#ffffff"
  bg-canvas-dark: "#151b24"
  bg-band: "#f1f4f8"
  bg-band-dark: "#11161e"
  bg-subtle: "#f7f8fa"
  bg-subtle-dark: "#0d1219"
  bg-hover: "#edf1f7"
  bg-hover-dark: "#1d2532"
  bg-selected: "#e8f0fc"
  bg-selected-dark: "#1b2d4a"
  text-primary: "#141923"
  text-primary-dark: "#eff3f8"
  text-secondary: "#434e5e"
  text-secondary-dark: "#bcc7d6"
  text-muted: "#556275"
  text-muted-dark: "#96a5b8"
  border: "#d5dce6"
  border-dark: "#273142"
  border-strong: "#b4c0d0"
  border-strong-dark: "#3d4b63"
  rule-major: "#19202b"
  rule-major-dark: "#42536e"
  track-well: "#dce3ed"
  track-well-dark: "#232d3d"
  scrollbar-thumb: "#9aa7b8"
  scrollbar-thumb-dark: "#45546b"
  scrollbar-track: "#eef2f6"
  scrollbar-track-dark: "#11161e"
typography:
  display:
    fontFamily: "Public Sans Variable, Public Sans, system-ui, -apple-system, Noto Sans, sans-serif"
    fontSize: "1.25rem"
    fontWeight: 700
    lineHeight: 1.15
    letterSpacing: "-0.02em"
    fontFeature: "\"tnum\""
  headline:
    fontFamily: "Public Sans Variable, Public Sans, system-ui, -apple-system, Noto Sans, sans-serif"
    fontSize: "0.9375rem"
    fontWeight: 700
    lineHeight: 1.3
    letterSpacing: "-0.01em"
  title:
    fontFamily: "Public Sans Variable, Public Sans, system-ui, -apple-system, Noto Sans, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 600
    lineHeight: 1.4
    letterSpacing: "0em"
  body:
    fontFamily: "Public Sans Variable, Public Sans, system-ui, -apple-system, Noto Sans, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 400
    lineHeight: 1.4
    letterSpacing: "0em"
  body-sm:
    fontFamily: "Public Sans Variable, Public Sans, system-ui, -apple-system, Noto Sans, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 600
    lineHeight: 1.4
    letterSpacing: "0em"
  label:
    fontFamily: "Public Sans Variable, Public Sans, system-ui, -apple-system, Noto Sans, sans-serif"
    fontSize: "0.6875rem"
    fontWeight: 700
    lineHeight: 1.4
    letterSpacing: "0.06em"
  mono:
    fontFamily: "JetBrains Mono Variable, JetBrains Mono, ui-monospace, Fira Mono, monospace"
    fontSize: "0.6875rem"
    fontWeight: 600
    lineHeight: 1.35
    letterSpacing: "0.04em"
    fontFeature: "\"tnum\""
rounded:
  xs: "3px"
  sm: "4px"
  md: "6px"
spacing:
  2xs: "2px"
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "20px"
components:
  button-primary:
    backgroundColor: "{colors.signal-primary}"
    textColor: "{colors.signal-primary-text}"
    typography: "{typography.body-sm}"
    rounded: "{rounded.sm}"
    padding: "0 11px"
    height: "32px"
  button-primary-hover:
    backgroundColor: "{colors.signal-primary-hover}"
    textColor: "{colors.signal-primary-text}"
  button-secondary:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.text-primary}"
    typography: "{typography.body-sm}"
    rounded: "{rounded.sm}"
    padding: "0 11px"
    height: "32px"
  button-secondary-hover:
    backgroundColor: "{colors.bg-hover}"
    textColor: "{colors.text-primary}"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.text-secondary}"
    typography: "{typography.body-sm}"
    rounded: "{rounded.sm}"
    padding: "0 11px"
    height: "32px"
  button-ghost-hover:
    backgroundColor: "{colors.bg-hover}"
    textColor: "{colors.text-primary}"
  button-danger:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.state-err}"
    typography: "{typography.body-sm}"
    rounded: "{rounded.sm}"
    padding: "0 11px"
    height: "32px"
  button-danger-hover:
    backgroundColor: "{colors.state-err-bg}"
    textColor: "{colors.state-err}"
  input-search:
    backgroundColor: "{colors.bg-subtle}"
    textColor: "{colors.text-primary}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    padding: "0 9px"
    height: "32px"
  input-field:
    backgroundColor: "{colors.bg-subtle}"
    textColor: "{colors.text-primary}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    padding: "7px 10px"
    height: "34px"
  nav-rail-item:
    backgroundColor: "transparent"
    textColor: "{colors.rail-text}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    padding: "4px 8px"
    height: "29px"
  nav-rail-item-hover:
    backgroundColor: "{colors.rail-hover}"
    textColor: "{colors.rail-text}"
  nav-rail-item-active:
    backgroundColor: "{colors.rail-active}"
    textColor: "{colors.signal-primary-text}"
  status-tag-downloading:
    backgroundColor: "{colors.track-active-bg}"
    textColor: "{colors.track-active}"
    typography: "{typography.label}"
    rounded: "{rounded.xs}"
    padding: "2px 7px"
  status-tag-finished:
    backgroundColor: "{colors.state-ok-bg}"
    textColor: "{colors.state-ok}"
    typography: "{typography.label}"
    rounded: "{rounded.xs}"
    padding: "2px 7px"
  status-tag-paused:
    backgroundColor: "{colors.state-warn-bg}"
    textColor: "{colors.state-warn}"
    typography: "{typography.label}"
    rounded: "{rounded.xs}"
    padding: "2px 7px"
  status-tag-error:
    backgroundColor: "{colors.state-err-bg}"
    textColor: "{colors.state-err}"
    typography: "{typography.label}"
    rounded: "{rounded.xs}"
    padding: "2px 7px"
  detent-cap:
    backgroundColor: "{colors.bg-subtle}"
    textColor: "{colors.text-secondary}"
    typography: "{typography.mono}"
    rounded: "{rounded.xs}"
    padding: "0 7px"
    height: "22px"
  detent-cap-active:
    backgroundColor: "{colors.rail-bg}"
    textColor: "{colors.signal-primary-text}"
  live-track-lane-card:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.text-secondary}"
    typography: "{typography.mono}"
    rounded: "{rounded.sm}"
    padding: "7px 9px"
  rail-telemetry-card:
    backgroundColor: "{colors.rail-surface}"
    textColor: "{colors.rail-text}"
    typography: "{typography.display}"
    rounded: "{rounded.md}"
    padding: "12px"
---

# Design System: LinuxDM

## Overview

**Creative North Star: "Alpine Dispatch"**

LinuxDM is designed as an operational Swiss railway dispatch board translated into a native Linux desktop utility and companion browser extension. A permanently dark Alpine-Slate navigation rail anchors every primary view, establishing clear spatial hierarchy beside a crisp, high-contrast timetable canvas that shifts seamlessly between Light, Dark, and Follow System themes. Rather than hiding transfer mechanics behind dialogs, LinuxDM keeps aggregate throughput, active connection slots, and per-segment dynamic progress legible directly inside the workspace.

Every surface—the Tauri desktop window, native `<dialog>` modals, the Chromium/Firefox toolbar popup, the Capture Rules options page, and in-page video capture overlays—speaks one disciplined grammar. Chromatic signals carry unambiguous operational meaning: Signal Vermilion marks the brand plate and primary dispatch actions, Alpine Cobalt tracks live multi-lane transfer flow and keyboard focus, Meadow Green confirms completed files, Platform Amber marks paused or scheduled states, and Signal Crimson flags interrupted transfers. All type is bundled offline to uphold strict zero-network privacy and Tauri CSP constraints.

**Key Characteristics:**
- Committed dark Alpine-Slate navigation rail (`#19202b` light / `#0f141c` dark) and matching extension mastheads that anchor brand identity across every theme mode.
- Architectural 2px major rules and crisp 1px borders organizing dense, tabular timetable rows without decorative clutter.
- Inline multi-segment micro-tracks and a collapsible docked Live Track Monitor surfacing up to 16 parallel byte-range lanes without modal hunting.
- Strict cross-surface token parity between the desktop app (`app/src/styles.css`) and browser extension (`extension/src/shared/tokens.css`), supporting `system`, `light`, `dark`, and `forced-colors` modes.
- Fully offline, self-hosted `Public Sans Variable` and `JetBrains Mono Variable` typography with tabular figures across every speed, byte, percentage, and ETA column.

## Colors

A cool slate-anchored neutral palette keeps dense transfer tables calm while reserving saturated railway signal hues strictly for operational state and primary dispatch actions. All tokens support `light`, `dark`, and `system` modes via `:root[data-theme]`, `@media (prefers-color-scheme: dark)`, and CSS `light-dark()`, with WCAG `forced-colors: active` fallbacks on desktop controls and progress fills.

### Primary
- **Signal Vermilion** (`#c8281e` light / `#d13329` dark; `--signal-primary`): Brand mark fill, primary dispatch actions (`Add URL`, `Start Queue`, `Save Rules`, primary recovery CTAs), active settings tab underline, and the 2px top/bottom brand rule on extension headers and in-page overlays. Deepened slightly from pure railway scarlet to meet contrast targets with white labels in both themes.
- **Signal Vermilion Hover** (`#ae2017` light / `#e04137` dark; `--signal-primary-hover`): Hover state for primary dispatch buttons.
- **Signal On-Primary White** (`#ffffff`; `--signal-primary-text`): Button labels and brand mark strokes sitting on Signal Vermilion.

### Secondary
- **Alpine Cobalt** (`#1b5299` light / `#6ba6ff` dark; `--track-active`, `--focus-ring`): Active downloading lane fills, `downloading` status dots and tags, stream protocol chips (`HLS`, `DASH`, `HTTP Range`), active sort indicators, native form `accent-color`, text carets, and global `:focus-visible` outlines.
- **Alpine Cobalt Tint** (`#dce8f8` light / `#182a46` dark; `--track-active-bg`): Background fill for `downloading` status tags, stream protocol chips, pressed toggle buttons, selected stream quality options, info notices, active speed-cap detents in dark mode, and text selection highlights.

### Tertiary
- **Meadow Green** (`#146e44` light / `#4bd693` dark; `--state-ok`) & **Meadow Tint** (`#dcf2e7` light / `#123024` dark; `--state-ok-bg`): Finished transfers, completed segment lanes, connected native-host status indicator in the extension popup, and saved-rule confirmations.
- **Platform Amber** (`#945500` light / `#f5b942` dark; `--state-warn`) & **Platform Amber Tint** (`#fef0d6` light / `#33250c` dark; `--state-warn-bg`): Queued and paused transfers, scheduled queue clock icons (`--state-warn-dark` inside the dark rail), capped throughput sparkline bars, warning notices, and disconnected/idle host prompts.
- **Signal Crimson** (`#b4231a` light / `#ff8078` dark; `--state-err`) & **Signal Crimson Tint** (`#fce1df` light / `#3b1718` dark; `--state-err-bg`): Failed transfers, error lane fills, inline dock error strips, destructive Delete buttons, and extension host-authorization errors.

### Neutral
- **Alpine-Slate Rail** (`#19202b` light / `#0f141c` dark; `--rail-bg`): Full-height desktop sidebar background, narrow-viewport header bar, light-mode active speed-cap detent, and extension popup/options masthead background.
- **Rail Recessed Surface** (`#11161e` light / `#0a0e14` dark; `--rail-surface`, `--rail-count-bg`): Recessed Aggregate Speed telemetry card, rail count pills, version tag, mobile filter select, and extension popup capture toggle pill.
- **Rail Interactive States** (`#222b3a` / `#18202d` `--rail-hover`; `#2a3649` / `#212c3e` `--rail-active`; `#2c3748` / `#232d3d` `--rail-border`): Sidebar hover/active row fills and structural rail dividers.
- **Rail Text Hierarchy** (`#f2f5f9` `--rail-text`; `#a4b2c4` / `#99a8bc` `--rail-muted`; `#c2cedd` / `#b2c0d2` `--rail-count-text`): High-legibility light ink on the permanently dark rail (`color-scheme: dark`).
- **Workspace Surfaces** (`#ffffff` / `#151b24` `--bg-canvas`; `#f1f4f8` / `#11161e` `--bg-band`; `#f7f8fa` / `#0d1219` `--bg-subtle`; `#edf1f7` / `#1d2532` `--bg-hover`; `#e8f0fc` / `#1b2d4a` `--bg-selected`): Layered neutral hierarchy separating the crisp timetable canvas and cards from banded headers/docks/footers, subtle input wells, row hover, and selected timetable rows.
- **Workspace Text Hierarchy** (`#141923` / `#eff3f8` `--text-primary`; `#434e5e` / `#bcc7d6` `--text-secondary`; `#556275` / `#96a5b8` `--text-muted`): Primary filenames and metrics, secondary column headers and form labels, and muted URLs, dates, and hints.
- **Borders, Major Rules & Tracks** (`#d5dce6` / `#273142` `--border`; `#b4c0d0` / `#3d4b63` `--border-strong`; `#19202b` / `#42536e` `--rule-major`; `#dce3ed` / `#232d3d` `--track-well`; `#9aa7b8` / `#45546b` `--scrollbar-thumb`; `#eef2f6` / `#11161e` `--scrollbar-track`): Crisp 1px dividers, stronger control strokes, 2px timetable section rules, recessed progress wells, and thin theme-aware scrollbars.

### Named Rules
**The Signal Restraint Rule.** Signal Vermilion (`--signal-primary`) is reserved exclusively for the BrandMark emblem, primary dispatch actions (including hovered stream-dispatch quality pills), active tab underlines, and extension masthead/overlay accent bars—never for active progress bars, selected table rows, or generic decorative fills.

**The Committed Rail Rule.** Navigation rails and extension mastheads always render in dark Alpine-Slate (`color-scheme: dark`) even when the workspace is in Light mode, shifting only from `#19202b` (light theme) to `#0f141c` (dark theme) so the brand anchor never washes out.

**The Cross-Surface Token Parity Rule.** Every shared semantic token in `extension/src/shared/tokens.css` must match the exact light and dark hex values defined in `app/src/styles.css` so desktop windows, dialogs, and browser extension panels read as one native tool.

## Typography

**Display / UI Font:** `Public Sans Variable` (fallback `"Public Sans", system-ui, -apple-system, "Noto Sans", sans-serif`)
**Body Font:** `Public Sans Variable` (same stack; bundled via `@fontsource-variable/public-sans`)
**Label / Mono Font:** `JetBrains Mono Variable` (fallback `"JetBrains Mono", ui-monospace, "Fira Mono", monospace`; bundled via `@fontsource-variable/jetbrains-mono`)

**Character:** Compact, neo-grotesque clarity modeled on civic and transit signage, paired with a high-x-height developer monospace for lane indices, byte counters, shortcuts, and file paths. Every numeric readout locks to tabular figures so live speed updates never jitter horizontally.

### Hierarchy
- **Display** (700, `1.25rem` / 20px via `--text-lg`, line-height `1.15`, tracking `-0.02em`, tabular numerals): Live aggregate throughput readout inside the pinned rail telemetry card.
- **Headline** (700, `0.9375rem` / 15px via `--text-md`, line-height `1.3`, tracking `-0.01em` to `-0.02em`): Desktop and popup `LinuxDM` brand wordmark, modal dialog headers (`h1`), empty-state titles, and modal stat figures.
- **Title** (600–700, `0.8125rem` / 13px via `--text-base`, line-height `1.4`): Timetable file names (600), active sidebar items (600), Live Track Monitor title (700), and queue banner title (700).
- **Body** (400–500, `0.8125rem` / 13px via `--text-base`, line-height `1.4`): Default document size across timetable cells, form inputs, dialog copy (line-height `1.5`), and sidebar navigation labels (500).
- **Control / Small** (600, `0.75rem` / 12px via `--text-sm`, line-height `1.4`): Buttons, form labels, modal section headings (700), status bar text, dock summaries, and table dates.
- **Label** (700, `0.6875rem` / 11px via `--text-xs`, line-height `1.4`, uppercase, tracking `0.04em`–`0.09em`): Sidebar section headers (`0.09em`), telemetry headers (`0.08em`), options fieldset legends (`0.08em`), table column headers (`0.06em`), and status tags (`0.04em`). Also used at weight 400–500 sentence-case for row host/error subtitles and dock paths.
- **Mono** (600–700, `0.6875rem` / 11px and `10px`–`10.5px` compact variants via `--font-mono`, tabular numerals): Lane labels (`LANE 01`), stream chips (`HLS`, `DASH`), speed-cap detents (`∞`, `512K`, `2M`, `10M`), active connection capacity (`2 / 3`), keyboard hints (`Ctrl+F`, `Alt`), URLs, save paths, and capture-rule textareas.

### Named Rules
**The Tabular Telemetry Rule.** Every live or comparable numeric field—speeds, sizes, percentages, ETAs, connection counts, lane indices, and queue ratios—must apply `font-variant-numeric: tabular-nums` (`.tabular`) and right-align inside timetable numeric columns so ticking transfers never cause column jitter.

**The Self-Hosted Type Rule.** Both `app/` and `extension/` bundle variable font assets locally (`@fontsource-variable/*`); external font CDNs are prohibited to honor LinuxDM's offline-first Tauri CSP (`default-src 'self'`).

## Layout

LinuxDM uses an operational full-viewport shell (`100vw × 100vh`, `overflow: hidden`) targeting `1160×740` default windows down to `820×540` minimum and narrow tiled panes. Spacing follows a disciplined 4px base rhythm (`2px`, `4px`, `8px`, `12px`, `16px`, `20px`) tuned for high-density desktop scanning.

- **Two-Column Desktop Shell:** A fixed `244px` left Alpine-Slate rail sits beside a `minmax(0, 1fr)` vertical three-band right column (`grid-template-rows: auto minmax(0, 1fr) auto`):
  1. **Top Dispatch Toolbar:** `52px` minimum height (`padding: 8px 16px`), horizontal action groups separated by `20px` 1px vertical rules, fluid `clamp(190px, 24vw, 290px)` search box, and icon Settings trigger.
  2. **Main Pane:** Optional banded Queue Banner (`9px 16px`), scrollable row-virtualized Download Timetable (`52px` fixed row height, 12-row overscan, `min-inline-size: 880px` with fixed column widths: flexible Name, `92px` Size, `176px` Progress, `98px` Speed, `62px` ETA, `118px` Status, `132px` Added, `44px` Actions), and the collapsible docked Live Track Monitor pinned directly beneath the table.
  3. **Bottom Status Bar:** `34px` minimum height (`padding: 5px 16px`), showing filter/active counts on the left and global speed-cap detents + bold aggregate speed readout (`min-width: 82px` right-aligned) on the right.
- **Responsive Breakpoints:**
  - **`<= 960px` (Compact Tiled Desktop):** Rail narrows to `196px`; optional toolbar text labels (`Resume All`, `Pause All`) and `Ctrl+F` kbd hints hide; table drops Size, ETA, and Added columns (`min-inline-size: 560px`) while surfacing total size inline in the filename subtitle.
  - **`<= 720px` (Narrow Tiled Window):** Two-column shell collapses to a single column (`grid-template-columns: 1fr; grid-template-rows: auto minmax(0, 1fr)`). The rail flattens into a single-row dark header bar containing the brand mark, a native `<select>` filter dropdown (`max-width: 196px`), and a compact monospace speed badge. Speed and Status columns fold into an inline compact status tag and inline row speed; modal two-column forms and 3-column stat bands stack to 1 column; Live Track Dock defaults collapsed on narrow startup.
- **Browser Extension Surfaces:**
  - **Toolbar Popup:** Fixed `356px` width, `12px 14px` dark Alpine-Slate header with `2px solid var(--signal-primary)` bottom accent rule, `14px` padded content stack (`12px` gap) housing the connection/telemetry card and detected media list (`max-height: 300px`), and a `10px 14px` banded footer with equal-width action buttons.
  - **Capture Rules Options Page:** Full-bleed dark Alpine-Slate masthead (`20px 18px`, `2px` vermilion bottom rule) above a `740px` centered container (`padding: 22px 18px 40px`) holding a single bordered rule card divided into `18px 20px` fieldsets and a `13px 20px` banded action footer. The two-column site allow/block list stacks to 1 column at `<= 600px`.
  - **In-Page Capture Overlays (`content.ts`):** Isolated Shadow DOM floating video capture button anchored `10px` inset from the top-right corner of the largest visible `<video>` or player `<iframe>` (with `340px` dropdown quality panel), plus `310px`-max bottom-right confirmation toasts (`right: 18px; bottom: 18px`).

### Named Rules
**The Single-Viewport Dispatch Rule.** The desktop window never scrolls at the document level; scroll containment lives strictly inside `.sidebar-scroll`, `.table-scroll`, and `.dialog-body` so the rail telemetry card, top dispatch toolbar, Live Track Monitor, and bottom status bar remain persistently anchored.

**The Progressive Column Folding Rule.** When desktop window width tightens (`<= 960px`, `<= 720px`), secondary columns fold out of the grid while their essential values (file size, status tag, live speed) re-surface inline inside the Name and Progress cells rather than disappearing or causing horizontal squish.

## Elevation & Depth

LinuxDM relies on **flat tonal layering and architectural rules** across all persistent workspace panes, reserving soft ambient drop shadows exclusively for transient floating overlays (`context-menu`, native `<dialog>`, and in-page extension overlays). Depth inside the workspace is communicated through surface step contrast (`--bg-subtle` -> `--bg-band` -> `--bg-canvas` and `--rail-surface` recessed inside `--rail-bg`) paired with 1px structural borders and 2px major rules (`--rule-major`).

### Shadow Vocabulary
- **Context Menu (`--shadow-menu`):** Light `0 10px 28px -4px rgba(14, 19, 26, 0.18), 0 2px 6px rgba(14, 19, 26, 0.08)`; Dark `0 12px 32px -4px rgba(0, 0, 0, 0.55), 0 2px 8px rgba(0, 0, 0, 0.35)`. Applied to `.context-menu` row action popovers (`z-index: 100`).
- **Modal Dialog (`--shadow-dialog`):** Light `0 24px 56px -12px rgba(14, 19, 26, 0.28), 0 4px 14px rgba(14, 19, 26, 0.1)`; Dark `0 28px 64px -12px rgba(0, 0, 0, 0.65), 0 4px 16px rgba(0, 0, 0, 0.4)`. Applied to native top-layer `<dialog class="app-dialog">` over a `rgba(14, 19, 26, 0.54)` backdrop scrim.
- **Timetable Major Rule (`box-shadow: inset 0 -2px 0 var(--rule-major)`):** Anchors the sticky `<thead>` cleanly over scrolling rows without layout shift.
- **Input Focus Inset (`box-shadow: 0 0 0 1px var(--focus-ring)`):** Sharpens focused inputs and `.search-box:focus-within` alongside a `1px` `--focus-ring` border shift, creating a crisp 2px visual focus border without shifting adjacent layout.

**Overlay Motion:** Native `<dialog>` surfaces enter and exit with a `180ms cubic-bezier(0.22, 1, 0.36, 1)` opacity + `translateY(6px) scale(0.985)` top-layer transition (`@starting-style` + `transition-behavior: allow-discrete` with a `data-closing` animation fallback for engines lacking discrete exit support) and a `180ms ease-out` backdrop fade. Under `prefers-reduced-motion: reduce`, transform motion is suppressed and duration compresses to `80ms`.

### Named Rules
**The Flat Workspace, Lifted Overlay Rule.** Persistent layout chrome (sidebar, toolbar, timetable, Live Track Monitor, status bar, popup/options cards) stays completely flat with zero drop shadow; soft elevation shadows appear only on transient overlays that float above the canvas.

## Shapes

LinuxDM's geometry favors crisp, engineered Swiss edges over soft pill shapes.

- **Three-Step Corner Scale:**
  - **Extra-Small (`3px`; `--radius-xs`):** Status tags, stream protocol chips, rail count badges, speed-cap detent buttons, keyboard shortcut hints, version tags, and micro-track wells.
  - **Small (`4px`; `--radius-sm`):** All buttons, inputs, search boxes, sidebar navigation items, lane cards, notice boxes, quality picker rows, BrandMark container, popup status card, and media item cards.
  - **Medium (`6px`; `--radius-md`):** Modal dialogs, context menus, the pinned rail telemetry card, empty-state icon badge, options rule card, and in-page capture dropdown/toast shells.
  - **Circular (`50%`):** Strictly limited to tiny operational status indicator dots (`6px` lane dot, `7px` timetable row dot, `9px` popup host-connection dot). Full-pill (`9999px`) controls are not part of the system.
- **Architectural 2px Rules:** Major section boundaries use `2px solid var(--rule-major)` (below sticky table headers, above the Live Track Monitor dock, below dialog headers, below extension media headings and options `<legend>` titles). Extension mastheads, active settings tabs, and in-page capture surfaces use `2px solid var(--signal-primary)` as a concise brand signature.
- **Notice Boxes:** Crisp 1px border blended at `color-mix(in srgb, <state-color> 35%, var(--border))` over a soft semantic tint fill—no thick colored left accent stripe.
- **BrandMark Emblem:** A `32×32`-grid square (corner radius `4.5`, about `4px` at sidebar size) filled with `var(--signal-primary)`, holding a solid white download arrow split into three parallel lanes by `2`-unit gaps, with 45° cuts—one file fetched over several connections. `brand/icon.svg` is the master; `brand/build-icons.sh` regenerates the app, tray, extension, and website icons from it. Inline copies are rendered at `28px` in the desktop sidebar, `24px` in the extension popup, `32px` in the options masthead, and `18px` in the in-page video capture button.

### Named Rules
**The Three-Step Precision Radius Rule.** Stick strictly to `3px` (`--radius-xs`), `4px` (`--radius-sm`), and `6px` (`--radius-md`) across all surfaces; never introduce pill buttons (`9999px`) or arbitrary intermediate radii.

## Components

Interactive controls feel crisp, immediate, and mechanical—hover states are guarded by `@media (hover: hover)`, state transitions run `140ms ease` only under `prefers-reduced-motion: no-preference`, and every interactive element exposes a `2px solid var(--focus-ring)` keyboard focus outline (`outline-offset: 2px`).

### Buttons
- **Shape:** Crisp small radius (`4px`; `--radius-sm`), `32px` minimum block height (`28px` compact, `34px` in Options footer), `0 11px` padding (`0 9px` compact, `0 8px` icon-only), `6px` icon-label gap, `12px` semibold (600) typography.
- **Primary:** Signal Vermilion (`--signal-primary`) background and border, white text (`--signal-primary-text`); darkens/brightens on hover to `--signal-primary-hover`. Used for `Add URL`, `Start Queue`, `Save Rules`, and primary recovery actions.
- **Secondary (Default):** Canvas background (`--bg-canvas`), strong border (`--border-strong`), primary text (`--text-primary`); hover shifts to `--bg-hover` with `--text-muted` border; active press shifts to `--bg-band`; `aria-pressed="true"` toggles to Alpine Cobalt tint (`--track-active-bg` / `--track-active`).
- **Ghost:** Transparent background and border, secondary text (`--text-secondary`); reveals `--bg-hover` and primary text on hover. Used for global `Resume All` / `Pause All`, dialog close icons, and dock collapse/copy utilities.
- **Danger:** Canvas background, crimson text (`--state-err`), `color-mix(in srgb, var(--state-err) 45%, var(--border-strong))` border; hover fills with `--state-err-bg` and solid `--state-err` border. Disabled buttons drop to `opacity: 0.42` with `cursor: not-allowed`.

### Chips & Detents
- **Status Tags:** Compact `3px` radius (`--radius-xs`), `2px 7px` padding, `11px` bold uppercase (`letter-spacing: 0.04em`), paired semantic text and soft tint background across Downloading (Cobalt), Finished (Meadow Green), Paused/Queued (Platform Amber), and Error (Signal Crimson).
- **Stream Protocol Chips:** `3px` radius, `1px 5px` (desktop) or `2px 5px` (extension), `10px` bold uppercase `JetBrains Mono` in Alpine Cobalt on Cobalt Tint (`HLS`, `DASH`, `HTTP Range`, `PAGE`).
- **Global Speed-Cap Detents:** Compact `22px`-tall `3px`-radius `JetBrains Mono` (`10.5px`, 600) preset buttons (`∞`, `512K`, `2M`, `10M`, plus dynamic custom cap button) in the status bar. Unselected uses `--bg-subtle` + `--border`; selected (`aria-pressed="true"`) locks to Alpine-Slate (`--rail-bg` with `#ffffff` text) in Light mode and Alpine Cobalt Tint (`--track-active-bg` / `--track-active`) in Dark mode.

### Cards / Containers
- **Rail Aggregate Speed Telemetry Card:** Recessed `--rail-surface` card (`6px` radius, `1px solid var(--rail-border)`, `12px` padding) pinned at the bottom of the sidebar via `margin-top: auto`. Displays uppercase `Aggregate Speed` label + monospace connection count, `20px` bold tabular speed readout, a 20-column bar sparkline (`26px` height, `2px` gap; bars in `#6ba6ff` active, `#f5b942` when `>= 92%` of cap, `--rail-border` when idle), and active count / cap summary footer. Clicking jumps directly to active transfers.
- **Extension Status & Telemetry Card:** `4px` radius bordered `--bg-canvas` container splitting a `11px 12px` host connection header (9px semantic dot + status title/detail) from a `8px 12px` banded (`--bg-band`) live throughput strip showing aggregate speed and an active-transfer badge.
- **Modal Stat Items & Options Rule Card:** Subtle/canvas bordered containers (`4px`–`6px` radius) using flat borders and 2px major rules rather than drop shadows.

### Inputs / Fields
- **Toolbar Search Box:** `32px` height, `4px` radius, `--bg-subtle` fill, `1px solid var(--border-strong)`, leading search icon, borderless input, and trailing `Ctrl+F` monospace hint chip (swaps to a clear button when populated). Focus shifts background to `--bg-canvas`, border to `--focus-ring`, and adds `box-shadow: 0 0 0 1px var(--focus-ring)`.
- **Form Inputs, Selects & Textareas:** `34px` minimum height, `7px 10px` padding (`8px 10px` in Options), `4px` radius, `--bg-subtle` fill transitioning to `--bg-canvas` on focus with `--focus-ring` border + `1px` inset ring; read-only fields use `--bg-band`; disabled controls use `opacity: 0.55`.
- **Checkboxes:** `15×15` (`14×14` in popup capture toggle) native inputs styled via `:root { accent-color: var(--track-active); }`.

### Navigation
- **Alpine-Slate Sidebar Rail:** Scrollable middle container (`.sidebar-scroll`) with 11px uppercase bold section headers (`Status` with monospace `active / max` slot capacity, `Categories`, `Queues` with inline `+` action). Rows are `29px` min-height `4px`-radius buttons with `15px` Lucide icons (`strokeWidth={1.75}`), truncated labels, and right-aligned tabular count badges (`--rail-count-bg`). Active items use `--rail-active` fill, bright white text/icons, and a subtle slate-blue border. Scheduled queues display a `12px` amber clock icon beside an adjacent inline `26×26` edit button.
- **Settings Tabs:** Horizontal strip bordered by `1px solid var(--border)`; each `.tab-btn` uses `8px 13px` padding and a `2px` bottom indicator that lights up in `--signal-primary` when active.

### Dialogs & Overlays
- **Native Modal Dialogs (`ModalDialog`):** Built on native `<dialog class="app-dialog">` (`min(580px, 92vw)`, or `min(760px, 94vw)` for `.wide`), `6px` radius, `1px solid var(--border-strong)`, `--shadow-dialog`, `14px 18px` banded header with `2px solid var(--rule-major)` bottom border, `16px 18px` scrollable body (`14px` vertical stack), and `12px 18px` banded footer. Opens via `showModal()` with automatic focus placement (`[data-autofocus]` or first enabled input), `closedby="any"` light dismiss (plus pointer-rect fallback), and top-layer animation.
- **Row Context Menu:** Fixed `210px`-min popover (`6px` radius, `5px` padding, `--shadow-menu`) with `30px` icon-labeled items, `1px` separators, and crimson danger item at bottom.

### Live Track Monitor & Inline Multi-Segment Track
- **Inline Micro-Track (Table Cell):** A `7px`-tall `3px`-radius recessed `--track-well` segmented into up to 8 proportional flex lanes (`2px` gap, `1px` inner padding), each independently filling in `--track-active` (shifting to `--state-ok` at `>= 99.9%`, `--state-warn` when paused/queued, `--state-err` on error), paired with tabular percentage and downloaded-bytes metadata directly beneath.
- **Docked Live Track Monitor (`.track-dock`):** Anchored beneath the timetable by a `2px solid var(--rule-major)` top border on `--bg-band`. Header carries collapse toggle, file title, status tag, transport/stream mode chip (`HTTP Range`, `Single Stream`, `HLS 2160p`), live speed/lane/ETA summary, and quick Pause/Resume, Folder, and Details buttons. When expanded, displays a responsive `.lane-grid` (`repeat(auto-fit, minmax(112px, 1fr))`, `6px` gap) of up to 16 `LANE NN` cards (`--bg-canvas`, `4px` radius, `7px 9px` padding, `6px` state dot, monospace lane ID + percent, `6px`-tall progress bar), an optional inline error recovery strip (`Refresh Address` / `Restart`), full selectable monospace save path, `Copy URL`, and an inline per-download `Cap (KiB/s)` form.

### Extension Capture Surfaces
- **Media Quality Picker (Popup & In-Page Panel):** Compact `4px`-radius quality buttons (`2160p60 ≈ 2.4 GiB`, `1080p60`, `Audio only`) displaying tabular size estimates that switch to Signal Vermilion on hover to signify immediate dispatch into LinuxDM.
- **In-Page Floating Capture Pill & Toast:** Closed Shadow DOM pill anchored over detected video players pairing the `18px` BrandMark, `Download video` label, tabular count pill, and dismiss `×` button in dark Alpine-Slate, opening a `340px` vermilion-topped quality panel; dispatches confirm via a `3.2s` bottom-right Alpine-Slate toast with a `2px` vermilion top border.

## Do's and Don'ts

### Do:
- **Do** define and update shared color tokens in lockstep across `app/src/styles.css` and `extension/src/shared/tokens.css`, preserving Light, Dark, and System theme parity (`data-theme` and `light-dark()`).
- **Do** keep navigation rails and extension mastheads in committed dark Alpine-Slate (`#19202b` light / `#0f141c` dark) with `color-scheme: dark` across every theme mode.
- **Do** apply `font-variant-numeric: tabular-nums` and right alignment on all live speed, size, percentage, ETA, and lane readouts so active transfers never jitter.
- **Do** reserve Signal Vermilion (`#c8281e` / `#d13329`) for the BrandMark, primary dispatch CTAs, active tab underlines, and extension masthead/overlay accent rules.
- **Do** use native `<dialog>` via `ModalDialog` (`showModal()`, `closedby="any"`, reduced-motion-safe `@starting-style` transitions) for all modal workflows.
- **Do** maintain the 3-step precision radius scale (`3px`, `4px`, `6px`) and flat tonal banding (`--bg-subtle`, `--bg-band`, `--bg-canvas`) separated by 1px borders and 2px `--rule-major` dividers.
- **Do** bundle all UI and monospace fonts locally (`@fontsource-variable/public-sans`, `@fontsource-variable/jetbrains-mono`) and inline SVG icons (`lucide-react` / `BrandMark`) to honor strict offline Tauri CSP.

### Don't:
- **Don't** apply drop shadows to persistent workspace panels (rail, toolbar, timetable, Live Track Monitor, status bar, or cards)—reserve shadows exclusively for transient floating overlays.
- **Don't** use Signal Vermilion for active progress tracks, selected timetable rows, focus rings, or neutral badges—use Alpine Cobalt (`--track-active`) for live flow and focus.
- **Don't** use thick colored left-border accent stripes on notice boxes or cards—use crisp 1px semantic-blended borders (`color-mix`) over soft semantic tint fills.
- **Don't** load external fonts, remote stylesheets, or network icons at runtime, or rely on unbundled system fonts in primary app/extension views.
- **Don't** introduce full-pill (`9999px`) controls, off-scale radii (such as `5px`), or half-pixel body font sizes that break the desktop `--text-*` and `--radius-*` scales.
- **Don't** hide live segment progress, active connection counts, or aggregate speed solely behind modal dialogs—keep primary transfer health scannable directly in the timetable, rail telemetry card, and Live Track Monitor.
- **Don't** allow document-level scrolling in the desktop shell or unguarded animations that ignore `prefers-reduced-motion: reduce` and `forced-colors: active`.
