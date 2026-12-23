# Log Viewer

[![CI](https://github.com/zher52/logview/actions/workflows/ci.yml/badge.svg)](https://github.com/zher52/logview/actions/workflows/ci.yml)
[![License: AGPL-3.0-only](https://img.shields.io/badge/license-AGPL--3.0--only-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/zher52/logview?sort=semver)](https://github.com/zher52/logview/releases)

**English** · [简体中文](README.md)

A native desktop log viewer built with **Rust + GPUI** (self-drawn UI, **no WebView**), inspired by the Chrome DevTools console.

Open logs from local files, SSH hosts or HTTP URLs — or run a command (`adb logcat`, `journalctl -f`, `docker logs`…) and watch its output as a log: regex-based level detection with colouring and filters, highlight/filter search, auto-follow (`tail -f`), and inline link detection. Targeting macOS / Windows / Linux.

## Screenshots

![Main window](docs/screenshots/main.png)

Auto-follow (scrolling up pauses it; returning to the bottom resumes — recorded live):

![Auto-follow](docs/screenshots/follow.gif)

## ✨ Features

### Four log sources

| Type | Notes |
|---|---|
| Local files | `stat` polling + `seek` incremental reads; rotation/truncation is detected and following continues |
| SSH | SFTP block reads; password / key file / pasted key / system agent auth; tabs for the same host share one session |
| HTTP URL | Incremental `Range` requests with built-in SSRF protection (see [Security](#security)); Basic / Bearer / API key / custom-header auth |
| Commands | Run locally or over SSH; built-in presets for `adb logcat` (all / package / tag), `tail -F`, `journalctl -f`, `docker logs -f` and `kubectl logs -f`, fully editable in Settings; optional retry reconnects with backoff after a device or container restart |

### Level analysis and filtering

- Regex level profiles: 5 built-in (generic words / logfmt / bracketed / bracketed single letters / bare single letters), unlimited custom ones evaluated in list order with **first match wins**; the toolbar dropdown toggles them instantly
- A rule uses a fixed level or `Auto` (capture-group text is mapped: `err→ERROR`, `warning→WARN`, single letters `d/i/w/e`…); profiles can be imported/exported as JSON and restored to defaults
- Colouring by level: 6 levels + unlevelled, per-theme colours are customisable; ERROR/FATAL get a red left bar plus background; level chips show live counts and toggle filters
- Multi-line records: unlevelled continuation lines (stack traces etc.) inherit the previous level for colouring and filtering, and can fold automatically (keep-N adjustable)

### Search and smart detection

- Highlight mode (all rows visible + highlight + match counter + `▲`/`▼`/Enter navigation) or filter mode (only matching rows); plain text or regex, case sensitivity
- Inline ANSI SGR colours: basic/bright, 256-colour and 24-bit truecolour, plus bold, dim, italic, underline, strikethrough and inverse
- Inline URLs and POSIX / Windows / relative paths open in a new tab (in SSH tabs a clicked path reuses the current host and credentials); a whole-line JSON row gets a `{}` badge and opens pretty-printed

### Merged timeline

- Local / SSH / HTTP / command sources merged into one view, ordered by the timestamp inside each line — history and live output alike; built-in ISO 8601 / syslog / access-log time formats plus custom ones
- Open tabs can be merged via the tab context menu ("Aggregate into new timeline…") or ⌘/Ctrl multi-select (their content and workers are taken over, nothing is re-read)
- Per-source toggles, time-range filtering, and search results grouped by source

### Code / config view

- Syntax highlighting for 16 languages (syntect): JSON / Rust / Python / JavaScript / TypeScript / Go / C / C++ / Java / Shell / TOML / YAML / Markdown / SQL / Batch / PowerShell
- Toolbar **Edit** with `⌘S` save (written back in the file's original encoding); Markdown renders as a preview in read-only mode (headings / lists / tables / code blocks, local images resolved from the document directory)
- Files over 2 MiB open as logs; binary files never enter the code view

### Character encoding

- Sources are auto-detected: BOM (UTF-8 / UTF-16LE/BE) → strict UTF-8 passthrough → chardetng guess (GB18030 preferred for Chinese); the status bar shows the current encoding
- Manual switch when detection fails: UTF-8 / UTF-16LE/BE / GB18030 / Big5 / Shift_JIS / EUC-JP / EUC-KR / Windows-1252/1251 / KOI8-R; each timeline source is detected and switched independently

### Large files and live following

- Virtual scrolling renders only visible rows; large files load a 4 MB head first, with **Load all** and **Jump to end** (2 MB tail, row-aligned)
- Sticky-to-bottom following; scrolling up pauses it with a "↓ N new lines" notice and returning to the bottom resumes; a 200k-line default limit drops the oldest rows ring-buffer style
- Command output is spooled locally, so pause / replay / seek semantics match file sources — nothing is lost

### UI and localisation

- Light/dark themes follow the system live, built on antd v5 design tokens; custom accent colour
- UI and log font sizes and font families are configurable; timestamps, line numbers and line wrapping are toggleable
- Chinese / English / Русский UI, switched instantly
- VS Code-style settings page: category navigation + search, changes apply and save immediately
- System integration: "Open With" and file associations (`.log/.txt` etc.), drag-and-drop onto the window, CLI `logview file...`, manageable recents
- About page: version and build info, open-source component list, update check (queries GitHub Releases only; a newer release just opens the download page — no local data is uploaded)

### Credentials and security

- Credentials stay in session memory unless you enable **Remember connection**, which stores them in the OS keychain (macOS Keychain / Windows Credential Manager / Linux Secret Service); settings files never contain secrets
- SSH host-key verification: a mismatch with `known_hosts` aborts the connection; unknown hosts get a TOFU fingerprint prompt
- HTTP sources enforce SSRF protection (see [Security](#security))

## 📦 Download

Prebuilt artifacts are on [Releases](https://github.com/zher52/logview/releases):

| Platform | Artifact | Notes |
|---|---|---|
| macOS Apple Silicon (M series) | `logview-macos-arm64.dmg` | Open the dmg and drag "日志查看器" into Applications; the same-named `.zip` is a no-mount fallback |
| macOS Intel | `logview-macos-x86_64.dmg` | Same as above, for Intel Macs from 2020 and earlier |
| Windows | `logview-windows-x64.msi` / `logview.exe` (experimental) | The msi installs per user (Start-menu entry + "Open With"); the exe is a single-file portable build, also shipped as `logview-windows.zip` |
| Linux x86_64 | `logview-linux-x86_64.tar.gz` / `logview-x86_64.AppImage` (experimental) | The tarball contains `.desktop`, an icon and `install.sh`; the AppImage runs on double-click |

> A wrong architecture will simply fail to launch (an x86_64 build needs Rosetta on Apple Silicon): check with `uname -m`; M-series Macs usually report `arm64`.

> Artifacts are **ad-hoc signed and not notarised**: Gatekeeper blocks a downloaded `.app` on first launch, which is expected — right-click → "Open" → "Open" again, or click "Open Anyway" at the bottom of System Settings → Privacy & Security. Command-line equivalent: `xattr -dr com.apple.quarantine /Applications/日志查看器.app`. To verify a download, fetch `SHA256SUMS.txt` from the release page and run `shasum -a 256 -c SHA256SUMS.txt`.

### Linux desktop integration

```bash
tar -xzf logview-linux-x86_64.tar.gz
cd logview-linux-x86_64
./install.sh                 # installs into ~/.local (override with PREFIX=/usr/local)
./install.sh --uninstall     # remove
```

Afterwards "Log Viewer" appears under "Open With" for `.log` / `.txt` files. The AppImage needs no installation — `chmod +x` and run.

### Platform support

| Platform | Status |
|---|---|
| macOS | Primary development and verification platform; arm64 and x86_64 installers |
| Windows | CI build, msi packaging and silent-install smoke test; real desktop interaction is not yet verified |
| Linux (X11 / Wayland) | CI build and packaging; desktop interaction is not fully verified |

## 🚀 Building from source

Requires Rust **1.92+** (keyring → zbus → oo7 in the dependency chain needs 1.92). The first build is slow (gpui / ssh2 / reqwest / keyring); incremental builds are fast.

```bash
git clone https://github.com/zher52/logview && cd logview
cargo run                        # opens the "open source" dialog
cargo run -- sample/app.log      # open a local file from the CLI
cargo build --release            # binary at target/release/logview
```

Demo auto-follow (in another terminal, append one line per second; `git checkout -- sample/app.log` restores the sample):

```bash
./sample/gen_log.sh sample/app.log 1
```

Development and packaging:

```bash
cargo fmt --all                  # formatting (checked in CI)
cargo clippy --all-targets --locked
cargo test --locked              # unit tests + packaging checks

./scripts/make_app.sh            # (macOS) builds the .app bundle and registers file types
./scripts/make_dmg.sh            # (macOS) wraps the .app into a dmg
./scripts/make_linux.sh          # (Linux) tarball + .desktop + install.sh, optional --appimage
pwsh ./scripts/make_msi.ps1      # (Windows, WiX 3 required) produces the msi
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the contribution workflow and [DESIGN.md](DESIGN.md) for design notes.

## 📖 Usage

### Opening a source (Ctrl/Cmd+T)

| Type | Fields | Notes |
|---|---|---|
| Local | File path | Or use **Browse…** to pick a file |
| SSH | Host / port / user / auth / remote path | The remote path can be browsed visually (enter directories, click a file to fill it in) |
| HTTP | URL / auth | Public addresses only (see Security); following requires `Range` support |
| Command | Preset + parameters (local) or host + auth + preset + parameters (SSH) | SSH commands use the "Command" tab of the SSH dialog |

With **Remember connection** enabled, credentials go to the OS keychain; `settings.json` only stores non-sensitive fields such as host, port, user and path. If the keychain is unavailable, credentials live in memory for the current session. Focusing the SSH host field expands saved servers, which can also be imported from the system ssh config; plaintext credentials from older versions are migrated automatically at startup.

### Command sources

- **Presets are data** in `command_presets` in `settings.json`, editable in Settings (argv / scope / parameter fields / level profile) without code changes; parameters like `["adb", "-s", "${serial}", "logcat", "-v", "threadtime"]`, and empty parameters are dropped together with their adjacent flag.
- **Package picker**: the built-in `logcat package` preset can pick from installed packages (`pm list packages`, with filtering and wildcards); picking several merges them into one timeline tab, one source per package.
- **Execution semantics**: local commands are executed directly by argv, without a shell; SSH commands run in the remote login shell with each argument single-quoted, so pipes and redirection work.
- **Command lookup**: local commands are resolved in the order Settings → Command presets → Command search paths, then the launch environment `PATH`, then the login-shell `PATH`. Apps started from the GUI may not inherit terminal-only folders; the login-shell `PATH` is read once (2 s timeout, cached per process) only when the first two layers miss.
- **Nothing is lost**: stderr is merged into the same tab; output is also written to a local spool (128 MB cap), so pausing / **Load all** / **Jump to end** behave exactly like file sources. Clearing the view also clears the spool; closing the tab or quitting deletes it.
- **Exit & reconnect**: the exit code is shown at the bottom, and **Retry after exit** reopens with backoff; output from before the reconnect stays in the spool.
- **Auth**: SSH commands reuse the SSH file source credentials and keychain entry for the same `user@host:port`.

### Level profiles

```jsonc
// the configs array in settings (import/export uses the same format)
[
  {
    "id": "my-nginx",
    "name": "my-nginx",
    "enabled": true,
    "built_in": false,
    "rules": [
      { "auto": true,  "level": 2, "regex": "(?:^|\\s)severity=(\\w+)", "flags": "i" },
      { "auto": false, "level": 4, "regex": "\\b5\\d\\d\\b",        "flags": "" }
    ]
  }
]
```

- `auto: true` maps capture group 1 text to a level (`err/error→ERROR`, `warn/warning→WARN`, `fatal/critical/panic→FATAL`, `trace/verbose→TRACE`, `debug/dbg→DEBUG`, `info/notice→INFO`)
- `auto: false` uses the fixed `level` (0=TRACE 1=DEBUG 2=INFO 3=WARN 4=ERROR 5=FATAL)
- Enabled profiles are evaluated in order and **the first match wins**; the toolbar dropdown toggles them per tab

### Search

| Control | Behavior |
|---|---|
| Highlight | All rows stay visible; matches get a highlight colour (customisable in colour settings) and the counter; `▲`/`▼`/Enter cycle |
| Filter | Only matching rows are shown (intersected with level filters); the box shows `visible/total` |
| `Aa` | Case sensitive |
| `.*` | Regex mode (invalid patterns show an inline error without breaking the view) |

**Row selection**: click a row to select it, Shift/Cmd-click to extend, right-click to copy the row or selection; Cmd/Ctrl+C also copies. Link context menus add open-in-new-tab / open-in-browser / copy-link.

### Shortcuts

Rebind actions under Settings → Shortcuts (a modifier such as ⌘/Ctrl is required; conflicts swap bindings); each action can also be reset individually.

| Key | Action |
|---|---|
| Ctrl/Cmd+T | Open a source |
| Ctrl/Cmd+W | Close tab |
| Ctrl/Cmd+F | Focus search |
| Ctrl/Cmd+K | Clear screen (new logs still append) |
| Ctrl/Cmd+S | Save code-view edits |
| Ctrl/Cmd+C | Copy selected log rows |
| Ctrl/Cmd+G | Go to line |
| Ctrl/Cmd+, | Open settings |
| Esc | Close dialogs |
| Enter (search) | Jump to the next match in highlight mode |

## ⚙️ Configuration

Settings file: macOS `~/Library/Application Support/logview/settings.json` · Linux `~/.config/logview/settings.json` · Windows `%APPDATA%\logview\settings.json`

It stores level profiles and colours, font sizes / families / accent colour, polling and load limits, the line limit, UI language, shortcut bindings, recents, saved SSH hosts and command presets. Everything is edited through the settings page and saved automatically; credentials only ever go to the OS keychain (see [Security](#security)).

## 🔒 Security

**SSRF protection (HTTP sources, enforced, not bypassable)**

1. Only `http://` / `https://` are accepted; embedded URL credentials are rejected
2. DNS is resolved before the request and **every** returned address is checked; localhost, loopback, private and reserved ranges are rejected (full IPv4/IPv6 table in `src/ssrf.rs`)
3. The connection is pinned to a validated IP while keeping the original `Host` header, preventing DNS rebinding
4. Every redirect is re-validated from scratch
5. Response size is capped

As a result, **private HTTP log endpoints are unreachable** by design; use an SSH source or a local path instead.

**Command sources**: local commands bypass the shell and execute the preset argv; SSH commands run in the remote login shell with single-quote escaping and no command whitelist — presets are maintained by the user, so review the command before running it.

**Credentials**: passwords/tokens live only in session memory unless you enable **Remember connection**; then `keyring` stores them in the OS keychain (service `io.github.zher52.logview`), with one JSON entry per `ssh|user@host:port` / `http|URL`, and settings files never contain secrets. Old plaintext credentials are migrated at startup and the file rewritten immediately; without a keychain credentials stay in memory. Pasted private-key text is not stored in the keychain (Windows 2560-byte entry limit). Cleanup: Settings → Connection → saved URL credentials removes entries; deleting a recents URL also removes its keychain entry when the purge option is on.

**SSH host keys**: after connecting, `~/.ssh/known_hosts` is compared; a mismatch aborts the connection with a possible man-in-the-middle warning. Unknown hosts show host, algorithm and SHA256 fingerprint with "trust once" or "trust and remember". See [SECURITY.md](SECURITY.md).

No telemetry is collected; the update check sends only the version number.

## 🏗️ Architecture

```
UI thread (GPUI + gpui-kit; self-drawn virtual list, visible rows only)
   │ crossbeam channel → Cmd { Pause | SeekStart | SeekEnd | Stop }
   ▼                    ← Msg { Append | Replace | Partial | Complete | Truncated | NoFollow | Error }
Tail worker thread per tab (poll size → incremental reads)
   ├─ LocalSource  fs::metadata + File::seek/read
   ├─ SshSource    ssh2::Session + SFTP stat/open/seek
   ├─ HttpSource   reqwest blocking + Range (pinned validated IP; redirects re-checked per hop)
   └─ Command      local child process / SSH exec (merged stdout+stderr, exit retry)
```

The UI thread and one worker per tab communicate only through two channels, with no shared locks; module responsibilities and more implementation details are in [AGENTS.md](AGENTS.md) and [DESIGN.md](DESIGN.md).

## 🗺️ Roadmap

- [ ] Automatic updates (needs code signing and Apple notarisation, which are not available yet; "check for updates + manual download" stands in for now)
- [ ] Reduce the idle memory baseline on macOS (an upstream issue, see [gpui-kit#3946](https://github.com/longbridge/gpui-kit/issues/3946))

## ❓ FAQ

**CJK glyphs show as boxes?** Set the UI/log fonts separately under Settings → Appearance → Size and fonts, or leave them empty to follow the system font. Boxes mean the chosen font has no CJK glyphs; switch back to "follow system" or install a CJK font.

**`adb logcat` prints nothing?** Check `adb devices`; leave the device field empty to let adb choose, and fill it when several devices are connected. If the executable cannot be found, add its folder under Settings → Command presets → Command search paths, or use an absolute path in the preset.

**Where is command history stored?** Each command tab spools output under `logview/spool/` in the system cache directory; it is deleted on tab close or quit, truncated by "clear", and leftovers are swept at startup. The cap is 128 MB (the oldest half is dropped). If the spool cannot be written you only get a live preview (with a notice). Spooled log text is briefly written to disk in plain text — clear or close the tab if the output contains secrets.

**SSH reports authentication failure?** Check the username and credentials; key-file paths refer to the **server's** filesystem; agent auth needs `SSH_AUTH_SOCK` in the environment.

**HTTP opens with "following unsupported"?** The server ignores `Range`, so only whole-page viewing is possible and auto-follow is disabled.

## 🤝 Contributing

- Repository: [github.com/zher52/logview](https://github.com/zher52/logview) (issue and PR templates are in place)
- Development setup, commit conventions and PR checklist: [CONTRIBUTING.md](CONTRIBUTING.md)
- Security reports: private channel only, see [SECURITY.md](SECURITY.md)
- Changes: [CHANGELOG.md](CHANGELOG.md)

To improve translations, edit `locales/en.toml` or `locales/ru.toml` — the build fails if the three files have different keys, and `cargo test` verifies that every ID used in the source exists. Code comments and commit messages are in Chinese; identifiers are English.

## 📄 License

[GNU AGPL-3.0](LICENSE) (SPDX: `AGPL-3.0-only`), Copyright (C) 2026 zher52.

- If you modify and distribute this program, or offer it to users over a network, you must make the complete corresponding source available as required by section 13 of the AGPL.
- Bundled Ionicons icons are MIT; dependency and asset notices are in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
- UI and log fonts are read from the operating system; no font files are distributed.
