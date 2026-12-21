---
name: tray-remote-control-settings
description: Write, change, review or fix the settings file of Tray Remote Control (tray-remote-control.json) - machines, SSH keys, jump hosts, services, tunnels, menu commands, Kubernetes clusters with pod filters. Use when a person asks to add or change anything the tray app manages, or the tray menu shows "⚠ tray-remote-control.json" warnings.
---

# Tray Remote Control settings

## Workflow

1. Find the file (first that exists): next to the tray executable; Windows
   `%APPDATA%\TrayRemoteControl\tray-remote-control.json`; Linux
   `~/.config/tray-remote-control/tray-remote-control.json`; macOS
   `~/Library/Application Support/TrayRemoteControl/tray-remote-control.json`.
2. Read it. Copy it to `tray-remote-control.json.agent-bak`.
3. Make only the requested change. Keep names, order and everything else.
4. Validate: create an empty file `empty-answer.txt`, run
   `tray-remote-control --selftest <settings.json> empty-answer.txt`, read
   `empty-answer.txt.menu.txt`. Lines starting with `⚠` are problems in the settings (exit code 2
   is normal when machines exist). At most 8 are listed; fix and re-run until none of yours
   remain, then delete both temporary files.
5. Tell the person what changed and where it appears in the tray menu. The tray applies the file
   within a few seconds by itself.

Ask the person for values you do not know (host, user, port, key path, kubeconfig path). Never
print the contents of keys or kubeconfig files.

The program writes its own ssh config (entries `trc-<machine>`) and does **not** read
`~/.ssh/config`. Translate an ssh config entry into settings: `HostName` → `host`, `User` → `user`,
`Port` → `port`, `IdentityFile` → `identity` (or a named key in `keys`), `ProxyJump` → `jump` to a
machine described in the settings. Keys, `ssh-agent` and `~/.ssh/known_hosts` are used as usual;
a new host key is accepted on first contact, a changed one is an error.

## File format

- Strict JSON: double quotes, no trailing commas.
- A line whose first non-space characters are `//` is a comment. Comments **at the end of a line
  with a value are not allowed** - they break the file.
- A file that does not parse is not applied at all; if settings were loaded before, the tray keeps
  them; the menu shows where the error is (line and column).
- Unknown keys and bad values in one entry produce a `⚠` line; the entry (or the key) is skipped,
  the rest works.
- Paths on Windows may use `/` or `\\` (escaped in JSON). `~` at the start means the home folder.
  Paths may not contain `"` or `%`.

## Top level

