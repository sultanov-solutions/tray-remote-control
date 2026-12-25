# Developing Tray Remote Control

Instructions for AI agents (and people) who continue the development of this repository or of a
fork. For helping someone *use* the program, see [packaging/agent/AGENTS.md](packaging/agent/AGENTS.md).

## Skills

Read the matching skill before the work it covers. They live in `.claude/skills/` (Claude Code
loads them by itself; other agents read the files).

| Skill | Covers |
|-------|--------|
| [trc-dev-build-verify](.claude/skills/trc-dev-build-verify/SKILL.md) | Building without local Rust, tests, live checks, what must pass before a commit |
| [trc-dev-feature](.claude/skills/trc-dev-feature/SKILL.md) | Adding a setting, a menu item, a window action, a Kubernetes action; languages; docs |
| [trc-dev-security](.claude/skills/trc-dev-security/SKILL.md) | Untrusted input, command lines (ssh, cmd.exe, kubectl), local paths, page scripts |
| [trc-dev-release](.claude/skills/trc-dev-release/SKILL.md) | Version, changelog, CI, release tag, kubectl pin, agent files in the archive |

## What it is

A tray app in Rust (Windows, Linux, macOS). It manages Linux machines through the system `ssh`
client and Kubernetes clusters through a bundled, pinned `kubectl`. Nothing is installed on
machines or clusters; the program listens on no port.

Two executables:

| Binary | Source | Does |
|--------|--------|------|
| `tray-remote-control` | `src/main.rs` + modules | Tray icon and menu, polling, actions, tunnels, SOCKS proxies for clusters. Has no web view. |
| `tray-remote-control-settings` | `src/bin/tray-remote-control-settings.rs` | Settings window; with arguments also the file window (`--files`, `--pod`) and developer checks. Uses wry (WebView2 / WKWebView / WebKitGTK). |

The tray starts the second binary as a separate process for every window, so window memory is
used only while a window is open.

## Source map

