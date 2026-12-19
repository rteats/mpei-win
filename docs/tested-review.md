# What should follow tested?

Review of [05d15dc](https://github.com/rteats/mpei-win/commit/05d15dca95b1526c210215c83a963cb6a6d3fe4e) · 19 December 2026  
Status — Q3–Q5 settled for the preview. Q1 and Q2 remain open. This record describes intended behavior, not shipped changes.

The [root README](../README.md) still describes the UI as planned. The [Slint client](../slint-probe/README.md) already integrates schedule, BARS and mail. This review covers source and GitHub check history. Windows behavior and live services were not exercised.

## Round one decisions

- **Q3 · Immediate mail read state.** Opening an unread conversation should immediately update the local state, styling and unread count. No dwell or wait for server confirmation. Keep the change pending after failure until the server accepts it or a refresh confirms the desired state. Stale refreshes must not reverse the local change. In [accounts_live.rs](../slint-probe/src/accounts_live.rs), Completed::ReadState currently removes the queued mark even on error and updates the list on success. The integration README also gives conflicting descriptions.
- **Q4 · Live grades during planning.** Apply fresh official marks immediately in the open inspector without a prompt. Replace only the corresponding planned marks, preserve all remaining predictions and recalculate totals. Example — with KM1 planned 4 and KM2 planned 5, an official 3 for KM1 leaves KM2 planned 5. [accounts_live.rs](../slint-probe/src/accounts_live.rs) currently defers snapshots. [bars_live.rs](../slint-probe/src/bars_live.rs) builds a plan in activity order, so test reordered rows too.
- **Q5 · Defer mandatory CI.** Rapid development preview allows breaking changes. No new required checks for now. No reported statuses or push, PR or manual Actions runs were found for the reviewed SHA.

## Still open

1. **Milestone.** Should the next build be suitable for daily use on one Windows machine? Recommend that before installer work or more features. A useful test is to start offline, consult a saved timetable, reconnect, check a mark and return to an unfinished email. If distribution comes first, define installation, upgrade and rollback expectations instead.

2. **Schedule freshness.** [schedule_live.rs](../slint-probe/src/schedule_live.rs) saves classes but keeps fetch times in memory. At 64 entries it evicts the earliest calendar week, even if recently viewed. Recommend persisting successful fetch times and evicting the least recently viewed week. After an offline restart, show the original timestamp or explicitly unknown age for legacy entries. A failed refresh must never advance it. Decide next whether to reserve space for favorites.

## Round two proposals awaiting answers

- **Q6 · Offline and restart.** Persist pending read changes per mailbox, including offline opens. Retry with backoff and pause for reauthentication when necessary.
- **Q7 · Conflicting actions.** Let the latest explicit local choice win. A late read response must not undo a subsequent manual mark-unread.
- **Q8 · Planner lifetime.** Restore remaining predictions across restarts per student, semester and discipline. Only transfer values to unambiguously matched activities.
