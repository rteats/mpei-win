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

Edit and save `slint-probe/ui/main.slint` during live preview. Changes to the Rust-facing API or Rust code still require restarting/rebuilding. Close the running probe before switching modes. First compilation will download and build the Slint dependencies; it is not an incremental UI benchmark.

The only application dependency is Slint 1.19.1 with the Winit backend, FemtoVG and software renderers. No Qt or browser runtime. If the graphics driver has trouble, run with `$env:SLINT_BACKEND = "winit-software"`.

## What to try

- Initial window: the dark schedule concept, with Tuesday selected and three example lessons.
- Click the six date tiles (Saturday demonstrates the empty state).
- Click the icon rail: schedule is the only implemented page; grades, mail, and settings are intentionally placeholders.
- Resize the window and compare spacing, typography, and density. The operating system controls the title bar.
- The `Design` global contains the palette, corner radius, sidebar width and content padding. Everything else is in the same Slint file to keep iteration simple.

If you send a screenshot, indicate what you want to change. Don't connect the HTTP probes until we agree on the design language.

UI built with [Slint](https://slint.dev/). See [Slint licensing](https://slint.dev/pricing) and [live preview docs](https://docs.slint.dev/latest/docs/slint/guide/tooling/live-preview/).
