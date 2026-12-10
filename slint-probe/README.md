# MPEI Lite — Slint integration probe

The agreed compact Slint UI now connects to real services over HTTPS. This is
still an experimental branch, not the released app. No WebView or GPUI.

## Windows

From the repository root:

```powershell
cargo run --manifest-path slint-probe/Cargo.toml
```

- **Schedule:** search a group, teacher or room (the same `ts.mpei.ru/api`
  endpoints as Android), select it, star favorites, change weeks, refresh.
  The selected target and favorites persist in `%LOCALAPPDATA%\MPEI Lite\schedule.json`.
  Up to 64 previously visited weeks and recent search results persist on disk.
  Same-slot lessons use one card with a +N badge and navigation through all lessons.
  Sunday lessons are retained.
- **BARS:** restores the DPAPI session made by the Rust probe if present, or
  use Connect to log in. MAX requires an explicit request and accepts the code
  as delivered, with no fixed length. See disciplines, control activities,
  server weekly marks and attendance. Week columns are hidden when the server
  provides no valid week numbers; detailed activity deadlines identify pending KM numbers, shown as muted text, and actual marks retain individual color chips.
  Discipline columns and the inspector divider can be resized. Local grade prediction is offered only
  for verified numeric marks and complete whole-percent weights totaling 100.
- **Mail:** restores the existing Rust probe mailbox session, or use Connect
  with university mail credentials. Read folder pages, real conversation
  metadata and selectable/copyable text bodies with localized thread timestamps.
  The folder and message-list dividers are draggable. Load more messages,
  search the loaded list locally or submit a folder search that scans up to 20 server pages (30-second soft time budget). The scan matches sender, subject and preview, not full message bodies; partial results are labeled. It does not replace the ordinary folder cache. The inbox counter uses the folder unread count, not the loaded page.
  Rendering HTML to plain text does not load external content. Reading does
  not modify unread state. Attachment downloads use GetAttachment and a native Save dialog (existing files are not overwritten). Download locations are remembered by attachment ID in encrypted mailbox-scoped storage; supported local document/media files can be opened explicitly even offline, and disconnect forgets locations without deleting files. Bodies have edge whitespace and redundant blank lines removed; HTML conversion retains paragraph breaks. Compose and forward support local files and existing incoming attachments. Sending with files uses the Android SaveOnly/CreateAttachment/UpdateItem flow, carrying the latest change key. Limits: 8 files, 10 MiB each, 18 MiB total. Files are read before any server draft is created. Explicit conversation read/unread uses ApplyConversationAction. Writes are never automatically retried; partial failures can leave a server draft. Forwarding is a new message with quoted text and copied attachments, not an Exchange-native thread operation. Indexed Exchange search and notifications remain unimplemented; live Exchange validation is still required. The single local draft per mailbox is DPAPI-encrypted, autosaved once per second and flushed on normal close. Only file references are saved, not attachment bytes. Confirmed send or explicit discard removes the draft. Disconnect removes the local draft; an interrupted or ambiguous send requires checking server folders before another attempt.
- **Settings:** real local connection/disconnection (disconnect removes the
  DPAPI session and private cache (the shared password is forgotten separately), not a server logout).
  Password storage is opt-in in the login dialog. One DPAPI-protected university password is shared by BARS and mail, with separate login names; Settings can forget it independently of the sessions. Refresh after expiry can use a saved
  password; MAX still requires explicit confirmation. MAX codes are never
  persisted. Saved cookies use the Rust HTTP probe paths.

All network operations run outside the GUI event loop. Mail verifies its identity at startup and before mutations; normal reads use the existing protected cookies directly and check identity on ambiguous authentication errors and can reconnect using the saved mail login and shared DPAPI password, once per expiry (at most once per minute). Failed automatic sign-in stops until explicit sign-in. Read operations may be replayed once; mailbox writes are never replayed. Inbox polling runs while the app is open, default every two minutes (1/2/5/15 minutes in Settings), preserving the reader and draft and backing off on network errors. Windows notifications and tray operation remain pending. Theme mode, polling interval, active page, resized BARS/Mail pane widths and normal window dimensions persist in local preferences.json. Demo/live-preview sessions do not read or modify those preferences. Failed requests report an error rather than showing demo records.
The last successful BARS snapshot, cached mail folders/pages (up to 12 folders
and 200 messages per folder) and up to 40 opened message bodies are kept in
current-user Windows DPAPI-encrypted files in `%LOCALAPPDATA%\MPEI Lite\private`.
Offline or expired sessions retain cached data, with a cache indicator. This
is a bounded read cache, not a full offline mailbox or attachment archive.
Private data and saved passwords are never written as plaintext. Schedule
search, weeks and favorites are public data stored as JSON.

