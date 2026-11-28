# Stow — UI/UX Specification

## 1. Direction

Minimal native desktop utility inspired by Motrix's restrained visual language, with the functionality of a batch library. The user asked for a clean iOS-inspired look: an inset grouped-list style built on the Apple system palette (grouped backgrounds, hairline separators, segmented controls, switch toggles, rounded selected sidebar items) while staying a compact desktop utility. Also review AB Download Manager and Free Download Manager for familiar interaction patterns if accessible. These are references only: do not clone branding, icons, layouts pixel-for-pixel, or import their code/assets without license review.

References:
- https://github.com/agalwood/Motrix
- https://www.freedownloadmanager.org/
- https://github.com/amir1376/ab-download-manager

Visual keywords: calm, compact, neutral, functional, understated, polished. Avoid generic SaaS dashboard aesthetics. No hero sections, big metrics tiles, gradients, glassmorphism, unnecessary badges, floating cards, giant headings, excessive rounded rectangles, marketing copy or illustrations. A desktop utility should feel fast and organized.

## 2. Layout and navigation

Use native window chrome initially; custom titlebars are optional only if all native window controls, drag regions and accessibility work. Target 1120 × 720 as a design reference, comfortable down to roughly 800 × 520 with scrolling. Do not hard-code a fixed viewport.

- Sidebar: about 176–208 px at normal widths, visually quiet, compact icon + text navigation. Top brand wordmark (plain `Stow` initially). Batches, Downloads, Completed; Settings bottom. Active item indicated by a rounded tint fill and blue icon, iPadOS style. Downloads shows a count badge for in-progress transfers; while any transfer runs, the sidebar footer shows aggregate download speed. Optional collapsed sidebar later.
- Main pane: flat background, modest header, contextual controls, content area with its own scrolling as needed. Consistent 24 px outer padding, 12–16 px content spacing. Rows compact but usable.
- No separate dashboard. Main entry is batch overview.

### Batch overview (schematic, not an exact layout)

```text
┌────────────────┬───────────────────────────────────────────────┐
│ Stow         │ Batches                      + New batch     │
│                │ [ Search batches                         ]   │
│ ▸ Batches      │                                               │
│   Downloads    │ □ Course materials        2 of 5 complete  ⋯  │
│   Completed    │ □ Software installers     0 of 3 complete  ⋯  │
│                │ □ Dataset collection      1 of 4 complete  ⋯  │
│                │                                               │
│   Settings     │                                               │
└────────────────┴───────────────────────────────────────────────┘
```

- Click a row or use keyboard activation to open its batch. No excessive per-batch decorations. Secondary row menu for rename/delete. Create action visible, including empty state.

### Batch detail (list mode)

```text
┌────────────────┬───────────────────────────────────────────────┐
│ Stow         │ ‹ Batches                                    │
│                │ Course materials ✎                 ⋯         │
│ ▸ Batches      │ 5 links · 2 completed                        │
│   Downloads    │                                               │
│   Completed    │ + Add link           [Search]    [List][Grid] │
│                │ □ Name                 Host      Size  State │
│                │ □ Archive 01           files…    1 GB    ✓  ⋯ │
│                │ □ Archive 02           drive…    —       ·  ↓ │
│                │ □ Archive 03           media…    —       ·  ↓ │
│                │                                               │
│   Settings     │ 1 selected       [Download selected] [All]   │
└────────────────┴───────────────────────────────────────────────┘
```

- List rows: checkbox, generic file icon, label (primary), host, known size or em dash with accessible “Unknown size”, state, single download icon/menu. At narrow widths, reduce columns and use secondary metadata lines rather than clipping.
- Item title rename via inline edit or menu; Enter commits, Escape cancels. No permanent inputs in normal display. Tooltip for truncated label and icon actions, not for hidden query tokens.
- Grid view uses adaptive 2–4 columns, restrained 1 px borders, same data/actions/selection, no thumbnails. No horizontal overflow.
- Selection action bar appears only when items selected; Download all remains available even without selection. Confirm bulk actions. Display count of eligible items. Preserve selection when changing views within the current batch, not across batches.
- Reordering via accessible menu; drag handle only if functional.

