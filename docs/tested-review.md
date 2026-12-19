# What should follow tested?

Review of [05d15dc](https://github.com/rteats/mpei-win/commit/05d15dca95b1526c210215c83a963cb6a6d3fe4e) · 19 December 2026  
Status — open questions. No implementation decisions approved.

The [root README](../README.md) still describes the UI as planned. The [Slint client](../slint-probe/README.md) already integrates schedule, BARS and mail. This review covers source and GitHub check history. Windows behavior and live services were not exercised.

## Decisions for round one

1. **Milestone.** Should the next build be suitable for daily use on one Windows machine? Recommend that before installer work or more features. A useful test is to start offline, consult a saved timetable, reconnect, check a mark and return to an unfinished email. If distribution comes first, define installation, upgrade and rollback expectations instead.
2. **Schedule freshness.** [schedule_live.rs](../slint-probe/src/schedule_live.rs) saves classes but keeps fetch times in memory. At 64 entries it evicts the earliest calendar week, even if recently viewed. Recommend persisting successful fetch times and evicting the least recently viewed week. After an offline restart, show the original timestamp or explicitly unknown age for legacy entries. A failed refresh must never advance it. Decide next whether to reserve space for favorites.
3. **Mail read status.** [accounts_live.rs](../slint-probe/src/accounts_live.rs) queues a read flag even on an online cache hit. The integration README gives conflicting descriptions. Recommend a short dwell after a body appears, cancelled on selection change. Keep item-only folders and offline opens excluded. Next decide timing and what happens after an explicit mark-unread action. This concerns mailbox state only.
4. **BARS planner.** [accounts_live.rs](../slint-probe/src/accounts_live.rs) defers a changed background snapshot while the inspector is open. Recommend signaling new data immediately and letting the user apply it. Next decide how to reconcile a new official mark with a local forecast. Test with an edited forecast and a new confirmed mark in the same discipline.
5. **Verification.** No reported statuses or push, PR or manual Actions runs were found for the reviewed SHA. Recommend Windows checks for both locked manifests on code changes, with a manual tray and reconnect smoke test. Decide next whether checks should block merging. Keep live accounts out of CI.

## Follow-up

Record answers here before turning approved work into GitHub issues. Update the two README descriptions when the intended behavior is settled.
