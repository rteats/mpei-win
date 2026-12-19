# What should follow tested?

Review of [05d15dc](https://github.com/rteats/mpei-win/commit/05d15dca95b1526c210215c83a963cb6a6d3fe4e) · 19 December 2026  
Status — Q1–Q12 settled. Further recommendations are defaults unless overridden. These decisions describe intended behavior.

The [root README](../README.md) still describes the UI as planned. The [Slint client](../slint-probe/README.md) already integrates schedule, BARS and mail. This review covers source and GitHub check history. Windows behavior and live services were not exercised.

## Explicit decisions

- **Q3 · Immediate mail read state.** Opening an unread conversation should immediately update the local state, styling and unread count. No dwell or wait for server confirmation. Keep the change pending after failure until the server accepts it or a refresh confirms the desired state. Stale refreshes must not reverse the local change. In [accounts_live.rs](../slint-probe/src/accounts_live.rs), Completed::ReadState currently removes the queued mark even on error and updates the list on success. The integration README also gives conflicting descriptions.
- **Q4 · Live grades during planning.** Apply fresh official marks immediately in the open inspector without a prompt. Replace only the corresponding planned marks, preserve all remaining predictions and recalculate totals. Example — with KM1 planned 4 and KM2 planned 5, an official 3 for KM1 leaves KM2 planned 5. [accounts_live.rs](../slint-probe/src/accounts_live.rs) currently defers snapshots. [bars_live.rs](../slint-probe/src/bars_live.rs) builds a plan in activity order, so test reordered rows too.
- **Q5 · Defer mandatory CI.** Rapid development preview allows breaking changes. No new required checks for now. No reported statuses or push, PR or manual Actions runs were found for the reviewed SHA.

## Accepted recommendations

- **Q1 · Milestone.** Prioritize daily use on one Windows machine during rapid preview development. Defer installer and distribution work. Test by starting offline, consulting a saved timetable, reconnecting, checking a mark and returning to an unfinished email.
- **Q2 · Schedule freshness.** [schedule_live.rs](../slint-probe/src/schedule_live.rs) keeps fetch times in memory and evicts the earliest calendar week at 64 entries. Persist successful fetch times and evict the least recently viewed week instead. Show stale status and the original timestamp after an offline restart. Label unknown age for legacy entries. Failed refreshes must never advance timestamps.
- **Q6 · Offline and restart.** Persist pending read changes per mailbox, including offline opens. Retry with backoff and pause for reauthentication when necessary. Only resume for the same mailbox. This retry policy applies to read flags only.
- **Q7 · Conflicting actions.** The latest local choice wins. A late read response must not undo a subsequent manual mark-unread or change the counter twice. Reconcile against the latest desired value until confirmed.
- **Q8 · Planner lifetime.** Restore remaining predictions across restarts and navigation per student, semester, discipline and KM. Only transfer values to unambiguously matched activities. Retire a prediction when the official mark arrives.

## Round three decisions

- **Q9 · Favorites.** Keep favorites as shortcuts. No offline pinning, automatic downloads or reserved cache space. Visited weeks follow the same freshness and eviction rules as other schedules (Q2).
- **Q10 · Mail.** Keep successful sync silent. Show one pending count when offline or retries are delayed, with details and retry on demand. Surface sign-in requirements once per mailbox. Avoid per-message failure popups.
- **Q11 · BARS.** Allow clearing a single prediction or resetting the current discipline with undo. Never alter official marks or plans for other disciplines.
- **Q12 · Priority.** Start with mail convergence, then planner persistence and live merging, then offline schedule improvements. Verify each behavior manually during preview.

## Visual direction · first design pass

Source review, not a rendered Windows comparison. Keep the [existing design constraints](design/README.md), native title bar, Segoe UI, Lucide icons, light and dark themes. Decisions Q13–Q16: redesign the full interface, use a configurable muted periwinkle accent, offer a native or integrated title bar in Settings, and compare three [Schedule mockups](design/Schedule.html) before changing Slint. Native is the initial default. Download the HTML and open locally. A emphasizes the matrix, B groups lesson types by color, C prioritizes today. The preview simulates window controls and uses illustrative icons and sample data.

Preserve the information density at the 930 × 490 default. Start with Schedule and judge the result before rolling out shared changes.

### What should stand out in the timetable?

The first glance should answer “where do I go next?” In [LessonCell](../slint-probe/ui/schedule.slint) the subject currently uses regular 12 px text and the full today column uses the hover surface. Try the following with the same week and window size.

- Emphasize today's date in the header. Keep the column tint faint. Mark the current time in the time gutter only when viewing this week.
- Use semibold subject text over two lines. Keep the room on a consistent bottom baseline beside the existing lesson-type icon. Reserve space for +N only on collisions. Preserve empty cells and Sunday support.
- Reduce grid contrast. Compare a gap-only treatment for occupied cells against the current inset cards. Keep enough grid structure to follow empty slots across days.
- Keep the selected lesson unmistakable as the pointer crosses other cells. Use a neutral hover fill, persistent selection edge and independent keyboard focus outline.

### How should shared controls behave?

Define separate hover, selection, focus and today roles in [Theme](../slint-probe/ui/theme.slint). Today and hover currently share a color in Schedule. Hover and selection share a fill in Schedule and BARS. Use a 4 px spacing scale, consistent optical icon centers and aligned toolbar baselines. Reserve grade and lesson colors for their existing meanings. Test combined states in both themes.

### What should change in BARS?

Try a continuous table in [DisciplineList](../slint-probe/ui/bars.slint) instead of a rounded background for each 43 px row. Keep the 45 px pitch, resizable columns and fixed numeric alignment. Preserve official grade colors and gray forecasts. Give planned values a distinct outline and accessible label so color alone never distinguishes them. Keep the selected row visible while editing the inspector.

### What should change in Mail?

[MessageRow](../slint-probe/ui/mail.slint) currently gives sender and subject matching size and weight. Try a stronger subject, quieter sender and timestamp, and a muted single-line preview. Keep the unread dot and give unread subjects more weight. Reclaim trailing subject space when there is no attachment. Keep the 66 px pitch for the first comparison. Measure how many long Russian subjects become readable.

### Comparison before rollout

Capture identical demo data before and after at 930 × 490 and 430 × 350 logical px, with a large-window pass, both themes and Windows scaling at 100% and 150%. Include long Cyrillic names, overlapping classes, a selected row with hover elsewhere, mixed real and planned grades, and messages with and without attachments. Reject a change if it hides previously visible slots, clips rooms, loses keyboard focus visibility or makes unread and selected states ambiguous. Compare time to find the next room, identify the official mark and locate an unread attachment.