### Add link dialog

Compact modal or inline popover consistent across views. URL field autofocus, optional label, validation near fields. Primary `Add to batch`, secondary `Download now`; do not default to immediate transfer. Enter saves only; Escape dismisses. Use visually distinct wording. Offer a bulk-paste tab or expansion when implemented; bulk mode never auto-downloads. Keep dialog open when validation fails. On success, return focus to a logical element.

### Downloads and Completed

Downloads view is an iOS inset grouped list on the grouped-background canvas: rows carry a rounded file-type icon tile (tinted by extension category), filename, label/host/secondary metadata, a thin rounded progress bar, and a tabular-nums status line with bytes, live speed, and ETA. Toolbar: All/Active/Paused/Stopped segmented filter with counts, search, a speed-limit pill opening preset and custom KiB/s choices, Pause all/Resume all, open-folder and clear-stopped actions. Pausing a transfer the server cannot resume asks for confirmation first; the same warning applies to Pause all when affected. Never show decorative/fake progress; show indeterminate motion for unknown totals. Completed view shares the same row style with search, a Newest/Name/Size segmented sort, open/reveal actions, and history controls. Keep batch label distinct from filename. Empty states use small icon, short explanation, one meaningful action when useful.

## 3. Design tokens (starting proposal)

Use CSS variables, semantic roles and system fonts. No external font/CDN requirement. Adjust for readable contrast during implementation.

| Token | Light | Dark |
|---|---|---|
| canvas (systemGroupedBackground) | #F2F2F7 | #000000 |
| surface (secondarySystemGroupedBackground) | #FFFFFF | #1C1C1E |
| elevated / tertiary | #FFFFFF | #2C2C2E |
| sidebar | #F2F2F7 | #1C1C1E |
| separator hairline | rgba(60,60,67,.18) | rgba(84,84,88,.6) |
| label | #000000 | #FFFFFF |
| secondary label | rgba(60,60,67,.6) | rgba(235,235,245,.6) |
| fill | rgba(120,120,128,.12) | rgba(120,120,128,.24) |
| primary (systemBlue) | #007AFF | #0A84FF |
| success | #34C759 | #30D158 |
| warning | #FF9500 | #FF9F0A |
| danger | #FF3B30 | #FF453A |

- Typography: system UI (`-apple-system`, "Segoe UI Variable Text", "Segoe UI", system-ui stack), 13–14 px standard, 12 px secondary (not too faint), 26–28 px large page titles, uppercase 12 px grouped-section headers. Use weight 500–600 for titles, normal body. Tabular numbers for sizes/progress.
- Spacing base 4 px; radius 8 px controls, 12 px grouped containers, pills for search/speed-limit. Simple 16–20 px outline icons (Lucide or equivalent with license). Use shadow sparingly, only for overlay layers (popovers, dialogs). No gradients, glassmorphism, or heavy borders. Use real buttons with 32–36 px targets or larger where appropriate.
- Light, dark, system theme; persist preference. Maintain contrast for text/focus; do not encode state by color alone.
- Animation: subtle 100–160 ms transitions only where they aid feedback; respect reduced motion.

## 4. Interaction quality

- Loading, empty, error, interrupted, disabled and unknown states must be intentional and understandable. Show status near relevant action; avoid toast spam. Never hide failures behind optimistic success.
- Use semantic HTML, accessible labels for icon-only actions, visible focus, correct keyboard tab order, Escape for dialogs, focus restoration and announcements for meaningful async outcomes. Do not override standard copy/paste shortcuts.
- Confirm destructive actions with explicit scope (remove link vs delete batch vs cancel transfer). Never imply a history removal deletes a file.
- No network requests to generate thumbnails/favicons/metadata on save or view. No exposed signed URL tokens in visible default labels or screenshots/logs. Explicit copy/open still uses the original URL.
- Keep all controls operational at delivery; hide future features rather than rendering dead buttons.
- Validate main workflows in desktop app at target/narrow size and in both themes. Capture real screenshots if tooling supports it; document limitations instead of inventing screenshot results.
