# <img src="assets/icon.png" width="40" align="top" alt=""> Tray Remote Control

A tiny tray app that controls your remote Linux machines over plain SSH: see what is up, toggle
services, open tunnels in one click, manage Docker containers, jump into a terminal.

It lives in the system tray, takes about **3–4 MB of RAM**, is a **~700 KB executable** and
needs **nothing installed on the servers** — if you can `ssh` into a box, Tray Remote Control can manage it.

> Русская версия описания: [README.ru.md](README.ru.md)

## What it does

- **Tray icon** with the number of machines online; turns amber or red when something is wrong.
- **One menu entry per machine**: OS, CPU, memory, disk, uptime, address.
- **Services** (VPN clients, any systemd unit): current state and the action that makes sense now.
  State is read from the unit *and* from the network interface the service creates, so
  "connecting" is told apart from "connected".
- **Tunnels**: a port forward that opens a page in your browser, or a SOCKS proxy that launches a
  browser in a separate profile where all traffic goes through the machine.
- **Docker containers**: list, start / stop / restart, a shell inside the container, live logs.
- **This computer** is in the menu out of the box, no SSH involved: system facts and, if Docker is
  installed, your local containers. Works on Windows, Linux and macOS.
- **Files** of a remote machine in a built-in window: browse, open a file in your own editor
  and send the changes back (automatically, if you like), download, upload, rename, delete;
  drag files and whole folders out of the window or drop them into it. A container's mounted folders
  are one click away. Everything goes through the same SSH - no drivers, no extra programs.
- **Console** in the file window: your own shell on the machine, with your .bashrc/.zshrc,
  aliases and history, in a real terminal under the file list or filling the window; it and the
  file list follow each other from folder to folder.
- **Kubernetes clusters**: pods of a cluster right in the tray menu, grouped by namespace, with
  their state, readiness, restarts and age, live logs of any container, a console inside a
  container and its files in the same file window as for machines (`kubectl exec`; the image
  needs `sh`, and `tar` for whole folders). Show all pods or
  only chosen namespaces and pod name filters such as `my-app-*` (pod names change with every
  deploy, filters do not). A cluster can be reached through one of your machines (for example
  one inside a VPN). kubectl ships with the program; your kubeconfig is only read.
- **Jump hosts**: reach machines your computer cannot see directly through one that can.
- **Shutdown / reboot** with confirmation. If `sudo` needs a password, Tray Remote Control opens a terminal
  window and lets `sudo` ask for it — the app never sees or stores the password.
- **Notifications** when a machine goes away or comes back and when an action finishes.

## How it works

Tray Remote Control listens on nothing and opens no ports. Every N seconds it runs **one** command on each
machine through your system `ssh` client; that command prints system facts, interfaces, unit
states and (optionally) the container list. Actions are ordinary commands too: `systemctl`,
`docker`, or whatever you put into a service's `toggle`.

Everything from the configuration file that ends up on a command line is validated when the file
is loaded (names, hosts, ports, URLs, commands). From the machines' answers only container names
are ever used in commands, and they are checked against a strict pattern.

## Install

Download the archive for your system from [Releases](../../releases), unpack and run `tray-remote-control`.
Keep `tray-remote-control-settings` next to it: that is the settings window the tray menu opens.

- **Windows 10/11** — OpenSSH client is built in. The settings window uses the WebView2 runtime,
  which ships with Windows 11 and with Microsoft Edge on Windows 10.
- **Linux** — needs `ssh`, GTK 3 and an AppIndicator library (`libayatana-appindicator3`);
  the settings window additionally needs WebKitGTK (`libwebkit2gtk-4.1`).
  KDE, XFCE, Cinnamon and MATE show tray icons out of the box. **GNOME** needs the
  *AppIndicator and KStatusNotifierItem Support* extension (enabled by default on Ubuntu).
