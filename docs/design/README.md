# MPEI Lite Win — design decisions

**Status:** accepted visual direction, 2026-12-08. These sketches describe the next Slint probe iteration, not the current implementation. All timetable, names and marks in the sketches are invented. The service probes remain independent; this record does not authorize integrating them or changing authentication.

## Global visual language

- Native, WebView-free Slint interface. Preserve the normal OS title bar and DPI behavior.
- Compact Win32-like information density, without the Win32 aesthetic: understated dark surfaces, thin separators, small corner radii, modest contrast between surfaces, readable Segoe UI typography.
- Start around 44 logical px for the navigation rail, 32 px icon buttons, 12–13 px base text, 16–18 px page titles, 8–10 px content padding, and 3–5 px radii. These are starting tokens, not fixed pixel requirements. Honor OS DPI and do not scale text down to fit a window.
- Use real vector icons, not Unicode approximations or emoji. Navigation rail: schedule, BARS, mail, with settings at the bottom. Active view gets a neutral surface highlight. Every unlabeled actionable icon needs a tooltip and accessible name.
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
- If the calculator glyph is retained, it is neutral monochrome (for information about the forecast), not a colored active-state button or a toggle. A compact forecast and target sit under the table; a neutral recommendation/reset action restores the suggested scenario.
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
- At reduced heights, scroll content rather than overflowing it or shrinking text. Support keyboard navigation and meaningful focus restoration.

## Not yet designed

Mail and settings screen visuals still need approval, including signed-out, loading and offline states. Adaptive mail behavior above is a global direction, not a final screen specification. The authentication/HTTP probes are separate from this visual design. The currently committed Slint schedule is the earlier prototype and does not yet match every decision here.

## Iteration workflow

Keep the Slint UI as an offline mock-data probe while the design is being settled. Sketch in chat, get feedback, update this record, then implement the agreed design in the probe. Use Slint live preview for small visual adjustments; no CI, GPUI migration, or backend integration required for a visual iteration. Later connect the tested Rust HTTP services without pushing university site UI or routing into the native frontend.