## Offline design mode

```powershell
cargo run --manifest-path slint-probe/Cargo.toml -- --demo
cargo run --manifest-path slint-probe/Cargo.toml --features live-preview
```

Live preview always uses the offline demo, allowing UI changes without touching
real accounts. Normal builds ignore stale live-preview environment flags.
Slint 1.19.1 with Winit, FemtoVG and software renderers. For graphics
troubleshooting try `$env:SLINT_BACKEND = "winit-software"`.

## Checks

```powershell
cargo test --manifest-path slint-probe/Cargo.toml
cargo test --manifest-path rust-probe/Cargo.toml
```

CI checks both normal and live-preview builds and offline unit tests. It never
uses a student account or connects to MPEI. The live services require a runtime
check on the user's Windows machine.

Design decisions: [docs/design](../docs/design/README.md). Icons are vendored
[Lucide 0.456.0](https://github.com/lucide-icons/lucide/tree/0.456.0/icons)
with [license and attribution](ui/icons/LICENSE).

The Slint pages stay separate from the Rust service adapters. The shared
HTTP/DPAPI implementation is in `rust-probe/src`, used by the original CLI
and the Slint app via a library dependency.

Planned before release: [shared design language consistency audit](../docs/design/README.md#planned--design-consistency-pass-before-release) across all screens, themes and sizes.

Mailbox management: the reader's folder action chooses a discovered destination,
including Archive and Deleted Items. An explicit confirmation performs a one-time
move (individual items use MoveItem; conversations use ApplyConversationAction
with the current folder and a server-supplied timestamp). No permanent deletion,
future-message rule, or automatic write retries. Confirmed moves invalidate the
affected folder caches and refresh the source. The OWA JSON mapping is based on
the documented Exchange conversation/move operations, not a captured Android
request; live validation is pending.

Mail folders can collapse to a 44px icon rail; the preference persists. The move picker is anchored to the reader toolbar and uses a scrollable folder list with explicit confirmation. Compose is a local action and remains available during mail reads, even when reauthentication is needed; sending still waits for the current network operation.

Reader selection is immediate even during another read request; the newest pending detail load wins and obsolete responses cannot replace the selected body. Cached bodies display first. Successfully displayed unread conversations queue a confirmed read-state mutation without replay, with details prioritized over queued marks. Individual item folders still lack a verified item-specific read-state protocol. The folder divider stays draggable in icon-only mode; collapsing at 76px snaps to 44px and expanding past 100px restores labels. No separate collapse button.

Mail transport diagnostics are emitted to stderr at request start, response headers, body completion and transport failures, with operation names/timings only (no URLs, IDs, headers, credentials or message contents). Detail requests have a 12-second deadline; failures preserve cached content and show a local retry affordance, without replaying writes. The reader lists validated HTTP(S) links from HTML anchors and plain text; opening is explicit, in the Windows browser, with no external content fetched by the application. Older cached messages recover plain-text links immediately; HTML anchor targets are populated on successful refresh.

Windows notification area: live mode adds a native tray icon with Open, Mail, and Exit actions. New unread deliveries in successful first-page inbox refreshes produce a count-only Windows shell notification; the first successful snapshot is the baseline, and repeated polling or account switches do not notify old mail. A settings action can test notifications. Optional close-to-tray is persisted and defaults off; polling remains active while hidden. Demo mode never creates the native tray. A temporary system icon is used until the application icon is finalized. Windows may suppress notifications according to system settings. Auto-start is deferred until the installed executable has a stable path; grade notifications share the same shell infrastructure.

BARS polling: while live and authenticated, fetch grades every 15 minutes by default (manual only, 5/15/30/60 minutes in Settings). Failed background requests back off up to one hour and expired sessions stop polling until manual authentication; no automatic MAX requests. Notifications compare confirmed numeric KM/final marks on known rows within the same student and semester; first live snapshot and newly discovered rows establish the baseline, and changed dates alone do not trigger alerts. Count-only grade notifications open BARS; the tray also has a BARS action. Background data is applied when the discipline inspector is closed to avoid resetting its local planner. Settings persist; no notifications are sent from cached data, and changes while the app was fully closed are not counted on the next startup.