- **macOS** — unpack the archive and move *Tray Remote Control.app* to Applications; the icon
  appears in the menu bar, there is no Dock icon. The app is not signed with an Apple developer
  certificate, so macOS refuses the first launch: right-click the app and choose *Open*, or, on
  macOS 15 and later, *System Settings → Privacy & Security → Open Anyway*. One command does the
  same: `xattr -dr com.apple.quarantine "/Applications/Tray Remote Control.app"`.

Your key must log in **without prompts** (`ssh user@host` just works). A key with a passphrase has
to be loaded into `ssh-agent`.

## Configuration

Settings live in `tray-remote-control.json`. Tray Remote Control looks for it next to the executable first (portable mode),
then in the per-user config directory:

| System  | Path |
|---------|------|
| Windows | `%APPDATA%\TrayRemoteControl\tray-remote-control.json` |
| Linux   | `~/.config/tray-remote-control/tray-remote-control.json` |
| macOS   | `~/Library/Application Support/TrayRemoteControl/tray-remote-control.json` |

The file is created with a commented template on first start. *Settings…* in the menu opens the
settings window (a separate small program, so its memory is used only while it is open); saving
applies the changes at once. You can also edit the file by hand and choose *Reload settings*; set `"editor"` (or pick one in
the settings window) to open it in Sublime Text, VS Code or whatever you prefer instead of the
system default.
The interface is in English or Russian: the system language by default, or `"language": "en"` /
`"ru"` in the file (also in the settings window, *General*).
Lines starting with `//` are comments; the settings window does not keep them when it saves
(the previous file stays next to it as `tray-remote-control.json.bak`).
See [config.example.json](config.example.json) for a complete example.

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
        "wiki":  { "label": "Wiki", "type": "socks", "port": 1080, "url": "https://wiki.example.com" }
      }
    },
    "web1": { "host": "10.0.0.21", "user": "deploy", "jump": "dev" }
  }
}
```

### Machine

| Key | Meaning |
|-----|---------|
| `host`, `user` | required (not needed with `local`) |
| `local` | `true` - this computer: commands run right here, without SSH |
| `label` | name in the menu (defaults to the machine's key) |
| `port` | SSH port, 22 by default |
| `identity` | a name from `keys`, or a path to a private key; empty — let `ssh` choose |
| `jump` | key of another machine to connect through |
| `docker` | `true` to show and manage containers (the user must be in the `docker` group) |

### This computer

The computer Tray Remote Control runs on is always the first entry in the menu - nothing to configure. It shows
OS, CPU, memory, disk and uptime; the container list appears on its own when `docker` is found.

- Rename or tune it: add a machine with `"local": true`, e.g.
  `"here": { "label": "My laptop", "local": true, "docker": true }` (on Linux it can have
  `services` too).
- Containers on this computer get an *Open folder* submenu: the host folders mounted into the
  container open in Explorer, Finder or your file manager. Docker volumes and anything that
  lives inside the Docker Desktop virtual machine are not listed - they cannot be opened.
- Hide it: put `"local": false` at the top level, next to `refresh`.

### Command

Your own menu entries: a click opens a terminal on the machine and runs the command right away.
`sudo` asks for the password in that terminal - the app never sees it.

```jsonc
"commands": {
  "hosts": { "label": "Edit /etc/hosts", "run": "sudo vi /etc/hosts", "icon": "edit" },
  "top": "htop"                       // short form: the command is the label
}
```

`icon` is the sign in front of the entry: `terminal` (default), `edit`, `gear`, `play`, `stop`, `refresh`, `star`, `bolt`, `check`, `cross`, `warn`, `list`, `home`, `heart`, `mail`, `tools`, `keyboard`, `cloud`, `flag`, `anchor`, `recycle`, `skull`, `radiation`, `plus`, `arrow`, `up`, `down`, `clock`, `hourglass`, `scissors`, `plane`, `phone`, `coffee`, `sun`, `snow`, `music`, `dot`, `diamond`, `none`.

Quotes, `%` and curly braces are not allowed in a command. Works for this computer too.

### Service

| Key | Meaning |
|-----|---------|
| `systemctl` | systemd unit — tells whether the service is running |
| `iface` | network interface the service creates: missing — off, no address — connecting, has address — on |
| `toggle.on`, `toggle.off` | commands to switch it; default is `sudo systemctl start/stop <unit>` |
| `type` | shortcut instead of the keys above: `netbird`, `kerio`, `unit:NAME` or `unit:NAME:IFACE` |

At least one of `systemctl` / `iface` is required. Write `sudo` where it is needed, as you would
in a terminal: Tray Remote Control tries without a password first and opens a terminal prompt otherwise.
Commands may not contain quotes, `%` or backticks — put anything complex into a script on the
machine and call it.

If Tray Remote Control itself reaches the machine through the interface of a service, switching that service
off would lock you out — the confirmation says so explicitly.

### Tunnel

| Key | Meaning |
|-----|---------|
| `port` | local port (1024+), bound to `127.0.0.1` only |
| `to` | port forward: `host:port` as seen **from the machine** |
| `path` | page to open, e.g. `/admin`; `http://localhost:<port>` is added automatically |
| `https` | `true` if the far side speaks HTTPS |
| `type: "socks"` + `url` | SOCKS proxy instead of a forward; `url` is the real site address |
| `requires` | services that must be on, otherwise the entry is greyed out |
| `browser`, `profile` | optional: a specific browser executable / profile directory name |

