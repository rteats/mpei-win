# MPEI Lite Win — design decisions

**Status:** accepted visual direction, 2026-12-08. These sketches describe the next Slint probe iteration, not the current implementation. All timetable, names and marks in the sketches are invented. The service probes remain independent; this record does not authorize integrating them or changing authentication.

## Global visual language

- Native, WebView-free Slint interface. Preserve the normal OS title bar and DPI behavior.
- Compact Win32-like information density, without the Win32 aesthetic: understated dark surfaces, thin separators, small corner radii, modest contrast between surfaces, readable Segoe UI typography.
- Start around 44 logical px for the navigation rail, 32 px icon buttons, 12–13 px base text, 16–18 px page titles, 8–10 px content padding, and 3–5 px radii. These are starting tokens, not fixed pixel requirements. Honor OS DPI and do not scale text down to fit a window.
- Use a single existing icon set: **Lucide 0.456.0**, with unmodified vendored SVGs and the upstream license. No generated icon paths, Unicode approximations or emoji. Navigation rail: schedule, BARS, mail, with settings at the bottom. Active view gets a neutral surface highlight. Every unlabeled actionable icon needs a tooltip and accessible name.
- Color communicates meaning (lesson type, actual grades, state), not decoration. Use muted accents. No blur, gradients, big hero headers, gratuitous cards or permanent explanatory legends.
- Shared components and semantic tokens across screens; use popovers and progressive disclosure for secondary actions. Use visible text where a label is essential to understanding.
- No fake or calculated data presented as official. Sample data stays clearly separate from live data.

Suggested palette: canvas `#141414`, table `#171717`, occupied cell `#222222`, selected `#303030`, separators `#292929`, primary text `#EEEEEE`, secondary text `#999999`. Lecture blue `#87A2C6`, practice amber `#CCA578`, lab green `#9FAE90`.

## Schedule (approved)

![Weekly matrix](schedule.svg)