| Key | Value | Notes |
|-----|-------|-------|
| `refresh` | number | Polling interval in seconds; clamped to 10-600; default 30. |
| `language` | `"auto"`, `"en"`, `"ru"` | Interface language. |
| `browser` | full path | Browser for SOCKS tunnels; default: first of Chrome, Edge, Brave, Firefox. |
| `editor` | full path | Program (no arguments) that opens the settings file and files from the file window; a missing file gives a warning. Empty: Notepad (Windows), TextEdit (macOS), `xdg-open` (Linux). On macOS an `.app` path works. |
| `terminal` | full path | Terminal program for SSH terminals, menu commands and pod consoles (`wt.exe`, an `.app` on macOS, a binary on Linux); a missing file gives a warning, a bare name is looked up in PATH. Empty: the system terminal. Known by name: wt, conemu, cmder, mobaxterm, wezterm, alacritty, kitty, foot, ghostty, iTerm, gnome-terminal, ptyxis, kgx, konsole, xfce4-terminal, mate-terminal, terminator, tilix, lxterminal, qterminal, rio, xterm; others get `-e <command>`. Not SSH clients (PuTTY, KiTTY). |
| `terminal_tabs` | `machine` / `one` / `off` | A window per machine with tabs (default), all in one window, or a window each - where the terminal supports it. |
| `terminal_args` | list of strings | Extra arguments added to the known ones; a user key replaces ours with the same key. With `"{command}"` or `"{command_line}"` - the whole set (unknown terminal), `{title}` - window title. No `"` or `%`. |
| `keys` | `{ "name": "path" }` | Named private keys; names are letters/digits/`._-`; the file should exist. |
| `local` | `false` | Hides "This computer" completely (also its own entry, with its MCP access). |
| `updates` | `false` | Do not check GitHub for new versions once a day (default: check). `"nightly"`: offer nightly builds of `main` instead of releases (for testing; may be broken). |
| `quick` | `["machine/site", {"label": "...", "path": "...", "icon": "..."}, ...]` | Quick links at the top of the tray menu, in this order: a string is a machine name and one of its socks tunnels; an object is a program of this computer. |
| program in `quick` | `{"label": "...", "path": "...", "icon": "..."}` | A program of this computer in Quick links; a click starts `path` (full path: .exe or .lnk on Windows, .app on macOS, executable or .desktop on Linux). `label` optional (file name). `args` optional: launch parameters as one command-line string (`-d="Server"`); on Windows only for an .exe. `tunnels` optional: `["machine/tunnel", ...]` forwards (not socks) opened before the program starts; the program starts once they are up. `icon` optional: full path to a picture (.ico, .png, .svg) or a file with icons (.exe, .dll, .icl, .cpl, .lnk, .mun, .icns, .app), optionally `file,number` (`shell32.dll,4`); empty takes the program's own icon (Windows, macOS). Not sent to the phone. A legacy top-level `"programs": [...]` is still read and goes after the other links. |
| group in `quick` | `"group": "..."` on a program, or a site as `{"site": "machine/site", "group": "..."}` | Puts the link into a submenu of that name, like a machine's `group`; links without a group come first, right in the menu. |
| `machines` | object | See below. |
| `clusters` | object | See below. |

Names of machines, keys, services, tunnels, commands and clusters: start with a Latin letter or
digit, then letters, digits, `.`, `_`, `-`; up to 63 characters. Machine names and cluster names
must differ also ignoring case; within one JSON object a repeated key silently replaces the earlier
one, so keep all names unique.

## Machine - `machines.<name>`

| Key | Value | Rules |
|-----|-------|-------|
| `host` | IPv4 address or DNS name | Required (except `local`). Letters, digits, `.`, `-`; IPv6 literals are not accepted. If the machine is reached through `jump`, the address as **that** machine sees it. |
| `user` | login | Required (except `local`). Letters, digits, `._-`, may start with `_`, up to 32. |
| `label` | text | Menu title; default = name. |
| `group` | text, up to 40 characters | Submenu the machine is shown in; machines without a group stay at the top level. Machines appear in file order. |
| `port` | number | SSH port, default 22. |
| `identity` | key name from `keys`, or a path | Empty: ssh picks keys itself. The key must log in without prompts; a passphrase-protected key must be in `ssh-agent`. Password login is not supported. |
| `jump` | machine name | Connect through that machine (ProxyCommand `ssh -W`). The jump machine must itself be direct (no `jump`) and not `local`. One level only. |
| `docker` | `true` | Show Docker containers (start/stop/restart, shell, logs, mounted folders). The user must be allowed to run `docker` (docker group). |
| `prod` | `true` | Production machine: marked in the menu; risky actions, and also service on, container start and menu commands, ask in a warning dialog with "No" as default. Agents (MCP) are not asked - limit them with `mcp`. |
| `local` | `true` | This computer, no SSH; replaces the built-in entry (the settings window shows it as the fixed "This computer" entry); to give agents access: `"machines": { "local": { "local": true, "mcp": "read" } }`. Without `docker` it behaves like the built-in one (containers shown if docker is installed). `services` work except on Windows; tunnels are skipped; `jump` is ignored; there is no file window, SSH terminal or shutdown. On Windows its `commands` run in `cmd.exe` (no `sudo`). |
| `mcp` | `"read"` or `"act"` | AI agent access through MCP; default none (the agent does not see the machine). `read`: state, logs, any file the SSH user can read; `act`: also commands, file writes, container and service actions. Set it only when the person asks. |
| `groups` | `["name", ...]` | Order of the groups inside the machine (`group` of services, tunnels, commands); groups not named here follow. |
| `services` | object | See below. |
| `tunnels` | object | See below. |
| `commands` | object | See below. |