| File | Role |
|------|------|
| `src/main.rs` | `App`: event loop (tao), `UserEvent`s from worker threads, settings reload, polling schedule, actions, tunnels, clusters (`refresh_kube`, `pod_*`), developer modes `--selftest*`. |
| `src/config.rs` | Settings file → `Config` (`Machine`, `Service`, `Tunnel`, `Cmd`, `Cluster`). Every value is validated here; problems go to `Config::problems` (shown at the top of the menu), bad entries are skipped. `Config::from_text` parses text without a file. Parsing is in trc-core; here `load` (file) and templates `TEMPLATE` / `TEMPLATE_EN`. |
| `src/model.rs` | Pure function settings + state → menu `Item`s (ids, texts, dots). Testable without a window (`dump`). |
| `src/menu.rs` | Applies `Item`s to the native menu; rebuilds only when the shape changes. |
| `src/poll.rs` | The one shell script run on each machine per poll and the parser of its answer (system facts, units, interfaces, Docker) - in trc-core; here only this computer (macOS script, Windows, local Docker mounts). |
| `src/ssh.rs` | ssh executable, generated ssh config (`trc-<name>` entries, jump via ProxyCommand), running a command with timeout and output cap, error explanations. |
| `src/session.rs` | Tray only: one long-lived `ssh <machine> sh` per machine for polls (each poll is written to its input, the answer ends with a marker line); reopened when it breaks or does not answer. Actions still use their own ssh calls. |
| `src/kube.rs` | kubectl path, argument building, proxy environment, pod JSON parsing and status, name checks, glob filters, `Socks` (`ssh -D`), pod console script. |
| `src/files.rs` | File operations on a machine or a pod (constant `sh -c` scripts, paths on stdin), tar streams with guards, progress. `Remote` + `PodTarget` choose ssh or `kubectl exec`. |
| `src/files_window.rs` | File window process: IPC with `ui/files.html`, open/push, drag and drop, the console (`term`). |
| `src/term.rs` | Console in the file window: ssh or `kubectl exec -it` in a local pty (portable-pty), launcher script with OSC 7/133 marks. |
| `src/screen.rs`, `src/screen.sh` | Screen of a machine: `PROBE` (is there a desktop, for the menu item) and one ssh whose script finds the live session (X11: x11vnc; KDE on Wayland: krfb given a ready connection by `systemd-socket-activate --accept`, otherwise it would open a port) or, with nobody logged in or `MODE=desktop`, starts a separate desktop (Xvnc; Plasma on Wayland: `startplasma-wayland` with a `--virtual` kwin put first in PATH, a private D-Bus and its own permission store, shown by krfb), all on a unix socket, and then carries the RFB stream. KDE shows its screen to one window at a time: a new window takes it from the old one (`WIN` in the socket name), an automatic retry (`AGAIN=1`) takes it only from its own dead connection and never starts a desktop again (`ended`, `taken`). The separate KDE has its own runtime folder and pipewire, because logind deletes `/run/user/UID` after the last logout. |
| `src/screen_window.rs` | Screen window process (`--screen`, 4 values): noVNC in `ui/screen.html`; bytes go to the page as answers of the `trcscreen` scheme, no local port; Windows keyboard hook. |
| `src/platform.rs` | OS specifics: confirm dialogs, terminal windows (`terminal_env`), open/edit, autostart, single instance, settings path. |
| `src/mcp.rs` | MCP server (`--mcp`): JSON-RPC over stdio, tools, access checks (`Access` per machine/cluster), journal. Settings binary only (and tests). |
| `src/agents.rs` | Agent access: master switch file bound to one settings file, agent log with rotation. |
| `src/update.rs` | Updates: release check through system curl, SHA-256, download, the `--update` process that replaces files with rollback. |
| `src/favicon.rs` | `--favicon` mode of the settings binary: fetches a site's icon through the proxy with curl, finds it in the page, decodes PNG/ICO to 16x16 RGBA. The tray only reads the result file. |
| `src/app_icon.rs` | `--app-icon` mode of the settings binary: a quick-links program's icon from the program (Windows shell icon, macOS .icns via `sips`) or from a picture (ico/png via `favicon`, svg via resvg) to 16x16 RGBA; empty file when it fails. |
| `src/pair.rs` | QR transfer of settings to the phone (Argon2id + AES-256-GCM seal/open): re-export of `trc_core::pair`. |
| `src/pair_payload.rs` | Settings binary only: the plaintext for `pair::seal` - settings text plus host key fingerprints from `ssh-keygen -l -F` (never connects). The `--pair` window itself is `pair_window` in the settings binary. |
| `src/lang.rs` | Language: mechanism in `trc_core::lang` (`set`, `pin`, `load_dir`, `extend`, `texts`); here `t` and `tr!` that first add the tray's own texts (`init`). |
| `lang/ru.json`, `lang/en.json` | The tray's own UI texts: flat `"area.key": "text with {name}"`, keys sorted, same keys and placeholders in both. Shared texts (`config.*`, `files.*`, `kube.*`, `ssh.*`, `poll.*`, `pair.*`, `term.*`, `lang.*`, a few `app.*`) are in trc-core's `lang/`. Built in; the release merges both into the shipped `lang` folder. |
| `src/icon.rs` | Tray icon badge, menu dots, the globe. |
| `src/tests.rs` | Unit and end-to-end tests (run on Linux in the build container). |
| `ui/settings.html`, `ui/files.html`, `ui/pair.html` | The pages; no network, no frameworks; vendored xterm.js in `ui/vendor`. |
| `ui/tokens.css`, `ui/ui.css` | Design tokens (light and dark theme) and components; embedded into each page in place of its `<!--THEME-->` block. Colors only from the tokens. Design docs: `docs/design/`. |
| `packaging/` | kubectl pin and fetch script, macOS bundle, agent files shipped in releases. |
| `docker/` | Build container (Rust + mingw + GTK/WebKit headers). |

## Rules

**Owner and publishing**
- Commit locally. Push, tag or open a pull request only when the repository owner says so; CI
  runs on every push to `main`, so pushes are not free.
- Never put personal data into the repository: IP addresses, host names, user names, cluster or
  company names, e-mails, paths of a real user. Examples use `10.0.0.x`, `example.com`, `shop-*`,
  `C:/Users/me/...`. Grep the diff before every commit.

**Live systems**
- Test against real machines only in temporary folders under `/tmp`, and remove them afterwards.
- Never run shutdown, reboot, service toggles, container stop/restart or anything destructive on
  someone's machine as a test.
- Clusters you do not own: read only (`get`, `list`, `logs`). No `exec`, `delete`, `apply`,
  `port-forward`, no new namespaces - `exec` is visible in audit logs. Test exec-based code with
  a fake `kubectl` (see `kube_pod_files_end_to_end` in `src/tests.rs`).
- Do not print secrets (keys, kubeconfig tokens, API keys) and do not take screenshots of the
  user's screen; use the text dumps (`--selftest*`) instead.

