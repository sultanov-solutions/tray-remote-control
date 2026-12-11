---
name: trc-dev-build-verify
description: Build Tray Remote Control without a local Rust toolchain (Docker build container over SSH), run its tests and clippy, and run its live self-checks against real machines and clusters safely. Use before claiming any change works, and before every commit.
---

# Build and verify

## Toolchain

Rust does not need to be installed where you edit. `docker/` defines a build container
(`RUST_BUILDER`: Rust stable, mingw for Windows, GTK/WebKit headers for Linux). Start it once on
any Linux host with Docker: `cd docker && docker compose up -d --build`.

`build.sh user@host <what>` sends the working tree to that container over SSH and runs:

| `<what>` | Does | Output |
|----------|------|--------|
| `windows` (default) | `cargo build --release --target x86_64-pc-windows-gnu` | `dist/tray-remote-control.exe`, `dist/tray-remote-control-settings.exe`, `dist/WebView2Loader.dll` (mingw builds load it at run time), `dist/kubectl.exe` |
| `linux` | release build for x86_64 Linux | `dist/*-linux-x86_64`, `dist/kubectl` |
| `test` | `cargo test` (on Linux) | test report |
| `check` | `cargo clippy` for the Windows target | warnings |

With a local toolchain: `cargo build --release`, `cargo test`, `cargo clippy`. CI
(`.github/workflows/ci.yml`) builds and tests on Windows, Linux and macOS with `--locked`.

Before a Windows build into `dist/`, stop the tray and windows that run **from `dist/`** (by
executable path, not by name - the user may run another copy), otherwise the files are locked.
Start the tray again afterwards so the person can try the change.

## What must pass before a commit

1. `build.sh … test` - all tests pass. Add tests for new parsing, validation and menu logic in
   `src/tests.rs`; for anything that builds shell or kubectl commands add an end-to-end test that
   runs the real script (see `kube_pod_files_end_to_end`, `kube_console_*`).
2. `build.sh … windows` and `build.sh … linux` - both build without new warnings.
3. Page edits: syntax check of every `<script>` in `ui/*.html`:
   `node -e "const s=require('fs').readFileSync('ui/files.html','utf8');for(const m of s.matchAll(/<script>([\s\S]*?)<\/script>/g))new Function(m[1])"`.
   Pages open in a normal browser with sample data (the `mock()` function) - use that to look at
   layout changes; query parameters like `?show=cluster` select a view for screenshots.
4. Live checks relevant to the change (below).
5. `git diff` grep for personal data (IPs, host names, real user or company names, e-mails).

## Live checks (text only, no windows)

| Command | Checks |
|---------|--------|
| `tray-remote-control --selftest <settings> <answer.txt>` | Menu for a saved machine answer; no network. With an empty answer file it lists the settings problems (`⚠`, first 8). Writes `<answer>.menu.txt`; exit 2 when an answer is not understood. |
| `tray-remote-control --selftest-remote <settings> <menu.txt>` | Polls the first remote machine and all clusters like the tray does; writes the menu as text. |
| `tray-remote-control --selftest-local <report.txt>` | Polls this computer. |
| `tray-remote-control-settings --files-check <ssh_config> trc-<machine> /tmp <report.txt>` | File operations on a machine inside a temporary folder it creates and removes. |
| `tray-remote-control-settings --term-check <ssh_config> trc-<machine> <report.txt>` | The console: prompt marks, folder sync, exit codes, input, Ctrl+C, resize, cleanup. |
| `tray-remote-control-settings --kube-check <settings> <cluster> <report.txt>` | Cluster, read only: kubectl, contexts, connection via `via`, namespaces, pods, filters, a log tail. |

The generated ssh config is at `%LOCALAPPDATA%\TrayRemoteControl\ssh_config` (Windows) or
`~/.cache/tray-remote-control/ssh_config`; it exists once the tray has run.

Rules for live checks: temporary folders only, cleaned up; nothing destructive on real machines;
clusters you do not own - read only; never print keys or kubeconfig contents; no screenshots of
the user's screen.

## Gotchas

- Never start `tray-remote-control-settings` with an unknown argument (`--help`): the first
  argument is a settings path and a template file is created there.
- Tests run on Linux in the container: build paths from `std::env::temp_dir()`, mark shell tests
  `#[cfg(unix)]`.
- A test that drives a pty must answer `ESC[6n` with `ESC[1;1R` (ConPTY waits for it).
- When a check needs a fake kubectl, `kube::kubectl()` is the file next to the running executable;
  in tests that is next to the test binary.