## Service - `machines.<m>.services.<name>`

Either `type`, or the explicit keys:

| Key | Value | Rules |
|-----|-------|-------|
| `systemctl` | unit name | e.g. `wg-quick@wg0`, `netbird`. Letters, digits, `@_.-`. |
| `iface` | interface | e.g. `wg0`; up to 15 characters. A unit that does not run = off. While it runs: interface with an address = on, without an address = connecting, missing = connecting (off when the service has `toggle` or is `type: netbird`). With only `iface`, the unit counts as running. |
| `toggle` | `{ "on": "...", "off": "..." }` | Commands to switch. Without `toggle`: `sudo systemctl start/stop <unit>`. Without `systemctl`, both `on` and `off` are required. |
| `type` | `unit:NAME`, `unit:NAME:IFACE` | Short form; do not combine with the keys above. |
| `label` | text | Menu title. |
| `group` | text | Submenu inside the machine menu; services, tunnels and commands may share one group. Also on tunnels and commands. |
| `icon` | sign name or full path | A sign before the title (the same names as for commands) or own picture (.ico, .png, .svg, or a file with icons, as `icon` of a quick-links program); the state dot goes into the picture's corner. Also on commands. |

- `systemctl` or `iface` is required (or `type`).
- Short form: `"docker": "unit:docker"`.
- Commands: up to 300 characters, **no quotes (`"` `'`), no `%`, no backticks**. Write `sudo`
  where root is needed; the program tries `sudo -n` first and opens a terminal for the password
  otherwise. Anything complex goes into a script on the machine; call the script.

## Tunnel - `machines.<m>.tunnels.<name>`

| Key | Value | Rules |
|-----|-------|-------|
| `port` | number | Local port 1024-65535 on `127.0.0.1`. Use a different port for each tunnel; a busy port is reported only when the tunnel is opened. |
| `to` | `host:port` | Port forward target **as the machine sees it** (IPv4 or DNS name). Required for a forward. |
| `path` | `/something` | Page to open for a forward; starts with `/`, no spaces or quotes; default `/`. |
| `https` | `true` | Open `https://localhost:<port>` instead of http. Forward only. |
| `page` | `false` | Forward only: open the port without a browser (a database rather than a site). Default true. |
| `type` | `"socks"` or `"forward"` | Without `type`: a tunnel with `to` is a forward, without `to` a socks proxy. |
| `url` | `https://site` | Socks: required, the real site address. Forward: instead of `path`, must start with `http(s)://localhost:<port>/` or `http(s)://127.0.0.1:<port>/`. |
| `requires` | `["svc", ...]` | Names of this machine's services that must be on; the item is grey until then. |
| `browser` | full path | Browser for this tunnel only. |
| `profile` | name | Browser profile folder name for this socks tunnel. |
| `label` | text | Menu title. |
| `group` | text | Submenu inside the machine menu (see services). |

A forward may have `path` or `url`, not both. A socks tunnel may not have `path` or `https`; it
uses one proxy per machine (shared with clusters that go through it; menu item "Proxy") and starts the browser with a profile of the machine (in the system temp folder) that resolves names through
the proxy; `port` is optional for socks (preferred port, otherwise a free one) (works for internal DNS names and HTTPS).

## Command - `machines.<m>.commands.<name>`

```json
"commands": {
  "hosts": { "label": "Edit /etc/hosts", "run": "sudo vi /etc/hosts", "icon": "edit" },
  "top": "htop"
}
```

