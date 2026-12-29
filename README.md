# <img src="assets/icon.png" width="40" align="top" alt=""> Tray Remote Control

[![CI](https://github.com/sultanov-solutions/tray-remote-control/actions/workflows/ci.yml/badge.svg)](https://github.com/sultanov-solutions/tray-remote-control/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/sultanov-solutions/tray-remote-control)](https://github.com/sultanov-solutions/tray-remote-control/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/sultanov-solutions/tray-remote-control/total)](https://github.com/sultanov-solutions/tray-remote-control/releases)
![Platforms](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-informational)
[![License: MIT](https://img.shields.io/github/license/sultanov-solutions/tray-remote-control)](LICENSE)

A tray app that manages Linux machines over plain SSH and Kubernetes clusters through a bundled
kubectl: state at a glance, services, tunnels, Docker containers, pods, files and terminals.

Nothing is installed on the machines or in the clusters. The program listens on no port. The
Windows tray executable is about 1 MB.

> Русская версия: [README.ru.md](README.ru.md) · Working with the program through an AI agent:
> [packaging/agent/AGENTS.md](packaging/agent/AGENTS.md) · Developing it: [AGENTS.md](AGENTS.md)

![Tray Remote Control](assets/social-preview.png)

## Features

| Area | What you get |
|------|--------------|
| Tray icon | The number of machines online. Amber when some are unreachable, red when none answer. |
| Machine menu | OS, CPU, memory, disk, uptime, address; shutdown and reboot with confirmation. |
| Services | Any systemd unit (VPN clients and the like): its state and the action that makes sense now. With `iface`, "connecting" is told apart from "connected" by the network interface. In the settings window, "Get from the machine" lists the machine's services and interfaces as suggestions (a VPN's interface exists only while the VPN is on). |
| Tunnels | A port forward that opens a page in the browser, or a SOCKS proxy that starts a browser in a separate profile where all traffic goes through the machine. |
| Quick links | Sites of the machines and programs of this computer (with their icons) right in the tray menu, in your order and in groups. |
| Docker | Containers of a machine: start, stop, restart, a shell inside, live logs, the container's mounted folders. |
| This computer | Always in the menu, no SSH: system facts and local Docker containers. |
| Commands | Your own menu items: a terminal opens on the machine and runs the command. |
| Jump hosts | Machines this computer cannot reach are reached through one that can (`jump`). |
| Files | A file window for a machine or a pod: browse, open in your editor and send changes back, download, upload, rename, delete, whole folders, drag and drop in both directions, transfer progress. |
| Console | A terminal inside the file window running your own shell with your startup files; it and the file list follow each other from folder to folder. |
| Screen | *Screen…* on a Linux machine with a desktop: its real screen, mouse and keyboard in a window, over the same ssh, no open ports. X11 needs `x11vnc` on the machine, KDE Plasma on Wayland needs `krfb` (KDE asks for permission on the machine once); with nobody logged in you choose a separate desktop (KDE Plasma through `krfb`, others through TigerVNC). If a package is missing, the window offers to install it. Right Ctrl - key capture (Windows), right Ctrl+F - full screen. GNOME and other Wayland desktops are not supported yet. |
| Kubernetes | Pods by namespace with state, readiness, restarts, age and node; live logs; a console in a container; the container's files. All pods or chosen namespaces with pod name filters. A cluster can be reached through a machine. |
| AI agents | An MCP server: agents (Claude Code and others) do the same through tools, only where you allowed it; every call is logged. |
| Updates | A new release appears in the menu; one click downloads it, checks its SHA-256 and replaces the program in a couple of seconds. |
| Languages | English and Russian, the system language by default. |

## Screenshots

| | |
|---|---|
| ![](docs/screenshots/files-console.png) | ![](docs/screenshots/files-transfer.png) |
| File window with the console | Transfer progress |
| ![](docs/screenshots/settings-machine.png) | ![](docs/screenshots/settings-cluster.png) |
| Machine settings | Kubernetes cluster: namespaces and pod filters |

## Install

On Windows also through a package manager (the same archive, still portable):

```pwsh
scoop bucket add sultanov https://github.com/sultanov-solutions/scoop-bucket
scoop install sultanov/tray-remote-control
```

`winget install SultanovSolutions.TrayRemoteControl` works once the package is accepted into the
winget catalog. Settings stay in `%APPDATA%\TrayRemoteControl` and survive updates.

Or download the archive for your system from [Releases](../../releases) and unpack it. Keep all files
of the archive together.

| System | Run | Needs |
|--------|-----|-------|
| Windows 10/11 | `tray-remote-control.exe` | The built-in OpenSSH client. The settings and file windows use WebView2 (part of Windows 11 and of Microsoft Edge on Windows 10). |
| Linux | `tray-remote-control` | `ssh`, GTK 3, `libayatana-appindicator3`, `libwebkit2gtk-4.1`, `xdg-open`; `zenity` or `kdialog` for confirmations (without them confirmed actions are not performed); a terminal: `x-terminal-emulator`, `gnome-terminal`, `konsole`, `xfce4-terminal`, `kitty` or `xterm` (or your own in `terminal`). On GNOME the *AppIndicator and KStatusNotifierItem Support* extension (enabled on Ubuntu). |
| macOS | *Tray Remote Control.app* (move it to Applications) | The icon is in the menu bar. The app has an ad-hoc signature: allow the first launch with right click → *Open*, or *System Settings → Privacy & Security → Open Anyway*, or `xattr -dr com.apple.quarantine "/Applications/Tray Remote Control.app"`. |

The archive contains:

- `tray-remote-control` - the tray icon.
- `tray-remote-control-settings` - the settings window and the file window; the tray starts it.
- `kubectl` - the Kubernetes client used for clusters (version pinned in [packaging/kubectl.sha256](packaging/kubectl.sha256)).
- `AGENTS.md` and `skills/` - instructions for AI agents that set the program up for you.

SSH logins must work without prompts (`ssh user@host` just works); password login is not
supported. A key with a passphrase has to be loaded into `ssh-agent`.

## How it works

- Every `refresh` seconds the tray runs one command per machine through the system `ssh`. The
  command prints system facts, interfaces, unit states and, if enabled, the container list.
- Actions are ordinary commands too: `systemctl`, `docker`, or what a service's `toggle` says.
  `sudo` is tried without a password first (`sudo -n`). If a password is needed, a terminal
  window opens and `sudo` asks for it there; the program never sees it.
- After an action the machine is polled every 3 seconds for a minute.
- Every machine gets an entry `trc-<name>` in a generated ssh config file, used instead of
  `~/.ssh/config` (so `host` is a real address or DNS name, not an alias from that file; keys and
  `known_hosts` work as usual). A new host key is accepted on first contact; a changed one is an
  error. Addresses, ports, users and keys live only in that file, so command lines carry nothing
  but the entry name.
- Clusters are polled with `kubectl get pods -o json` on the same schedule. The kubeconfig is
  only read. kubectl keeps its cache in the program's cache folder (next to the generated ssh
  config), not in `~/.kube`.
- Every value from the settings that reaches a command line is validated when the file is
  loaded. Names that come from machines or clusters (containers, pods, files) are checked before
  they are used in a command or as a local path.

## Settings

`tray-remote-control.json` is read from the folder of the program first (portable mode), then
from the user folder:

| System  | Path |
|---------|------|
| Windows | `%APPDATA%\TrayRemoteControl\tray-remote-control.json` |
| Linux   | `~/.config/tray-remote-control/tray-remote-control.json` |
| macOS   | `~/Library/Application Support/TrayRemoteControl/tray-remote-control.json` |

- The file is created with a commented template on first start.
- *Settings ▸ Configuration…* in the tray menu opens the settings window. The *Settings* submenu also holds
  *Connect a device…*, *Agent access (MCP)*, *Agent log…*, *Open the program folder* (where the
  program itself is), *Open the settings file* (in the editor from `"editor"` or the system one), *Start with the system* and *Notifications* (off: background messages - a machine lost or back, a tunnel closed, a command done - stay quiet; errors of what you just clicked still show). *Save* (Ctrl+S) writes the file and
  keeps the window open; the tray applies the change at once.
- The file can be edited by hand: the tray notices the change by itself within a few seconds. Lines starting with `//` are comments (the settings window does not keep them; the previous
  file stays next to it as `.bak`).
- A file with a syntax error is not applied (the settings loaded before stay in use); the menu
  shows the line and column.
- Problems in single entries (a bad port, an unknown key) are listed at the top of the menu, the
  first eight of them; the rest of the file still works.

Complete example: [config.example.json](config.example.json).

```json
{
  "refresh": 30,
  "keys": { "work": "~/.ssh/id_ed25519" },
  "machines": {
    "dev": {
      "label": "Dev server",
      "host": "10.0.0.15",
      "user": "admin",
      "identity": "work",
      "docker": true,
      "services": {
        "vpn":  { "label": "WireGuard", "systemctl": "wg-quick@wg0", "iface": "wg0" },
        "mesh": { "label": "NetBird", "systemctl": "netbird", "iface": "wt0",
                  "toggle": { "on": "netbird up", "off": "netbird down" } }
      },
      "tunnels": {
        "admin": { "label": "Admin panel", "port": 8080, "to": "10.0.5.1:80", "path": "/admin", "requires": ["vpn"] },
        "wiki":  { "label": "Wiki", "type": "socks", "url": "https://wiki.example.com" }
      },
      "commands": { "hosts": { "label": "Edit /etc/hosts", "run": "sudo vi /etc/hosts", "icon": "edit" } }
    },
    "web1": { "host": "10.0.0.21", "user": "deploy", "jump": "dev" }
  },
  "clusters": {
    "staging": { "label": "Staging", "kubeconfig": "C:/Users/me/.kube/staging.yaml", "via": "dev" }
  }
}
```

### General

| Key | Meaning |
|-----|---------|
| `refresh` | Polling interval, seconds, 10-600 (default 30). A machine behind a jump host that does not answer is tried less often, up to once in 5 minutes. |
| `language` | `auto` (default), a language code (`en`, `ru`, or the code of a file you added to `lang/`, see [Texts and translations](#texts-and-translations)). |
| `browser` | Full path to the browser for SOCKS tunnels; empty - Chrome, Edge, Brave or Firefox, whichever is found first. |
| `editor` | Full path to the editor program (no arguments) for the settings file and for files opened from the file window; empty - Notepad on Windows, TextEdit on macOS, `xdg-open` on Linux. |
| `terminal` | Full path to the terminal program for SSH terminals, menu commands and pod consoles, e.g. `C:/Users/me/AppData/Local/Microsoft/WindowsApps/wt.exe` (or just `wt.exe`), `/Applications/WezTerm.app`; empty - the system terminal (`cmd.exe` window on Windows, which opens in Windows Terminal if Windows is set to it; Terminal on macOS; the first one found on Linux). Known by name: Windows Terminal, ConEmu, Cmder, MobaXterm, WezTerm, Alacritty, kitty, foot, Ghostty, iTerm2, GNOME Terminal, Ptyxis, GNOME Console, Konsole, Xfce Terminal, MATE Terminal, Terminator, Tilix, LXTerminal, QTerminal, Rio, xterm; any other gets `-e <command>`. SSH clients (PuTTY, KiTTY) are not terminals and cannot be used. |
| `terminal_tabs` | `machine` (default) - a window per machine with its terminals as tabs (Windows Terminal by window name, WezTerm by an instance per machine, iTerm2); `one` - all tabs in one window; `off` - every terminal in its own window. A terminal that cannot do it opens what it can. |
| `terminal_args` | Extra arguments for the terminal, added to the known ones: `["-w", "new"]`, `["--profile", "Ubuntu"]`; a key of yours replaces ours with the same key. With `"{command}"` (or `"{command_line}"`, the command as one string) the list is the whole set instead, for a terminal the program does not know: `["--title", "{title}", "-e", "{command}"]`. No quotes or `%`. |
| `keys` | Named SSH private keys: `"name": "path"`. |
| `local` | `false` removes "This computer" from the menu (also when it has its own entry). |
| `updates` | `false` - do not check for new versions once a day; `"nightly"` - take nightly builds instead of releases (see [Updates](#updates)). |
| `quick` | *Quick links* right in the tray menu under the summary line (not in a submenu), in this order: `["machine/site", ...]` - sites through a proxy, shown as *Site · Machine* and opened the same way as in the machine's submenu. In the settings window: *Show in Quick links* on the site, and drag them in the *Quick links* section. |
| `quick`: programs | Programs of this computer are entries of the same `quick` list, between the sites in any order: `["dev/wiki", {"label": "HeidiSQL", "path": "C:/Program Files/HeidiSQL/heidisql.exe"}]`. A click starts the program. `path`: an .exe or a shortcut on Windows, an .app on macOS, an executable or a .desktop file on Linux. `label` is optional (empty: the file name). `args`: launch parameters as one line, as on the command line: `"args": "-d=\"Server\""` (on Windows only for an .exe; a shortcut keeps its parameters in its properties). `tunnels`: forwards to open first, as `["machine/tunnel", ...]`: a click opens those that are closed (without a browser) and starts the program once they are up; if one does not open, the program is not started and a message says why. Optional; the tunnels stay open after the program exits. The menu icon is taken from the program on Windows and macOS; `icon` sets your own: a picture (.ico, .png, .svg) or a file with icons (.exe, .dll, .icl, .lnk, .icns, .app); a number after a comma picks an icon in it, as Windows writes it: `C:/Windows/System32/shell32.dll,4`. Not sent to the phone. In the settings window: *+* in the *Quick links* section; sites and programs are dragged there together. A separate `"programs": [...]` list (nightly builds before 0.10) is still read and goes after the other links; the settings window moves it into `quick`. |
| `quick`: groups | Like machines: `"group"` puts a link into a submenu of that name; links without a group stay right in the menu, before the groups. A program takes `"group"` next to `"path"`, a site is written as `{"site": "dev/wiki", "group": "Docs"}`. In the settings window: the *Group* field, or drag links between the group headings (a heading drags its whole group). |

### Machine (`machines.<name>`)

The name is Latin letters, digits, `.`, `_`, `-` (up to 63 characters).

| Key | Meaning |
|-----|---------|
| `host`, `user` | Required for a remote machine. `host`: letters, digits, `.`, `-` (IPv4 or a DNS name; IPv6 literals are not accepted). |
| `label` | Name in the menu; default - the machine's name. |
| `group` | Group: the machine is shown in a submenu with this name (machines without a group stay at the top). The order of machines in the file is the order in the menu; in the settings window drag machines to reorder or regroup them, and a group by its title to move it whole. |
| `port` | SSH port, default 22. |
| `identity` | A name from `keys` or a path to a private key; empty - ssh chooses. |
| `jump` | Name of another machine to connect through. That machine must be reachable directly. |
| `docker` | `true` - show and manage the machine's Docker containers (the user must be allowed to run `docker`). |
| `prod` | `true` - a production machine: *· PROD* next to its name in the menu; restart, stop, shutdown, turning a service off, deleting files, and also turning a service on, starting a container and menu commands ask in a warning window that names the machine first, with *No* as the default (in the file window Enter does not confirm a deletion). |
| `local` | `true` - this computer: commands run here without SSH (replaces the built-in "This computer" entry). |
| `mcp` | AI agent access: `read` or `act`; default none. See [AI agents](#ai-agents-mcp). |
| `services`, `tunnels`, `commands` | See below. Their order in the file is the order in the menu; in the settings window drag them inside the machine to reorder. `"group"` on a service, tunnel or command puts it into a submenu of the machine menu; one group can hold all three kinds (in the settings window: the *Group* field, or drag onto a group heading). `"groups": ["...", ...]` on the machine sets the order of these groups (others follow); in the settings window drag a group folder onto another one. |

### Service (`services.<name>`)

| Key | Meaning |
|-----|---------|
| `systemctl` | systemd unit whose state is shown. |
| `iface` | Network interface the service creates. While the unit runs: interface without an address - connecting, with an address - on, missing - connecting (off for services with `toggle` commands). |
| `toggle.on`, `toggle.off` | Commands that switch it; default `sudo systemctl start/stop <unit>`. |
| `type` | Instead of the keys above: `unit:NAME` or `unit:NAME:IFACE`. |

At least one of `systemctl` and `iface` is required. A unit that does not run means off. Write
`sudo` where needed, as in a terminal.
Commands may not contain quotes, `%` or backticks: put anything complex into a script on the
machine and call the script. If the program reaches the machine through the interface of a
service, the confirmation for switching it off says that the connection will be lost.

### Tunnel (`tunnels.<name>`)

| Key | Meaning |
|-----|---------|
| `port` | Local port, 1024-65535, bound to `127.0.0.1`. Required for a forward. For a SOCKS site it is optional: the port of the machine's proxy (from its first site); without it the machine gets its own port from 10800-10999 on first use and keeps it. |
| `to` | Port forward: `host:port` as the machine sees it. |
| `path` | Page to open, e.g. `/admin`. |
| `https` | `true` - open `https://localhost:<port>`. |
| `page` | `false` - only open the port, no browser (a database rather than a site); the notification shows `127.0.0.1:<port>`. |
| `type: "socks"` + `url` | SOCKS proxy instead of a forward; `url` is the real address of the site. |
| `requires` | Services that must be on; until then the item is greyed out. |
| `browser`, `profile` | A browser and a profile folder name for this tunnel only. |

A forward opens the page in the default browser (or the tunnel's `browser`). Clicking an open
forward closes it. A port that is busy is reported when the tunnel is opened.

All SOCKS sites of a machine (and the Kubernetes clusters that go through it) share one proxy. The
machine's menu has a "Proxy: on / off" item to turn it on or off; clicking a site starts the proxy
if needed and opens the browser with a profile of this machine (its own folder under `browsers` in the program's service folder, so passwords, logins and extensions survive a reboot; your usual browser is not touched) that
sends everything, names included, through it. If the proxy restarts on another port, close the
browser window of that server and open it again.

Each machine's proxy keeps one port (the site's `port`, or the one it got on first use, remembered in
`proxy-ports.json` in the program's service folder), so the address can go into other programs: while
the proxy is on, the top of the machine's menu has *📋 Proxy: socks5://127.0.0.1:port* to copy it. If
that port is busy, the proxy starts on another one, keeps it from then on and a notification says so.

Site items show the site's icon (fetched once through the proxy, refreshed every few days, stored in
the program's service folder); a site without one gets a globe.

### Command (`commands.<name>`)

```jsonc
"commands": {
  "hosts": { "label": "Edit /etc/hosts", "run": "sudo vi /etc/hosts", "icon": "edit" },
  "top": "htop"                       // short form: the command is also the label
}
```

The item opens a terminal on the machine and runs the command; `sudo` asks for its password there.
Up to 300 characters; not allowed: quotes (`"` `'`), `%`, backticks, `{`, `}`, a trailing `\`. For
"This computer" on Windows the command runs in `cmd.exe`. `icon`: `terminal` (default), `edit`, `gear`, `play`, `stop`,
`refresh`, `star`, `bolt`, `check`, `cross`, `warn`, `list`, `home`, `heart`, `mail`, `tools`,
`keyboard`, `cloud`, `flag`, `anchor`, `recycle`, `skull`, `radiation`, `plus`, `arrow`, `up`,
`down`, `clock`, `hourglass`, `scissors`, `plane`, `phone`, `coffee`, `sun`, `snow`, `music`,
`dot`, `diamond`, `none`. Instead of a sign, `icon` can be the full path to your own picture (.ico, .png, .svg) or a file with icons (.exe, .dll, .lnk, .icns, .app), as for a quick-links program; services take the same `icon`, and their state dot goes into the corner of the picture.

### This computer

The first menu entry, without configuration: OS, CPU, memory, disk, uptime and, when `docker` is
found, local containers (on macOS it is also looked for in `/usr/local/bin`, `/opt/homebrew/bin` and
`~/.docker/bin`, which a program started from Finder or at login does not get in its `PATH`). Containers get an *Open folder* submenu with the folders of this computer
mounted into them. It has no file window, SSH terminal, shutdown or tunnels. To rename or
configure it (and to give agents MCP access), use the fixed "This computer" entry in the settings window,
or write `"machines": { "local": { "local": true, "mcp": "read" } }` (services work there except on Windows); to hide
it, untick "Show in the menu" there or set `"local": false` at the top level.

### Kubernetes cluster (`clusters.<name>`)

```jsonc
"clusters": {
  "staging": {
    "label": "Staging",
    "kubeconfig": "C:/Users/me/.kube/staging.yaml",
    "context": "admin@staging",
    "via": "dev",
    "namespaces": {
      "market":   ["shop-*", "shop-toolbox-*"],
      "payments": []
    }
  }
}
```

| Key | Meaning |
|-----|---------|
| `kubeconfig` | Full path to a kubeconfig file on this computer (network shares are refused). Read only. |
| `context` | Context from that file; empty - the file's current context. |
| `via` | A machine to reach the API server through. The program opens `ssh -D` to it and sends kubectl through that SOCKS proxy. |
| `mcp` | AI agent access: `read` or `act`; default none. |
| `namespaces` | Without it all pods are shown. With it - only these namespaces; each has a list of pod name filters (`*` matches anything), an empty list shows every pod of the namespace. |

Pod names change with every deploy; filters such as `shop-toolbox-*` keep matching the new pods.
In the settings window *Test connection* lists the namespaces of the cluster (with a quick search)
and *Suggest filters from the pods* turns the running pods into filters (`shop-app-7d9f8-x2k4q`
becomes `shop-app-*`). Clusters send no notifications.

Each pod in the menu has:

| Item | What it does |
|------|--------------|
| *Console in pod* | A terminal window with `kubectl exec -it` into the container: bash if the image has it, otherwise sh. `TERM` is set; where the image has no colours of its own, a coloured prompt and coloured `ls`/`grep` are added. |
| *Pod files…* | The file window working inside the container through `kubectl exec`; it starts in the container's working directory. |
| *Show logs* | A terminal window with `kubectl logs -f` (last 500 lines). |

A pod with several containers asks which one. The console and the files are available while the
pod is Running (or NotReady) and need `sh` in the image; whole folders need `tar`. Logs are always
available. A cluster answer with more than 3000 pods is cut, with a warning in the menu.

## Phone

*Settings ▸ Connect a device…* opens a window with a QR code and a one-time code like `K7Q2-9MXP`. In the
Android app: *Settings → Import from computer*, scan the QR, type the code.

- Sent: the saved settings file as it is (it holds no secrets), and the SHA-256 fingerprints of the host keys
  your computer already trusts for the machines in it (read from `known_hosts` with `ssh-keygen -F`; the
  program never connects to a machine for this), the tray version and the time.
- Never sent: private keys, passwords, kubeconfig contents, agent settings.
- The QR is encrypted with the code (Argon2id + AES-256-GCM); a photo of the QR is useless without it. The
  code is valid for 15 minutes and is forgotten when the window closes; *New code* makes another.
- No network is used: the transfer is the camera. If the settings are too big for one QR, *Save to file*
  writes `trc-settings.trcpair`, which the phone imports with the same code.

## Updates

Once a day the tray asks GitHub for the latest release (one small request through the system
`curl`; turn it off with `"updates": false` or in *Settings → General*). A newer version
appears in the menu as *Help → Update to X.Y.Z…* (the *Help* item says so too); *Help → Check for updates* asks right away. Nothing is
downloaded until you confirm.

**Nightly builds.** Every change on `main` that passes CI is built into the pre-release
[`nightly`](https://github.com/sultanov-solutions/tray-remote-control/releases/tag/nightly), which
replaces the previous one. With `"updates": "nightly"` the program offers it whenever its commit
differs from the installed one; the menu item *Check the nightly build (X.Y.Z+commit)* shows
which one is installed. These builds are for checking before a release and may be broken. Remove
the key to go back to releases: the program moves on with the next release.

After you confirm, a separate update process downloads the archive for your system, checks it
against the release's `.sha256` file and only then lets the tray close. It replaces the program
files, keeps the previous ones in the `.trc-previous` folder next to the program and starts the
tray again - the icon is gone for a second or two. If anything fails, the previous files are put
back and the previous version starts. Only the program's own files are replaced: settings, logs and
other files in the same folder are not touched (in a shared folder such as `~/bin` only the
executables and kubectl are replaced). The update log is `update/update.log` in the program's cache folder.

## Texts and translations

Every text of the program is a key in `lang/ru.json` and `lang/en.json`, which are built in and also
shipped in the `lang` folder next to the program (inside `Tray Remote Control.app/Contents/Resources/lang`
on macOS). Edit a text in `lang/<code>.json` there, then restart the program - no rebuild;
keys that are missing from a file keep the built-in text. A new `lang/<code>.json` (`de.json`,
`pt-BR.json`, a name key `lang.name` gives the entry in the language list) adds a language; its
missing keys fall back to English. Send changes as a pull request to `lang/` in the repository (texts shared with the Android app - settings, files, clusters, ssh - are in `lang/` of [trc-core](https://github.com/sultanov-solutions/trc-core)).
Local edits live in the program folder and are replaced by the next update.

## AI agents (MCP)

AI agents (Claude Code, Claude Desktop, Cursor and other MCP clients) can do through the program
what you do in its menu: look at machines and clusters, read logs and files, run commands,
restart containers, run a command in a pod. The agent client starts
`tray-remote-control-settings --mcp` and talks to it over stdin/stdout; no port is opened.

Access is granted in three layers:

1. **Master switch** - *Settings ▸ Agent access (MCP)* in the tray menu (and in *Settings → General*). Off by
   default. While it is off every call is refused; switching it off works immediately, also in the
   middle of an agent's session.
2. **Per machine and per cluster** - *Agent access (MCP)* in their settings (`"mcp"` in the file):
   none (default; the agent does not even see it), `read`, or `act`. For a cluster with chosen
   namespaces, only those namespaces are available.
3. **Never available** - tools for shutdown or reboot, commands on this computer, the keys and
   kubeconfig files of this computer, `sudo` with a password.

On a remote machine `read` can return any file its SSH user can read, and `act` can run anything
that user can (`sudo -n` included) - open to agents only what you would let them touch. The switch
is turned on for one settings file: an agent client started with another settings file finds it
off. The model holds against agents that cannot write files on this computer themselves; an agent
with its own local file access could edit the settings.

Every call is written to the agent log: *Agent log…* in the tray menu (time, tool, target,
command, result).

| Tool | Level | Does |
|------|-------|------|
| `list_targets` | read | Machines and clusters open to agents, with their level |
| `machine_status` | read | OS, CPU, memory, disk, uptime, services, containers |
| `list_dir`, `read_file` | read | Folders and text files on a machine (up to 1 MB) |
| `container_logs` | read | Last lines of a Docker container's log |
| `cluster_pods` | read | Pods with status, readiness, restarts, age |
| `cluster_workloads` | read | Deployments, StatefulSets, DaemonSets: replicas, images, `rollout_complete` |
| `pod_logs` | read | Last lines of a pod's log; the pod may be given as a filter (`shop-app-*`) |
| `cluster_events` | read | Recent events of a namespace |
| `run_command` | act | A shell command on a machine, e.g. `cd /srv/app && php artisan migrate --force` |
| `write_file` | act | Write a text file on a machine |
| `container_action` | act | Start, stop, restart a container |
| `service_action` | act | Turn a configured service on or off (not the one the connection goes through) |
| `pod_exec` | act | A shell command in a running pod |

Connect a client (use the full path of `tray-remote-control-settings`; on macOS
`/Applications/Tray Remote Control.app/Contents/MacOS/tray-remote-control-settings`):

```sh
# Claude Code
claude mcp add --scope user tray-remote-control -- "C:\Tools\TrayRemoteControl\tray-remote-control-settings.exe" --mcp
```

```json
// Claude Desktop (claude_desktop_config.json), Cursor (~/.cursor/mcp.json) and most other clients
{ "mcpServers": { "tray-remote-control": { "command": "C:\\Tools\\TrayRemoteControl\\tray-remote-control-settings.exe", "args": ["--mcp"] } } }
```

Or let the agent do it: start it in the program's folder and say "connect". `AGENTS.md` there
(`CLAUDE.md`, `GEMINI.md` and `QWEN.md` point to it) tells it how for Claude Code, Codex, Gemini CLI,
Qwen Code, opencode, Cursor, VS Code and other clients.

The MCP process uses the same settings file as the tray and reads it on every call; the tray
itself does not need to run.

## File window

*Open files…* in a machine's menu or *Pod files…* in a pod's menu.

- Places on the left: home (or the container's working folder), `/`, `/etc`, `/var/log`, `/tmp`,
  `/opt`, `/var/www` - only those that exist on that machine - and recently visited folders.
- Views: details, list, tiles; sorting by column; a filter by type and date; hidden files (shown by
  default) on or off.
- *Open* downloads a copy and opens it in the system program or in `editor`. When the copy
  changes, the window offers to send it back; *Auto-send* sends without asking. Shortcuts,
  scripts and executables are opened in the editor, never run.
- Download and upload files and whole folders; drag them out of the window or drop them into it.
  A progress bar shows bytes, speed and time left.
- Delete asks first; for a folder it says how many items and how much space. Top-level folders of
  a machine are never deleted whole.
- *Console* (Ctrl+\`) opens a terminal under the list. Ctrl+O fills the window with it; full-screen
  programs (vim, htop, mc) fill it by themselves. Ctrl+Enter puts the selected names on the
  command line. Ctrl+Shift+C copies, Ctrl+V pastes.

| Key | Action |
|-----|--------|
| Enter | Open |
| Backspace, Alt+↑ | Up one level |
| Alt+← / Alt+→ | Back / forward |
| F2 | Rename |
| Delete | Delete |
| F5 | Refresh |
| Arrows, Home, End, PageUp/PageDown, Shift | Move and select |
| Ctrl+A | Select all |
| Ctrl+C | Copy the path of the selection |
| Ctrl+L | Type a path |
| Ctrl+F | Search in folder (filters by name) |
| Esc | Clear the selection |

## Build

```sh
cargo build --release
cargo test
```

Linux needs `libgtk-3-dev libxdo-dev libayatana-appindicator3-dev libwebkit2gtk-4.1-dev`.
[docker/](docker) holds a build container for Linux and Windows targets; `build.sh user@host
[windows|linux|test|check]` runs it over SSH and puts the results and the pinned kubectl
(`packaging/fetch-kubectl.sh`) into `dist/`. On a Mac, `packaging/macos/bundle.sh target/release
<version> <out>` makes the application bundle. Development notes: [AGENTS.md](AGENTS.md).

Checks without a window:

```sh
tray-remote-control --selftest settings.json saved-answer.txt        # the menu for a saved machine answer, no network
tray-remote-control --selftest-remote settings.json menu.txt         # polls the first remote machine and the clusters
tray-remote-control --selftest-local report.txt                      # polls this computer
tray-remote-control-settings --kube-check settings.json <cluster> report.txt   # read-only cluster check
```

## License

[MIT](LICENSE). Third-party parts: `vendor/drag` (MIT OR Apache-2.0), xterm.js (MIT) and the Inter font (OFL-1.1, `ui/vendor/LICENSE-Inter`) in
`ui/vendor`, [noVNC](https://github.com/novnc/noVNC) (MPL-2.0), kubectl (Apache-2.0, `vendor/LICENSE-kubectl`); see [vendor/README.md](vendor/README.md).