**Code**
- Comments and doc comments in the code are in Russian; keep that style in existing files.
- Every UI text is a key in `lang/ru.json` and `lang/en.json` (shared ones in trc-core); never write texts in code. Rust:
  `crate::lang::t("area.key")` or `tr!("area.key", name = value)` (named `{name}` only; format a
  number or `{:?}` value to a string first). Pages get their texts from Rust (`page.<name>.*` keys)
  and use `t("key")` / `tf("key", {name: v})` and `data-t` / `data-t-title` / `data-t-placeholder`.
  `cargo test` checks both files (same keys, same placeholders, sorted) and that every key used in
  `src/` and `ui/` exists.
- Anything from settings, machines or clusters that reaches a command line or a local path is
  validated first (see the security skill). Prefer argument lists to shells.
- Pages set text with `textContent` only.
- Menu item ids are parsed back in `App::on_menu`: `m:<machine>:<verb>[:<arg>]`,
  `k:<cluster>:<verb>:<ns>:<pod>:<container>`; names inside ids must not contain `:`.
- Worker threads never touch `App`; they send a `UserEvent` with the settings generation `gen`,
  and stale results are dropped.
- Shared logic lives in the `trc-core` crate (repo sultanov-solutions/trc-core, a git dependency by
  tag), used by this tray and by tray-remote-control-android: settings parsing and checks, the poll
  script and parser, texts mechanism and shared texts, pure kube and files items, ssh error texts,
  `pair`. Tray modules `config`, `poll`, `kube`, `files`, `ssh`, `lang`, `pair` re-export it
  (`pub use trc_core::<mod>::*`) and add only tray parts (processes, kubectl, this computer).
  Change shared code in trc-core, not here: both apps must pass their tests before a new core tag,
  and the Android session is told about every change that could break it. Locally, build against a
  checkout by replacing the `trc-core` line in `Cargo.toml` with `{ path = "../trc-core" }` (do not commit).
- No new crate without a reason; release builds are size-optimised (`opt-level = "z"`).

## Pitfalls already met

- Command-line modes match by flag **and** exact argument count. Otherwise
  `tray-remote-control-settings` treats its first argument as a settings path and creates a
  template file with that name (`--help`, or `--kube-check a b` with a missing argument), and
  `tray-remote-control` starts the tray. Counts: settings binary `--files` 5 values, `--pod` 5,
  `--files-check` 4, `--term-check` 3, `--kube-check` 3, `--mcp` 0 or 1, `--update` 5, `--favicon` 3, `--app-icon` 2, `--pair` 1; tray `--selftest` 2, `--selftest-remote` 2,
  `--selftest-local` 1.
- Windows builds into `dist/` fail with "Device or resource busy" while the tray started from
  `dist/` runs: stop only those processes (by path) first, start the tray again after the build.
- Tests run on Linux: `C:/...` is not an absolute path there; build test paths from
  `std::env::temp_dir()`. Shell-level tests are `#[cfg(unix)]`.
- A temp path put into settings JSON in a test must use `/` (`.replace('\\', "/")`): on the
  Windows CI runner `\` inside a JSON string is an escape and the test fails only there.
- An expected value that depends on the OS (quoting, path separators) must be chosen with `cfg!(windows)` in the test: the Windows CI runner builds the Windows variant, the build container only the Linux one.
- ConPTY asks the terminal for the cursor position (`ESC[6n`) at start; a test that reads a pty
  must answer `ESC[1;1R` or it hangs.
- On Windows a terminal window is `cmd.exe /k "..."`: arguments are wrapped in `"`, so they must
  not contain `"` or `%` and must be one line. Scripts sent that way are single-line; bigger
  payloads go base64-encoded (see `kube::console_script`).
- Linux `PR_SET_PDEATHSIG` fires when the spawning *thread* exits, not the process; it killed the
  SOCKS proxy after each poll. Do not use it for long-lived children started from worker threads.
- Reading a child's stderr only on failure lets a long-lived child block on a full pipe; drain it.
- Patching Rust from JavaScript template literals breaks on `${...}` and backslashes; edit files
  directly or write snippets to files.
- `src/screen.sh`: a shell function run in the background keeps copies of the script's descriptors in dash (the ssh output
  and the lock); start long-lived programs as `( func ... ) </dev/null >log 2>&1 9>&- &`.
- `document.body.className = ...` wipes classes other code relies on; use `classList`.
- Two names declared with `let` at the top level of a page script break the whole page; check
  page syntax with `node -e "new Function(script)"` after edits.
