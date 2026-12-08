# MPEI Lite — Slint visual probe

This is an offline, interactive design experiment, **not the production application**. All academic records, messages, accounts and settings are invented. The Rust and Python service probes are unchanged. No network calls, real credentials, WebView or GPUI.

The approved sketches and decisions are in [docs/design](../docs/design/README.md).

## Run on Windows

From the repository root:

```powershell
cargo run --manifest-path slint-probe/Cargo.toml
```

For editing the UI while the window stays open:

```powershell
cargo run --manifest-path slint-probe/Cargo.toml --features live-preview
```

The probe feature enables both Slint runtime support and live-preview code generation. No environment variable is needed; normal builds ignore any stale `SLINT_LIVE_PREVIEW` setting. Edit and save the relevant file in `slint-probe/ui/`. Rust code and Rust-facing API changes require rebuilding. Close the running probe before switching modes. The first compilation will download and build dependencies.

Slint 1.19.1 with Winit, FemtoVG and software renderers; Chrono provides real local calendar navigation. No Qt or browser runtime. For graphics troubleshooting try `$env:SLINT_BACKEND = "winit-software"`.

## What to try

- **Schedule:** compact six-day matrix, fixed time column, icon-coded lesson types, anchored lesson details, shared search/favorites picker, groups/teachers/rooms, week navigation and a compact Monday-first Russian calendar with direct date entry. The dates are real; the timetable is fictional.
- **BARS:** disciplines, weekly grades, attendance, control activities; select a discipline and resize until its detail replaces the list. Actual and forecast grades occupy the same column. The first demo discipline recommends a 5 for the remaining activity (forecast 4.35); change it to a 4 (4.15). The recommendation is a local example using weighted five-point marks and target 4.20, not an assertion about actual BARS rules.
- **Mail:** folder navigation, local search, list/reader, unread markers, attachment appearance, reply/forward and draft editor. Wide view shows three panes; medium hides the dedicated folders pane; narrow opens a reader in place of the list. Send and attachment actions are mock-only and perform no file or network operations.
- **Settings:** dark/light/system palette, mock connection state, notification preferences, and local informational dialogs.

The rail and typography stay at desktop scale (44px rail, 13px text, 28px toolbar). Window size is in logical pixels; OS DPI scaling is respected. Pages stay instantiated when navigating, and mock state is in-memory only. Modal overlays dim the content and navigation rail, dismiss on outside click or Escape, and clamp to available size. The mail folder menu closes on navigation and pane changes. Actual login, persistence across restarts, refresh, notifications, downloads, sending and updates are deliberately not implemented.

## Source layout

- `ui/main.slint`: window and navigation
- `ui/theme.slint`, `ui/widgets.slint`, `ui/icon.slint`: shared tokens / controls / icons
- `ui/schedule.slint`, `ui/bars.slint`, `ui/mail.slint`, `ui/settings.slint`: screen layouts
- `ui/calendar.slint`, `src/calendar_demo.rs`: compact date picker and month-grid model
- `src/main.rs`: week controller
- `src/bars_demo.rs`, `ui/bars-data.slint`: mock grades, reports, and forecast logic

The forecast and month grid have small offline Rust tests:

```powershell
cargo test --manifest-path slint-probe/Cargo.toml
```

Icons are unmodified SVGs from [Lucide 0.456.0](https://github.com/lucide-icons/lucide/tree/0.456.0/icons), vendored with the [upstream license and attribution](ui/icons/LICENSE). No generated icon paths or runtime icon downloads.

Windows CI checks both normal and live-preview compilation on the test branch. Visual and runtime review is separate. Do not integrate the actual service clients until the design is accepted.
