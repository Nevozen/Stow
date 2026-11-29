# Stow — UI/UX Specification

## 1. Direction

Minimal native desktop utility inspired by Motrix's restrained visual language, with the functionality of a batch library. The user explicitly asked to move away from the earlier iOS look toward a bento-dashboard language drawn from two references: a light HR dashboard (soft gray canvas, white cards with ~22 px radii and very soft layered shadows, a thin left icon rail, pill toolbar buttons, colored status chips) and a dark finance dashboard (near-black canvas, subtly bordered dark cards, an orange accent, huge light-weight metrics, hand-rolled charts and a semicircle gauge). iOS remains a flavor — grouped rows, hairlines, generous spacing — inside a Windows desktop app. Dashboard-style metric cards are intended on Downloads and Completed only, because the user asked for them; other surfaces stay quiet. Also review AB Download Manager and Free Download Manager for familiar interaction patterns if accessible. These are references only: do not clone branding, icons, layouts pixel-for-pixel, or import their code/assets without license review.

References:
- https://github.com/agalwood/Motrix
- https://www.freedownloadmanager.org/
- https://github.com/amir1376/ab-download-manager

Visual keywords: calm, compact, neutral, functional, polished, soft. Bento cards on a quiet canvas, one warm accent, pill controls, colored status chips, real charts drawn from real samples. No hero sections, gradients, glassmorphism, marketing copy or illustrations. A desktop utility should feel fast and organized.

## 2. Layout and navigation

Use native window chrome initially; custom titlebars are optional only if all native window controls, drag regions and accessibility work. Target 1120 × 720 as a design reference, comfortable down to roughly 800 × 520 with scrolling. Do not hard-code a fixed viewport.

- Icon rail: about 76 px, fixed at the left edge. A rounded-square brand tile (orange, "S" mark) on top, circular icon buttons for Batches, Downloads, Completed, and Settings pinned at the bottom. Active item is a filled accent circle with a white icon; inactive icons are muted. Downloads shows a small count badge for in-progress transfers. Icon-only buttons keep accessible names and title tooltips.
- Main pane: padded canvas with content grouped into bento cards (large radius, soft shadow in light, subtle border in dark). Large quiet page title (~28 px, weight 500) with a muted summary line; contextual actions sit on the header's right as white/dark pills. Consistent outer padding, generous card spacing. Rows are rounded inner panels inside their card.
- No separate dashboard. Main entry is batch overview.

### Batch overview (schematic, not an exact layout)

```text
┌────┬──────────────────────────────────────────────────────────┐
│ ⌂S │ Batches                                  + New batch     │
│    │ [ Search batches                                     ]   │
│ ◈  │                                                          │
│ ↓  │ □ Course materials              2 of 5 complete       ⋯  │
│ ▣  │ □ Software installers           0 of 3 complete       ⋯  │
│    │ □ Dataset collection            1 of 4 complete       ⋯  │
│    │                                                          │
│ ⚙  │                                                          │
└────┴──────────────────────────────────────────────────────────┘
```

- Click a row or use keyboard activation to open its batch. No excessive per-batch decorations. Secondary row menu for rename/delete. Create action visible, including empty state.
- The overview toggles between the list above and a responsive card grid (2–4 columns, persisted setting). A card carries a 16:10 cover — the batch's user-picked thumbnail or a tinted placeholder panel (deterministic accent per batch) with the batch initial and a folder mark — then the name (the card's open button), "n links · m completed", a thin completion bar, the updated date, and a floating ⋯ menu. Right-click on a row or card opens the same actions (Open, Rename batch, Set/Remove thumbnail, Delete batch).

### Batch detail (list mode)

```text
┌────┬──────────────────────────────────────────────────────────┐
│ ⌂S │ ‹ Batches                                                │
│    │ Course materials ✎                                  ⋯    │
│ ◈  │ 5 links · 2 completed                                    │
│ ↓  │                                                          │
│ ▣  │ + Add link          [Search]             [List] [Grid]   │
│    │ □ Name                 Host      Size  State             │
│    │ □ Archive 01           files…    1 GB    ✓  ⋯            │
│    │ □ Archive 02           drive…    —       ·  ↓            │
│ ⚙  │ □ Archive 03           media…    —       ·  ↓            │
│    │ 1 selected       [Download selected] [All]               │
└────┴──────────────────────────────────────────────────────────┘
```

- List rows: checkbox, generic file icon, label (primary), host, known size or em dash with accessible “Unknown size”, state, single download icon/menu. At narrow widths, reduce columns and use secondary metadata lines rather than clipping.
- Item title rename via inline edit or menu; Enter commits, Escape cancels. No permanent inputs in normal display. Tooltip for truncated label and icon actions, not for hidden query tokens.
- Grid view uses adaptive 2–4 columns, restrained 1 px borders, same data/actions/selection, no thumbnails. No horizontal overflow.
- Selection action bar appears only when items selected; Download all remains available even without selection. Confirm bulk actions. Display count of eligible items. Preserve selection when changing views within the current batch, not across batches.
- Reordering via accessible menu; drag handle only if functional.

### Add link dialog

Compact modal or inline popover consistent across views. URL field autofocus, optional label, validation near fields. Primary `Add to batch`, secondary `Download now`; do not default to immediate transfer. Enter saves only; Escape dismisses. Use visually distinct wording. Offer a bulk-paste tab or expansion when implemented; bulk mode never auto-downloads. Keep dialog open when validation fails. On success, return focus to a logical element.

