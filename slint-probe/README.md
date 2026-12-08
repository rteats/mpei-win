# MPEI Lite — Slint visual probe

This is a disposable, offline UI experiment, not the application. No network calls, real student data, credentials, WebView, GPUI, or CI. The Rust and Python service probes are unchanged.

## Run on Windows

From the repository root:

```powershell
cargo run --manifest-path slint-probe/Cargo.toml
```

For editing the UI while the window stays open:

```powershell
$env:SLINT_LIVE_PREVIEW = "1"
cargo run --manifest-path slint-probe/Cargo.toml --features slint/live-preview
```

Edit and save `slint-probe/ui/main.slint` during live preview. Changes to the Rust-facing API or Rust code still require restarting/rebuilding. Close the running probe before switching modes. First compilation will download and build the dependencies.

Slint 1.19.1 with the Winit backend, FemtoVG and software renderers; Chrono provides real local calendar navigation. No Qt or browser runtime. If the graphics driver has trouble, run with `$env:SLINT_BACKEND = "winit-software"`.

## Compact matrix (second visual iteration)

**Design record:** [agreed design decisions and sketches](../docs/design/README.md) describe the next iteration and supersede the visual choices below. The following describes the existing probe.

The schedule uses a 44px icon rail, 13px base text, 27px toolbar, 28px matrix header, 62px lesson rows, subtle one-pixel gridlines, and muted lesson-type accents. These are logical pixels and follow the OS DPI scale. Six weekday columns share a numbered time column. The matrix scrolls on smaller windows.

- Search filters three invented group identifiers; selecting a result switches demo data.
- Favorites opens a compact panel: select a saved group or add/remove the current group. This state is in-memory only.
- Previous/next week, Today, and a date picker use the actual calendar; all lesson content is still static demo data. The first demo group alternates example timetables by week parity.
- Refresh updates a local demo status/count; it does not contact a server.
- Click a lesson to read its full label, type, room and time in the status line.
- Grades, mail and settings are intentional placeholders.

The `Design` global contains the palette, corner radius, sidebar width, text size, row height and padding. Everything visual is in the same Slint file to keep iteration simple. Normal title bar is controlled by the operating system.

Send a screenshot and the desired adjustments. Do not connect the HTTP probes until we agree on the design language.

UI built with [Slint](https://slint.dev/). See [Slint licensing](https://slint.dev/pricing) and [live preview docs](https://docs.slint.dev/latest/docs/slint/guide/tooling/live-preview/).
