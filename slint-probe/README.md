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
  Weeks are cached in memory; no invented timetable is shown in live mode.
  Multiple lessons in the same slot and Sunday lessons are retained.
- **BARS:** restores the DPAPI session made by the Rust probe if present, or
  use Connect to log in. MAX requires an explicit request and accepts the code
  as delivered, with no fixed length. See disciplines, control activities,
  server weekly marks and attendance. Local grade prediction is offered only
  for verified numeric marks and complete whole-percent weights totaling 100.
- **Mail:** restores the existing Rust probe mailbox session, or use Connect
  with university mail credentials. Read folder pages, real conversation
  metadata and text bodies. Load more messages, search the loaded list locally.
  Rendering HTML to plain text does not load external content. Reading does
  not modify unread state. Reply, send, downloads and notifications are
  deliberately disabled for this read-only integration.
- **Settings:** real local connection/disconnection (disconnect removes the
  DPAPI session, not a server logout). The passwords and MAX code are not
  saved or logged. Saved cookies use the same Windows DPAPI file paths as
  the Rust HTTP probe.

All network operations run outside the GUI event loop. There are no automated
login retries. Failed requests report an error rather than showing demo records.
Live data is not persisted as plaintext; private information only lives in
memory during this probe. Schedule data and favorites are public data.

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