### Downloads and Completed

Downloads view is a bento layout. A top row of three cards (collapses to one or two columns under ~980 px): a Speed card with a large light-weight aggregate number and a live 60 s area chart sampled from real job polling (flat line and "Idle" when nothing runs); a Speed-limit card with a semicircle multi-color gauge plus the preset/custom KiB/s control; and a Queue card with colored-dot counts and the Pause all/Resume all pills. The main Transfers card carries the header, an All/Active/Paused/Stopped pill filter with muted counts, a search pill, a sort select (Date added/Name/Size/Progress/Speed/Priority) with an asc/desc toggle persisted to local storage, and round open-folder/clear-stopped icon buttons. Rows are rounded inner panels: tinted file-type tile, filename, label/host/secondary metadata, a colored status chip with dot ("Downloading", "Paused", …) plus a small orange-red "↑ High" or gray "↓ Low" chip only when priority is not normal — chips sit in their own column, vertically centered before the row actions — a rounded progress bar tinted by status, and a tabular-nums line with bytes, live speed, and ETA. Pausing a transfer the server cannot resume asks for confirmation first; the same warning applies to Pause all when affected. Never show decorative/fake progress or fake chart data; show indeterminate motion for unknown totals. Completed view opens with small stat cards (files, total size, missing) with the same large light numbers, then a list card with Newest/Name/Size pill sort, search, open/reveal actions, and history controls in the same row style. Keep batch label distinct from filename. Empty states live inside their card with a small icon, short explanation, and one meaningful action when useful.

The speed-limit gauge maps the limit onto a log scale (16 KiB/s ≈ 4 %, 100 MiB/s = 100 %): Unlimited is a fully filled, far-right needle state, not an empty one. Fill, needle, and the center value tween over ~700 ms with a soft-overshoot ease whenever the limit changes (and sweep in on mount); a thin inner arc tracks the live aggregate speed on the same scale with a faster ~400 ms transition. Reduced-motion preference skips the tweens. Segments meet with flat joins and only the two outer ends (and the fill's leading edge) are rounded, so no cap circles appear inside the arc.

Rows everywhere share one FDM-style context menu: right-click, Shift+F10/Menu key on a focused row, or the row's ⋯ button. It renders as a floating panel at the cursor (clamped to the viewport), supports arrow/Home/End/Escape/Tab, and returns focus to the row. Priority is a checked radio group inside the transfer menu. The WebView's native context menu is suppressed except inside text fields. Completed rows open their file on double-click or Enter — directly for normal files, through the trust confirm for program-type files; a missing file shows a notice instead.

## 3. Design tokens (starting proposal)

Use CSS variables, semantic roles and system fonts. No external font/CDN requirement. Adjust for readable contrast during implementation.

| Token | Light | Dark |
|---|---|---|
| canvas | #EEF0F3 | #0A0A0B |
| card | #FFFFFF | #141416 |
| inner panel | #F6F7F9 | #1C1C1F |
| hairline | rgba(17,19,24,.07) | rgba(255,255,255,.07) |
| text | #111318 | #F5F5F7 |
| secondary text | #6B7280 | #9A9AA3 |
| accent (orange) | #F2541B | #FF6A2B |
| on-accent | #FFFFFF | #FFFFFF |
| card shadow | 0 1px 2px rgba(16,24,40,.04), 0 10px 30px rgba(16,24,40,.06) | none (bordered instead) |

- Status colors (consistent across chips, dots, progress, gauge): downloading = orange accent, queued = gray, paused = amber #F5B700, completed = green #22C55E, failed/interrupted = red, requires_browser/browser = purple #8B5CF6.
- Typography: `"Segoe UI Variable Display", "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif`, 13–14 px standard, 12 px secondary, ~28 px page titles at weight 500, huge light-weight metrics (~34–56 px, weight 300) for card numbers. Tabular numbers for sizes/progress.
- Spacing base 4 px; radius 22 px cards, 16 px inner panels/rows, 999 px pills, 12 px controls. Simple 16–20 px outline icons (Lucide or equivalent with license). Soft layered shadow in light theme; 1 px subtle borders instead of heavy shadow in dark. Dialogs/popovers 20 px radius. Use real buttons with 32–36 px targets or larger where appropriate.
- Light, dark, system theme; persist preference. Maintain contrast for text/focus; do not encode state by color alone.
- Animation: subtle 100–160 ms transitions only where they aid feedback; respect reduced motion.

## 4. Interaction quality

- Loading, empty, error, interrupted, disabled and unknown states must be intentional and understandable. Show status near relevant action; avoid toast spam. Never hide failures behind optimistic success.
- Use semantic HTML, accessible labels for icon-only actions, visible focus, correct keyboard tab order, Escape for dialogs, focus restoration and announcements for meaningful async outcomes. Do not override standard copy/paste shortcuts.
- Confirm destructive actions with explicit scope (remove link vs delete batch vs cancel transfer). Never imply a history removal deletes a file.
- No network requests to generate thumbnails/favicons/metadata on save or view. No exposed signed URL tokens in visible default labels or screenshots/logs. Explicit copy/open still uses the original URL.
- Keep all controls operational at delivery; hide future features rather than rendering dead buttons.
- Validate main workflows in desktop app at target/narrow size and in both themes. Capture real screenshots if tooling supports it; document limitations instead of inventing screenshot results.