### Kubernetes cluster

Clusters live under `"clusters"`, next to `"machines"`:

```jsonc
"clusters": {
  "staging": {
    "label": "Staging",
    "kubeconfig": "C:/Users/me/.kube/staging.yaml",
    "via": "dev",                                   // optional: reach the API through this machine
    "namespaces": {                                 // optional: without it, all pods are shown
      "market":   ["my-market-*", "my-market-toolbox-*"],
      "payments": []                                // empty list - every pod of the namespace
    }
  }
}
```

| Key | Meaning |
|-----|---------|
| `kubeconfig` | full path to the kubeconfig file; the program only reads it |
| `context` | context from the file; empty - the file's current context |
| `via` | a machine to reach the cluster through: Tray Remote Control opens `ssh -D` to it and points kubectl at that SOCKS proxy, nothing is installed on the machine |
| `namespaces` | namespaces to show, each with pod name filters (`*` matches anything) |

The settings window lists the namespaces of the cluster (*Test connection*) and suggests filters
from the pods that run now: `my-market-app-7d9f8-x2k4q` becomes `my-market-app-*`. Clusters send
no notifications: pods come and go with every deploy.

The bundled kubectl is a pinned release (see [packaging/kubectl.sha256](packaging/kubectl.sha256)),
checked by its SHA-256 when the release is built; it uses a cache folder of its own and leaves
`~/.kube` alone.

## Build

```sh
cargo build --release
```

Linux needs `libgtk-3-dev libxdo-dev libayatana-appindicator3-dev libwebkit2gtk-4.1-dev`. The [docker](docker) folder
has a ready build container (Linux and Windows targets) and `build.sh` drives it over SSH, so the
machine you edit on does not need Rust at all.

On a Mac, pack the result into an application:

```sh
packaging/macos/bundle.sh target/release 0.1.0 dist     # dist/Tray Remote Control.app
```

```sh
cargo test                      # config validation, answer parsing, menu logic
tray-remote-control --selftest tray-remote-control.json saved-answer.txt   # dumps the menu as text, no window, no network
tray-remote-control-settings --kube-check tray-remote-control.json staging report.txt  # read-only check of a cluster
```

`build.sh` and the release workflow put the pinned kubectl next to the program
(`packaging/fetch-kubectl.sh`).

## Status

Early release. Developed and tested on Windows 10; the macOS build has been run on a real Mac.
The Linux build compiles and passes the tests but has not been tried on a real desktop yet -
testers are welcome. The interface is in English and Russian.
Issues and pull requests are welcome.

## License

The `vendor/drag` folder holds third-party code (MIT OR Apache-2.0), see [vendor/README.md](vendor/README.md).

[MIT](LICENSE)
