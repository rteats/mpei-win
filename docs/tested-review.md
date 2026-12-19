# What should follow tested?

Review of [05d15dc](https://github.com/rteats/mpei-win/commit/05d15dca95b1526c210215c83a963cb6a6d3fe4e) · 19 December 2026  
Status — Q1–Q8 accepted. Further recommendations are defaults unless overridden. These decisions describe intended behavior.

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

## Round three defaults

- **Q9 · Schedule.** Offer an explicit offline pin for a favorite’s current and following weeks. Keep ordinary favorites as shortcuts. Retain the previous saved week until a replacement succeeds. Show the last successful sync if offline at rollover.
- **Q10 · Mail.** Keep successful sync silent. Show one pending count when offline or retries are delayed, with details and retry on demand. Surface sign-in requirements once per mailbox. Avoid per-message failure popups.
- **Q11 · BARS.** Allow clearing a single prediction or resetting the current discipline with undo. Never alter official marks or plans for other disciplines.
- **Q12 · Priority.** Start with mail convergence, then planner persistence and live merging, then offline schedule improvements. Verify each behavior manually during preview.
