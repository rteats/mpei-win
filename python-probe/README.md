# BARS HTTP-only experiment

This intentionally tests the official BARS sign-in with Python HTTPX (standard TLS verification, HTTP/1.1), no browser, no user-agent spoofing, and no server-side changes. Start at `/bars_web/Auth/Menu`, the known working interactive entry point from the previous Windows client. Login uses the Android reference form fields and a single, explicitly requested MAX code. Only test with your own authorized account. HTTP 401/403/429 and unexpected redirects stop the test; no automatic recovery or alternate transport.

Windows, Python 3.10+:

```powershell
py -3 -m venv .venv
.\.venv\Scripts\python.exe -m pip install -r python-probe\requirements.txt
.\.venv\Scripts\python.exe python-probe\bars_probe.py login --show-grades
.\.venv\Scripts\python.exe python-probe\bars_probe.py refresh
```

`login` reads credentials interactively and requests MAX only after confirmation. It checks the authenticated student route and parses the discipline marks plus weekly grade table before saving cookies and student ID under `%LOCALAPPDATA%\MPEI-Win-Probe\bars-session.dpapi` (Windows current-user DPAPI; passwords and grades are never written). `refresh` starts a fresh process and tries the saved session without credentials. `clear` removes the local encrypted session; it does not log out from the server. `--show-grades` prints private grades locally; omit it when sharing output. Status output contains no account names, IDs, URLs, password, code, cookies, or response bodies.

Offline synthetic tests: `python -m unittest discover -s python-probe -v`. These do not contact MPEI. Owner-confirmed live Windows result (2026-12-08): HTTP login, MAX confirmation, discipline and weekly grade retrieval, DPAPI save, and fresh-process cookie-only refresh all succeeded. This supports exploring Python, but does not prove that Rust caused the previous 403: this probe starts on a different entry route and uses a different HTTP/TLS stack.

## Mail / OWA HTTP-only experiment

Use the same Python environment:

```powershell
.\.venv\Scripts\python.exe python-probe\mail_probe.py login
.\.venv\Scripts\python.exe python-probe\mail_probe.py refresh
```

This follows the Android native OWA password form flow, checks `sessiondata.ashx` and the authenticated mailbox identity, enumerates folders with `FindFolder`, and requests 10 recent inbox conversations with `FindConversation`. These are read-only mailbox operations: no sending, marking read, deletion, or other message modifications. `--show-inbox` optionally displays private folder names, senders, dates and subjects on your local screen. Without it, only counts and safe status output are printed.

The Mail session is encrypted separately in `%LOCALAPPDATA%\MPEI-Win-Probe\mail-session.dpapi`. `clear` removes only that local Mail session. Both probes can coexist. Owner-confirmed live Windows result (2026-12-08): the server advertised HTTP Basic; explicit authentication, session verification, folder discovery, inbox retrieval, DPAPI save, and fresh-process cookie-only refresh all succeeded. Synthetic tests exercise the flow and cookie round-trip without contacting MPEI. Long-term expiry and other account/network configurations remain unverified.

If the initial `/owa/` request explicitly advertises `WWW-Authenticate: Basic` (HTTP 401), the probe asks for the account and password and uses ordinary HTTPS Basic authentication for that run. It does not try Basic after a 403, an unknown challenge, or rejected credentials. Passwords are never saved. A fresh `refresh` deliberately tries cookies alone: if Basic is required on every request, that test may fail even when live mailbox access succeeds.
