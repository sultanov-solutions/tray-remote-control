---
name: trc-dev-security
description: Security rules of Tray Remote Control - what is untrusted, how values reach ssh, sh, cmd.exe, osascript and kubectl command lines, local path and file-type safety, size limits, page scripts and IPC. Use when writing or reviewing code that builds a command, touches a local path, parses an answer from a machine or cluster, or shows remote text.
---

# Security rules

## Trust levels

| Source | Trust | Examples |
|--------|-------|----------|
| This computer, the user | trusted | Paths the program computes, the user's clicks |
| Settings file | semi-trusted: may be pasted from anywhere | hosts, users, commands, kubeconfig path, filters |
| Machines (ssh answers, file names, file contents, terminal output) | hostile | container names, directory listings, tar streams |
| Clusters (API answers, pod/namespace/container names, statuses, logs, container shell) | hostile | pod JSON, error text, exec output |

Every hostile or semi-trusted value is checked by a strict allow-list before it reaches a command
line, a local path, a menu id or a page. Reject, do not escape-and-hope.

## Validators (reuse them)

| Function | Allows | Used for |
|----------|--------|----------|
| `config::safe_name` | `[A-Za-z0-9][A-Za-z0-9._-]{0,62}` | names of machines, keys, services, tunnels, commands, clusters |
| `config::safe_host`, `safe_user`, `safe_unit`, `safe_iface` | strict per field | ssh config entries, systemctl, interfaces |
| `config::safe_container` | Docker names | container actions |
| `config::command_ok` | ≤300 chars, no `"` `'` `%` `` ` `` or control chars | service toggles (wrapped in `sh -c '…'` by `ssh::script_args`) and menu commands. Menu commands additionally may not contain `{`, `}` or end with `\`: they go as the last argument of `ssh -t` (remote), `sh -c` / `cmd.exe /c` (this computer), and on Windows through the quoted `cmd.exe /k` line |
| `config::local_path` | no `"`, `%`, control chars; `~` expanded | keys, browser, editor, terminal, programs and their icons in `quick`, kubeconfig (kubeconfig also absolute, no `\\server` / `//server`) |
| `config::safe_url` | plain http(s), safe characters | tunnel URLs |
| `kube::label_ok` / `kube::name_ok` | DNS-1123 label / subdomain | namespaces, containers / pods, nodes |
| `kube::pattern_ok`, `kube::context_ok` | filter / context characters | pod filters, `--context` |
| `files::path_ok`, `files::name_ok`, `files::local_name_ok` | remote absolute paths, remote names, names safe as local file names (no `..`, drive letters, reserved names) | file window |

## Command lines

- **ssh**: everything about a machine lives in the generated ssh config; the command line carries
  only `-F <file> trc-<name>`. Remote scripts are constants; variable data (paths, names) goes on
  **stdin**, never into the script text (`files.rs`). Scripts from settings are wrapped in
  `sh -c '…'` and therefore may not contain quotes (`ssh::script_args` refuses them).
- **kubectl**: `Command` with an argument list, no shell. The command inside a container comes
  after `--` as separate arguments (`PodTarget::exec_args`). Names cannot start with `-`
  (validators). Proxy only through environment variables set on the child; `NO_PROXY`/`no_proxy`
  are removed so nothing bypasses the machine.
- **Windows terminal window** (`platform::terminal_env`): `cmd.exe /k "title … & "arg" "arg"…"`.
  Each argument must have no `"`, no `%`, no newline; `&`, `>`, `|`, `^` are literal inside the
  quotes. Multi-line scripts are sent as one line with base64 payloads (`kube::console_script`).
- **macOS / Linux terminal window**: arguments are single-quoted for `sh`; environment is passed
  as an `env -u … K=V` prefix because the terminal runs its own shell.
- **portable-pty** (`term.rs`) quotes arguments itself; still pass separate arguments, not strings.

## Local paths and files

- Names from a machine become local file names only through `local_name_ok`; copies live under the
  program's cache folder, keyed by a hash per machine or per pod (never share a cache between two
  targets - an edited file could be pushed to the wrong one).
- Archives from a machine: `TarGuard` rejects oversized metadata records and forged sizes;
  `unpack` accepts only directories, regular files and hard links copied as files; everything
  must stay inside the target folder.
- Downloaded files get the Zone.Identifier mark on Windows. Executable and shortcut types
  (`exe`, `lnk`, `url`, `bat`, `ps1`, `js`, `vbs`, `hta`, `msi`, `sh`, `desktop`, …) are opened in
  the editor, never handed to the system to run (`files_window::risky`).
- Programs in `quick` are started only by the user's click on their own menu item
  (`platform::launch`, the path as one argument, never through `sh` or `cmd.exe`; MCP has no tool for them). Program icons are
  read in a separate process (`--app-icon`, killed after 30 s) and come back as a fixed 16x16 RGBA
  file: a broken or hostile picture can crash only that process, never the tray.
- `terminal` runs on every terminal click (SSH, commands, pod console) - the same trust as
  `editor`. A chosen terminal gets the command as a file in the program's own `term` folder
  (`.cmd` on Windows, `.command` for iTerm2), never in the shared temp folder; on Windows by its
  full path (terminals like WezTerm do not keep our working folder). SSH clients (PuTTY, KiTTY)
  are refused: they cannot run a command.

## Limits

- Command output is read with a cap (`ssh::run_limited`; kubectl answers ≤16 MB, file-window
  answers `MAX_ANSWER`, error text `MAX_ERRORS`). Parse after the cap, not before.
- Long-lived children (ssh `-D`, tunnels) have their stderr drained by a thread; a full pipe would
  freeze them.
- Menus are bounded (pods: 150 per namespace, 600 per cluster; containers per pod: 16).
- Remote text shown in the menu or pages is cleaned of control and bidi characters
  (`kube::clean_text`, `pod_status`).

## Pages and IPC

- Page text is set with `textContent` / `value` only; no `innerHTML` with data.
- Replies to a page are `serde_json` values passed to `window.__reply(id, …)`; never build JS by
  string concatenation of data.
- Links from a terminal: only `http`/`https`, checked in the page and again in Rust (`open_url`).
- Terminal OSC 7 (folder) is accepted only right after a valid OSC 133;D carrying the session
  token; the token is random per console.

## Processes and secrets

- Child processes are tied to the parent on Windows (job object). SOCKS proxies are dropped on
  quit and when their machine's settings change. Do not use Linux `PR_SET_PDEATHSIG` from worker
  threads (it fires when the thread exits).
- `ssh -D` binds `127.0.0.1` only; the readiness check speaks SOCKS5 to the port so another local
  program cannot impersonate it.
- Never log or report keys, tokens or kubeconfig contents; reports (`--kube-check`) contain
  counts, states and explanations only.

## Review checklist

1. Where does each new value come from? Which validator does it pass?
2. Does it reach a shell? Could it go on stdin or as a separate argument instead?
3. Windows: does anything pass through `cmd.exe` - no `"`, `%`, newline?
4. Is output read with a limit? Is stderr drained for long-lived children?
5. Can a hostile name become a local path, a menu id with `:`, or HTML?
6. Is the action destructive? Is there a confirmation that says what will happen?