- Six weekday columns (Mon–Sat), with common pair numbers and start/end times at the left. Thin gridlines, subtle filled lesson surfaces with small rounded corners. Today's column has a subtle neutral highlight and thin accent under its header.
- All six weekdays fit at a comfortable default window width. Long subjects wrap; avoid the premature single-line truncation observed in the initial probe. Small room label and **type icon** below the subject: book for lecture, pencil for practice, flask for lab. The icon can use its muted type color. **No colored side strip, repeated type label, or bottom legend.**
- Compact single toolbar: schedule title, current group/teacher/room selector, search and favorites icons; previous/next week, clickable date range (opens date picker), today icon (calendar with today's number), refresh. No separate large date header, redundant status captions or permanent search panel. Indicate refresh/errors only as needed; a failed refresh must not erase the existing view.
- Selecting a lesson opens an anchored compact detail popover with full subject, type, time, room and teacher where supplied, using small icons. On narrow windows, use a full content view if the popover cannot fit. Escape/back closes it; selection and scroll are retained.

![Lesson details](lesson-details.svg)

### Search and favorites (approved)

![Search and saved schedules](search-favorites.svg)

- One shared anchored picker, opened in the relevant state from the group selector, search or favorites button. Search input, result category filters (all/groups/teachers/rooms), compact rows with type icons and favorite stars; favorite state shows saved entries. Search as you type; show loading, empty and error states compactly when needed.
- Clicking a row switches the timetable and closes the picker. The star on a row adds/removes the favorite without navigating. Favorites remain available as quick switch targets. Keyboard arrows, Enter and Escape work predictably.
- No permanent space on the timetable is consumed by this picker.

## BARS (approved)

![Wide BARS with inline planner](bars-wide.svg)

- Compact discipline table with subject, assessment kind, actual grade chips, available current control score and official final mark. Read actual values and labels from BARS; do not invent percentages, progress bars, marks, or a final grade. Missing values use an unobtrusive dash.
- Select a discipline to open its details alongside the list at wider sizes; close to expand the list. Details include assessment type/teacher, current score, number of graded control activities, and a compact table of activities (name, week, weight, grade). Show any other official assessment information where available.
- Reports accessible through compact view selectors: disciplines, grades by week, attendance, and scheduled control activities. Expose official notes/profile through appropriate secondary controls; no unnecessary persistent panels.
- Weekly report is a true matrix: disciplines as rows, learning weeks as columns, source-supplied values and current-week indicator. Show the whole semester where space permits, otherwise horizontally scroll while retaining discipline names.

![Weekly grades](bars-weeks.svg)

### Inline automatic-grade planner (final correction)

The later decision **supersedes** the initial sketch's separate cyan `План` column and calculator mode toggle.

- Integrate the plan into the **existing grade column** of the control activities table. No separate plan column, no separate planner card, no calculator mode toggle.
- Actual grades use the normal muted grade chips and are immutable. For ungraded activities with sufficient planning data, seed the grade cell with the recommended estimated grade, styled in **neutral gray**, with a dropdown chevron. Let the student select 3, 4 or 5 directly in that cell. The chooser and a tooltip/accessible name distinguish a hypothetical grade from an official mark; do not use cyan or imply it is a server grade.
- Use a neutral monochrome **info** icon for forecast information, not a calculator glyph or a toggle. A compact forecast and target sit under the table; a neutral recommendation/reset action restores the suggested scenario.
- Reuse the Android planner semantics: use known BARS weights and actual grades; the usual target is 4.20. Never edit actual grades, invent missing weights, or send scenarios to BARS. Disable/unavailable states must be honest when inputs or the assessment type do not support forecasting. This is a local estimate, not a guarantee of course credit or an official mark.
- Preserve manually selected hypothetical grades when resizing or navigating, until explicitly reset or invalidated by new official data.

## Adaptive layout (approved global rule)

![Narrow BARS detail view](bars-narrow.svg)

Choose layouts by **available logical content size**, not a device label or proportional zoom. Breakpoints come from minimum usable pane sizes and should be tested at multiple window sizes, heights and Windows DPI settings.

| Area | Wide | Compact |
| --- | --- | --- |
| Schedule | Full weekly matrix | Scroll matrix as needed; pin time column and retain readable cells |
| Lesson details | Anchored popover | Clamp to available space or use full content view |
| BARS | Disciplines and details side by side | Details replace the discipline list in the content area, with Back; return to prior selection/scroll |
| BARS reports | Full semester table as space allows | Horizontal scrolling with pinned subject column |
| Mail | Folder, message list and reader when space allows | Progressive list/reader navigation |
| Toolbars | Visible controls | Low-priority controls move into overflow; retain primary actions |

- Reuse the **same content component and state** in each layout, not separate implementations of the same view. Preserve navigation, selection, list scroll, selected week, entered search queries, and grade simulations while resizing. Do not lose data or trigger a new fetch just because a breakpoint is crossed.
- At reduced heights, scroll content rather than overflowing it or shrinking text. The date chooser uses a compact Monday-first, Russian-language calendar, with a scrollable day grid, fixed controls, and direct date entry. App-owned modal overlays dim and block the navigation rail as well as the content; clicking outside or pressing Escape dismisses the modal. Narrow full-content inspectors are navigation views, not modals. Support keyboard navigation and meaningful focus restoration.

## Mail (approved)

![Wide mail layout](mail-wide.svg)

- Compact three-pane desktop layout: folders, message list, reader. Each region scrolls independently; avoid oversized sender avatars and cards. Folder names/counts come from the server when available. Collapse secondary folders when space is limited.
- Single compact toolbar with compose (clearly labeled), search, account and refresh actions. Use real vector icons with accessible names and tooltips.
- Message rows show correspondent, subject, short preview, date/time and attachment indication. Unread messages get a subtle blue dot and stronger typography; the selected row has a neutral highlight.
- Reader shows the full subject, correspondent/address, sent time, body and attachments. Use small attachment rows with filename, size and download/open actions. Expand conversation messages inline. Keep rendering native; safely handle links and avoid automatic remote content.
- Compose occupies the reader area on wide windows and the whole content area on narrow windows; ordinary recipient, subject and message fields, optional Cc/Bcc, attachments, clearly labeled Send action. Retain the local draft when navigating/resizing.
- Medium window: folders collapse into a dropdown, leaving list + reader. Narrow window: selected message replaces the list, with Back restoring the list, focus and scroll. Preserve selected folder, message, search and draft. Folder menus are transient: dismiss on outside click, opening a message or compose, page navigation, or pane breakpoint changes; never let a menu follow the reader.
- The mockup is a visual target, not a claim that the Rust HTTP probe supports all actions. Only auth, folder and inbox retrieval are proven; verify message details, attachments, send/reply/forward and other mutations independently before exposing functional controls. When search is cache-only, label its scope honestly.

![Narrow mail navigation](mail-narrow.svg)

## Settings (approved)

![Settings layout](settings.svg)

- One compact scrolling page, grouped with subtle separators rather than boxed cards. Interface theme selector: system/light/dark.
- Account rows for BARS and university mail expose actual connection status and connect/sign-in/sign-out actions. Never display credentials. Signing out should clearly explain session/cache consequences.
- Notifications: new-mail toggle and configurable polling interval, subject to desktop implementation and session availability. Use the OS notification system, not a UI overlay.
- Updates, diagnostics, and About are secondary rows opening detail views only on request. No automatic claims about updates; diagnostics must exclude credentials, session material and private mail content.
- At narrow widths, labels and controls stack instead of squeezing or reducing type size. Reuse shared row, button, toggle and menu components.

## Pending details

The four primary screen directions and adaptive behavior are approved. Individual signed-out, loading, offline, error and empty-state visuals, compose field details and exact breakpoint values remain to be refined during mock-data implementation. The authentication/HTTP probes remain separate. The committed probe implements these directions with mock data; continue visual verification at varied logical window sizes.

## Iteration workflow

Keep the Slint UI as an offline mock-data probe while the design is being settled. Sketch in chat, get feedback, update this record, then implement the agreed design in the probe. Use Slint live preview for small visual adjustments; Windows CI checks normal and live-preview Rust/Slint compilation; no GPUI migration or backend integration is required for visual iterations. Later connect the tested Rust HTTP services without pushing university site UI or routing into the native frontend.

## Planned — design consistency pass before release

The approved sketches remain the target, but incremental functional work has introduced inconsistent controls. Before promoting the probe to the release branch, conduct a dedicated offline-demo audit across Schedule, BARS, Mail and Settings in light/dark/system themes, narrow/wide and short windows, and multiple DPI settings.

- Define a single shared button family (primary, neutral secondary, quiet icon, selected/toggle, destructive), with consistent height, padding, radius, icon size, focus, hover, pressed and disabled states. Remove accidental mixing of native/default widget styling and custom buttons; keep native behavior and accessibility.
- Audit typography, spacing, table density, toolbar alignment, popovers, input fields, grade chips, attachment rows and empty/loading/error states. Ensure list cells clip overflow and previews remain single-line. Keep semantic colors and existing Lucide icons.
- Sketch any changed visual decisions in chat before applying them globally; no new design language or cosmetic overhaul during unrelated mail/backend work. Record the final component tokens and verify with runtime screenshots as well as CI.

Mail refinement: the wide folder pane can collapse to an icon-only rail without losing its expanded width preference. Move actions use a transient picker anchored to the initiating toolbar button, rather than a form inside the message body. Local compose controls remain interactive during read requests.

Mail interaction refinement: immediate selected-row feedback and an independent loading state in the reader, with asynchronous read-state updates after showing a message. The folder rail snaps to 44px when dragged below 76px and expands when dragged beyond 100px; keep the divider available in both states. The three-pane layout stays stable during the gesture.