`run` is required (short form: the string is the command and the label); `group` puts it into a submenu inside the machine, as for services. Up to 300 characters;
not allowed: `"`, `'`, `%`, backticks, `{`, `}`, control characters, a trailing `\`. A click opens a
terminal on the machine (`ssh -t`) and runs it there. `icon`: `terminal`,
`edit`, `gear`, `play`, `stop`, `refresh`, `star`, `bolt`, `check`, `cross`, `warn`, `list`,
`home`, `heart`, `mail`, `tools`, `keyboard`, `cloud`, `flag`, `anchor`, `recycle`, `skull`,
`radiation`, `plus`, `arrow`, `up`, `down`, `clock`, `hourglass`, `scissors`, `plane`, `phone`,
`coffee`, `sun`, `snow`, `music`, `dot`, `diamond`, `none`. Or the full path to own picture, as `icon` of a quick-links program.

## Kubernetes cluster - `clusters.<name>`

| Key | Value | Rules |
|-----|-------|-------|
| `kubeconfig` | absolute path | Required. A file on this computer; network shares (`\\server\...`, `//server/...`) and relative paths are refused. Only read, never changed or copied. |
| `context` | context name | Optional; default = current-context of the file. Letters, digits and `. _ - : @ / + =`, up to 253. |
| `via` | machine name | Optional. A remote machine (not `local`) that can reach the API server; the program opens `ssh -D` to it and sends kubectl through it. The machine may itself use `jump`. |
| `mcp` | `"read"` or `"act"` | AI agent access through MCP; default none. Limited to the chosen namespaces. Set it only when the person asks. |
| `namespaces` | `{ "ns": ["filter", ...] }` | Optional. Without it: all pods of the cluster. With it: only these namespaces. |
| `label` | text | Menu title. |

Namespace names: lowercase letters, digits, `-`. Pod filters: lowercase letters, digits, `.`, `-`
and `*` (matches anything, the whole name must match). An empty list shows every pod of the
namespace. Several filters: a pod is shown if any matches. A malformed `namespaces` value shows
nothing (not everything).

Choosing filters: pod names are `<workload>-<hash>-<id>` and change on every deploy, so filter by
the workload: `shop-app-7d9f8c6b5-x2k4q` → `shop-app-*`; CronJob pods
`report-29949673-q8w2z` → `report-*`; StatefulSet `redis-0` → `redis-*`. `shop-*` covers all
workloads starting with `shop-`.

If the token may not list pods across all namespaces, `namespaces` is required (the menu says
"choose the namespaces in the cluster settings").

## Recipes

Machine behind a gateway:

```json
"machines": {
  "gw":  { "label": "Gateway", "host": "gw.example.com", "user": "admin", "identity": "work" },
  "db1": { "label": "Database", "host": "10.0.0.30", "user": "admin", "identity": "work", "jump": "gw" }
}
```

Internal web UI through a machine (one page): a forward tunnel. Whole internal site with its own
name and HTTPS: a socks tunnel with `url`.

```json
"tunnels": {
  "grafana": { "label": "Grafana", "port": 3001, "to": "127.0.0.1:3000", "path": "/" },
  "gitlab":  { "label": "GitLab", "type": "socks", "url": "https://gitlab.internal" }
}
```

VPN client on a machine, tunnel available only while it is up:

```json
"services": { "vpn": { "label": "WireGuard", "systemctl": "wg-quick@wg0", "iface": "wg0" } },
"tunnels":  { "admin": { "label": "Admin", "port": 8080, "to": "10.8.0.1:80", "path": "/", "requires": ["vpn"] } }
```

Cluster reachable only from a server in a VPN, two workloads of one namespace:

```json
"clusters": {
  "staging": {
    "label": "Staging",
    "kubeconfig": "C:/Users/me/.kube/staging.yaml",
    "via": "gw",
    "namespaces": { "shop": ["shop-app-*", "shop-queue-*"] }
  }
}
```
