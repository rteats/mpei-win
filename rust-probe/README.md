# Rust transport comparison

Standalone command-line probes for the same authentication and read-only requests already verified in `python-probe`. This uses the old Windows client's reqwest 0.13.5 + native TLS (Schannel on Windows), HTTP/1.1, and standard TLS verification, with the working Python entry points, payloads, and session handling. No GPUI, browser, WebView2, agents, CI, or background traffic. The Rust probe has its own honest User-Agent and enables compression; this is a comparison of the transport/routing approach, not a byte-identical wire comparison.

Windows (use a current stable Rust MSVC toolchain). From the repository root:

```powershell
cargo build --manifest-path rust-probe/Cargo.toml
cargo test --manifest-path rust-probe/Cargo.toml
.\rust-probe\target\debug\mpei-rust-probe.exe bars login
.\rust-probe\target\debug\mpei-rust-probe.exe bars refresh
.\rust-probe\target\debug\mpei-rust-probe.exe mail login
.\rust-probe\target\debug\mpei-rust-probe.exe mail refresh
```

Only test your own authorized account. Login prompts for credentials locally; BARS requests a single MAX code only with confirmation. Mail supports the advertised HTTP Basic challenge or an observed same-origin form. HTTP access denials and unexpected redirects stop; no authentication POST replays. Only the authenticated student and read-only mailbox data are requested. `--show` optionally prints private grades or message metadata; omit this when sharing results. Session-only cookies are explicitly included in the DPAPI-encrypted record, passwords are not stored. The two Rust vault files (`rust-bars-session.dpapi`, `rust-mail-session.dpapi`) are separate from the Python files in `%LOCALAPPDATA%\MPEI-Win-Probe`. `clear` removes only the selected local Rust session, not a remote logout.

Synthetic tests cover route/Basic challenge checks, form encoding, cookie persistence, the BARS parser, and the Mail form/API shape. Owner-confirmed Windows test (2026-12-08): the Rust build, BARS login, MAX, grades and cookie-only refresh all succeeded; Mail Basic login and cookie-only session verification succeeded, but FindFolder returned HTTP 500. The follow-up enables serde_json preserve_order because WCF requires its __type discriminator to precede other members in each object. This matches the already working Python insertion order. Owner-confirmed follow-up: after enabling preserve_order, the Windows build succeeded, the existing Rust Mail session was restored, and FindFolder and FindConversation both returned HTTP 200. No password re-entry or browser was needed. Rust unit-test execution, long-term session expiry, and other account/network configurations remain unverified.
