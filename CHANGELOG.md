# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- *Screen…* in the menu of a Linux machine that has a desktop: a window with its picture, mouse and keyboard, over the same ssh, with no open ports on either side. It shows the machine's real screen: an X11 session (needs `x11vnc` on the machine) or KDE Plasma on Wayland (needs `krfb`; KDE asks for permission on the machine once). If nobody is logged in, or if you ask for it, it opens a separate desktop that keeps running after the window is closed: with several installed you choose which one (KDE Plasma on Wayland needs `krfb`, the others TigerVNC). When the real screen cannot be shown, the window says why; a missing package is installed with the *Install* button, which opens a terminal on the machine. Right Ctrl is the host key: on Windows it turns capturing of Win, Alt+Tab and the like on and off; with F - full screen. Other Wayland desktops (GNOME and the rest) cannot be shown yet, nor can KDE where `libvncserver` is built without systemd (Debian 12).

- A forward tunnel with `"page": false` (checkbox *Open the page* in the settings window) only opens the port, without a browser: for a database rather than a site.
- A quick-links program can name tunnels to open first (`"tunnels": ["machine/tunnel"]`, *Tunnels before start* in the settings window): a click opens them without a browser and starts the program once they are up; if one fails, the program is not started and a message says why.

- When a machine's host key changes (machine reinstalled or rebuilt), the tray asks once, showing the new fingerprint: *Yes* removes the old key from `known_hosts` and connects again; *No* leaves everything as it was. Before, the machine just stayed unreachable until the user edited `known_hosts` by hand.

- The console in the file window copies: Ctrl+C with a selection copies it (without one it still interrupts the program), right-click gives *Copy*, *Copy all console text* and *Select all*. In a program that takes the mouse (Claude Code, mc, htop) select with Shift held (Option on macOS), or use *Copy all console text*.

- A machine can be paused when you do not use it for now: *Turn polling off* in its menu, or *Poll the machine* in the settings window (`"paused": true`). It is not polled at all (no connection is kept), stays grey and does not count in the menu summary or the tray badge; *Turn polling on* in its menu brings it back.

### Changed

- A cluster turns red only when a network failure (*the API server is not answering*, *could not reach the cluster*) repeats on an immediate second try: a VPN reconnecting or a stalled SSH connection no longer blinks the dot red between polls.
- A machine behind a jump host that does not answer is tried less and less often, up to once in 5 minutes (so are clusters reached through it): every try is a login on the jump host, and a few dead machines filled its log with hundreds of them. *Refresh now* tries at once; when the jump host or the machine comes back, the usual interval returns.

### Fixed

- Linux: machines and clusters were polled only when something else woke the tray (a click, a system event); now they are polled on schedule.

## [0.13.0] - 2026-12-19

A switch for notifications; quick-links programs start with your own launch parameters.

### Added

- *Settings ▸ Notifications* in the tray menu turns background notifications off (machine lost or back online, tunnel closed, command finished); errors of an action you just clicked still show.
- Quick-links programs take launch parameters (`args`, field *Launch parameters* in the settings window), e.g. HeidiSQL opening a saved session: `-d="Server"`. A path written with quotes and parameters in the program field now gets a clear hint.

## [0.12.0] - 2026-12-15

Inside a machine: groups as submenus, your own order, your own pictures for services and commands; the settings list is a tree.

### Added

- The settings window sorts inside a machine: services, tunnels and commands are dragged to a new place in their list, and the menu follows that order.
- Services and commands take your own picture in the menu: `"icon"` is a sign name, as before for commands, or the full path to a picture (.ico, .png, .svg) or a file with icons (.exe, .dll, .lnk, .icns, .app), like the icon of a quick-links program. A service keeps its state dot in the corner of the picture. In the settings window: *Menu icon* and *Own picture* on the service and the command.
- The list on the left of the settings window is a tree: connecting lines, *+*/*−* boxes, an icon for each kind (group folder, machine, service, tunnel, proxy, command, key, cluster); sections and groups fold.
- Groups inside a machine: `"group"` on a service, tunnel or command makes a submenu in the machine menu, and one group can hold all three kinds. In the settings window: the *Group* field, group headings inside the machine, and dragging onto a heading or a row of another group. Groups are reordered by dragging their folders; the order is kept in `"groups": [...]` of the machine.

## [0.11.0] - 2026-12-14

Terminals open in the program you choose, with a window and tabs per machine; production machines ask before risky actions; the connection IP is one click away.

### Added

- The machine menu offers *📋 IP: address* to copy the address the connection came to: the machine's own address, and with `jump` the one the intermediate machine reaches it by.
- `"prod": true` marks a production machine: *· PROD* next to its name in the menu, and every risky action on it (restart, stop, shutdown, turning a service off, deleting files - and also turning a service on, starting a container, menu commands) asks in a warning window that names the machine first, with *No* as the default. In the settings window: *Production machine* on the machine.
- `terminal`: SSH terminals, menu commands and pod consoles open in your terminal program instead of the system one. Known by name: Windows Terminal, ConEmu, Cmder, MobaXterm, WezTerm, Alacritty, kitty, foot, Ghostty, iTerm2, GNOME Terminal, Ptyxis, GNOME Console, Konsole, Xfce and MATE Terminal, Terminator, Tilix, LXTerminal, QTerminal, Rio, xterm. `terminal_tabs`: a window per machine with its terminals as tabs (Windows Terminal, WezTerm, iTerm2), all in one window, or a window each. `terminal_args` add your own arguments; your key replaces ours. In the settings window: *General ▸ Terminal*.

## [0.10.1] - 2026-12-14

Docker containers of this computer are back on macOS.

### Fixed

- macOS: the containers of this computer were missing when the tray was started from Finder or at login: such programs get a short `PATH`, and `docker` from Docker Desktop was not found. `/usr/local/bin`, `/opt/homebrew/bin` and `~/.docker/bin` are now added to the end of `PATH` (thanks to @Sardor0795, #1).

## [0.10.0] - 2026-12-13

Quick links start programs of this computer with their icons, in one order with the sites and in groups; each proxy keeps its port and its address is one click away.

### Added

- While a machine's proxy is on, the top of its menu offers *📋 Proxy: socks5://127.0.0.1:port* to copy the address into other programs.
- Each machine's proxy keeps its port: the one it got on first use (10800-10999) is remembered, so that address keeps working in other programs after a restart. If the port is busy, the proxy moves to another one and a notification says so.
- *Quick links* can start programs of this computer (HeidiSQL, a client, a shortcut): entries `{"label": "...", "path": "...", "icon": "..."}` in the same `quick` list, in any order with the sites; in the settings window *+* in the *Quick links* section, and sites and programs are dragged there together. The menu shows the program's own icon (Windows: .exe and shortcuts, macOS: .app); your own icon replaces it: a picture (.ico, .png, .svg) or a file with icons (.exe, .dll, .icl, .lnk, .icns), with an icon number as Windows writes it (`shell32.dll,4`). Programs are not sent to the phone.
- *Quick links* have groups, like machines: `"group"` makes a submenu; a site in a group is written as `{"site": "machine/site", "group": "..."}`. In the settings window: the *Group* field and dragging between group headings.

## [0.9.0] - 2026-12-13

Settings apply the moment you save them; the Settings menu opens the program folder and the settings file.

### Changed

- Settings saved in the settings window take effect at once, not a few seconds later.
- *Refresh now* is now *Check connections*, so it is not mistaken for program updates.
- The *Settings* menu: *Open the program folder* (where the program is) and *Open the settings file* replace *Open … in editor* and *Reload settings*; the tray picks up changes by itself.
- The code shared with the Android app (settings, polling, texts, files, clusters, settings transfer) now lives in its own crate, [trc-core](https://github.com/sultanov-solutions/trc-core). Nothing changes for users.

## [0.8.0] - 2026-12-13

Quick links: favourite proxy sites right in the tray menu, in your order.

### Added
- *Quick links* right in the tray menu (not in a submenu), under the summary line: sites through a proxy listed in `"quick": ["machine/site",
  ...]` get a copy there, in that order, named *Site · Machine*, with their icon. They open the same way
  as in the machine's submenu - through that machine's proxy, in its browser. In the settings window:
  *Show in Quick links* on a site, and the *Quick links* section to drag them into order.

## [0.7.0] - 2026-12-13

Machine groups and manual order, copy names and ssh connections from the menu; one ssh login per machine instead of one per poll.

### Added
- The first item of a machine, container or pod submenu is its name (📋): a click copies it. For a
  machine it is the host name the machine reports (the label until the first poll).
- *Copy connection (ssh)* in a machine's submenu: copies a plain `ssh` command for your own terminal
  or tools - port, key (`-i`) and the jump machine included (`-J`, or `-o ProxyCommand=...` when the
  jump machine has its own key).
- Machine groups: `"group": "Home"` puts a machine into the *Home* submenu of the tray menu (its dot
  shows the worst state inside). In the settings window machines are dragged to change their order
  and group, and a group is dragged by its title to move it with all its machines; the menu follows
  the order of the file.

### Changed
- Polls of a machine go through one ssh connection that stays open, instead of a new login every
  `refresh` seconds: the machine (and a jump machine) sees one login per start of the program and
  after a lost connection, not ~120 an hour. A machine that does not answer is still tried every
  `refresh` seconds. Terminals, files and actions keep their own connections.

## [0.6.0] - 2026-12-12

Connect a device by QR code, one Settings submenu, editable texts, Scoop and winget.

### Added
- *Settings ▸ Connect a device…*: a window with an encrypted QR code and a one-time code that moves the
  saved settings and the trusted host key fingerprints to the Android app (`--pair`); *Save to file*
  when the settings do not fit one QR. No network is used.
- Windows package managers: a Scoop bucket (`sultanov-solutions/scoop-bucket`) and a winget package
  (`SultanovSolutions.TrayRemoteControl`); each release sends the new version to winget by itself.

### Changed
- All texts moved from the code into `lang/ru.json` and `lang/en.json` (built in and shipped in the
  `lang` folder next to the program); edit them without a rebuild and *Reload settings*, or add a
  language with a new `lang/<code>.json`. Updates replace the `lang` folder.
- The *Connect a device* QR code uses error correction level L and is drawn in whole device pixels,
  so a phone reads it from a monitor more easily; the window is larger.
- The tray menu has one *Settings* submenu: *Configuration…* (was *Settings…*), *Connect a device…*,
  *Agent access (MCP)*, *Agent log…*, edit file, *Reload settings*, *Start with the system*.

## [0.5.1] - 2026-12-12

Site icons appear in the menu.

### Fixed
- Site icons never appeared: the icons folder was not created before the first download, so every
  download failed.
- Site icons: a page over 512 KB no longer loses its icon links, and big PNG icons (up to 1024 px) are
  scaled down instead of skipped. Every fetch writes its outcome to `favicons/<machine>-<site>.log`
  in the service folder.

## [0.5.0] - 2026-12-12

One proxy per server with its own browser, site icons, nightly builds, This computer in the settings,
a Help menu.

### Added
- A "Help" submenu: check for updates, changelog of the installed build, GitHub, About. A found update
  shows on the submenu itself.
- Settings window: "Get from the machine" next to a service's systemd unit and network interface fields fetches the machine's services and interfaces (read only) as typing suggestions.
- Menu items of SOCKS sites show the site's favicon (fetched through the proxy, cached for 3 days), or a globe.
- Nightly builds: every change on `main` that passes CI is published as the pre-release `nightly`.
  `"updates": "nightly"` in the settings makes the program offer them instead of releases.

### Changed
- Settings window: "This computer" is a fixed first entry of the machine list (not deletable, same settings as other machines except address and tunnels, including agent access via MCP); "show in the menu" moved there from General. `"local": false` now also removes its own entry; an entry with `"local": true` and no `"docker"` shows containers like the built-in one.
- One SOCKS proxy per machine: its sites and the Kubernetes clusters that go through the machine
  share it. The machine's menu has a "Proxy: on / off" item; a site click starts the proxy if needed.
- `port` is optional for `type: socks` sites; a busy port falls back to a free one. If the proxy
  restarts on another port, the program asks to reopen the server's browser window.
- Browser profiles moved from the system temp folder (which the system may clean) to `browsers` in
  the program's service folder; existing ones are moved there on the next launch.
- One browser profile per machine (`trc-<machine>`) instead of one per site; Firefox opens a new tab
  in the running window.
- The menu no longer writes "running" after a working machine, container or healthy pod: the green dot
  says it.
- Settings window: proxy sites have no port field (the proxy port is the machine's and is picked by
  itself); the profile field explains that empty means one window for all the server's sites.

### Removed
- Ready-made service descriptions `"type": "netbird"` and `"type": "kerio"` (and the "Preset" field in
  the settings window): every setup names things its own way. Describe the service with `systemctl`,
  `iface` and `toggle`; `unit:NAME` stays.

### Fixed
- Settings window: a tunnel switched from port forwarding to proxy kept its hidden `path`, `https` and
  `to`, and the settings reported it as wrong with nothing to fix in the form.
- A GitHub server error while uploading one archive no longer fails the whole release build.

## [0.4.2] - 2026-12-11

"Connect" for any AI agent started in the program's folder.

### Added
- An agent started in the program's folder and told "connect" adds the MCP server to its own
  client: `AGENTS.md` has the steps for Claude Code, Codex, Gemini CLI, Qwen Code, opencode, Cursor,
  VS Code and others; release archives also contain `CLAUDE.md`, `GEMINI.md` and `QWEN.md` pointing to it.

## [0.4.1] - 2026-12-11

Windows notifications under the program's own name, a clear message when GitHub limits update checks.

### Fixed
- Windows notifications are signed *Tray Remote Control* with the program's icon instead of
  *Windows PowerShell* (an AppUserModelID registered under `HKCU\Software\Classes\AppUserModelId`).
- Update check: when GitHub limits requests (403/429, 60 an hour per address without sign-in),
  the message says so instead of showing the curl error.

## [0.4.0] - 2026-12-11

Updates from the tray, an MCP server for AI agents, a smaller tray with Kubernetes clusters.

### Added
- Updates from the tray: a daily check of the latest GitHub release (`"updates": false` turns it
  off), *Update to X.Y.Z…* in the menu, download checked against the release's `.sha256`, file
  replacement while the tray is closed for a second, the previous version kept in `.trc-previous` and
  restored if anything fails; only the program's own files are replaced. Release archives now come with `.sha256` files.
- MCP server for AI agents (`tray-remote-control-settings --mcp`): agents such as Claude Code
  look at machines and clusters (status, files, container and pod logs, workloads with
  `rollout_complete`, events) and act on them (commands, file writes, container and service
  actions, a command in a pod). Access: a master switch *Agent access (MCP)* in the tray menu
  (off by default, bound to the settings file) and `"mcp": "read" | "act"` per machine and cluster
  (none by default). No tools for machine power or for this computer. Every call is in the agent
  log (*Agent log…* in the tray menu). Release archives get a `tray-remote-control-mcp` skill.
- Release archives contain `AGENTS.md` and `skills/`: instructions for AI agents that set the
  program up for a user, explain its features and read its error messages.
- `AGENTS.md` and `.claude/skills/` in the repository: how to continue the development.

### Changed
- README rewritten: what the program does and how, settings reference, file window, keys.
- README: badges, a banner and screenshots of the file window and the settings window.
- CONTRIBUTING.md, SECURITY.md (private vulnerability reports) and issue forms.

### Fixed
- The tray no longer grows in memory with a Kubernetes cluster: pods are asked for with a compact
  template instead of the full JSON (about 10 times less data every poll).

## [0.3.0] - 2026-12-11

Kubernetes clusters in the tray menu, a console in the file window, whole folders, an English interface.

### Added
- Kubernetes clusters in the tray menu: pods by namespace with state, readiness, restarts and
  age, and live logs of any container (`kubectl logs -f` in a terminal). All pods, or chosen
  namespaces with pod name filters (`my-app-*`) that survive redeploys; the settings window
  lists the namespaces (*Test connection*) and suggests filters from the running pods. A cluster
  can be reached through one of the machines (`"via"`: an `ssh -D` SOCKS proxy, nothing installed
  there). kubectl ships with the program as a pinned release checked by its SHA-256; the
  kubeconfig is only read, and kubectl keeps its cache in the program's own folder. Clusters send
  no notifications.
- Pods: *Console in pod* (a terminal window with a shell inside the container - bash when the image
  has it - like the SSH terminal of a machine; TERM is set and, where the image has no colours of its own, a coloured prompt and coloured ls/grep are added) and *Pod files* (the file window, with its console,
  working inside the container through `kubectl exec`; the start folder is the container's working
  directory).
  Nothing is installed in the container; images without `sh` get a clear message.
- File window: a console - your own shell on the machine (bash, zsh, fish... with your startup
  files, aliases and history) in a real terminal under the file list, or filling the window
  (Ctrl+O; full-screen programs like vim, htop, mc expand it by themselves). The console and the
  file list follow each other from folder to folder; Ctrl+Enter puts the selected names on the
  command line. Runs the system ssh inside a local pseudo-terminal (ConPTY on Windows) and draws
  with xterm.js; nothing is installed on the machine.
- The settings window stays open after *Save*: the tray picks up the saved file by itself
  within a few seconds (it now notices any change of the settings file, also edits made in an
  editor). Closing the window with unsaved changes asks first; Ctrl+S saves. Machines whose
  description did not change keep their state and open tunnels; a settings file with a syntax
  error is not applied instead of dropping everything.
- File window: a transfer indicator - progress bar, how much is done of how much, speed and time
  left, for downloads, uploads, opening files and dragging in both directions.
- English interface. The language follows the system (Russian or English); `"language"` in the
  settings (or the settings window) sets it explicitly.
- File window: whole folders - download, upload (button, menu or dropping a folder into the
  window), drag a folder out, delete a folder with everything in it (the question shows how many
  items and how much space). Folders in the root of a machine are never deleted whole.

### Security
- Names coming from a machine are checked before they become local paths: a hostile or broken
  server can no longer make the file window write or delete outside the chosen folder on Windows
  (names like `D:` or `..\x`). Downloads, answers and messages from a machine have size limits;
  downloaded files are marked as coming from the internet on Windows. Archive streams from a
  machine are checked before the tar library reads them: oversized metadata records and forged
  sizes stop the transfer.

## [0.2.0] - 2026-12-10

Files: a built-in file window for remote machines and folders of containers.

### Added
- Containers on this computer: *Open folder* opens the host folders mounted into the container
  in the system file manager.
- Remote machines: a built-in file window (*Open files…* and *Open folder* of a container) -
  browse, open in your editor and send the changes back (optionally automatically), download,
  upload, rename, delete, all over the same SSH. Explorer-like: breadcrumbs, places, three views,
  filters, context menu, files can be dragged out of the window and dropped into it.

## [0.1.0] - 2026-12-10

First public release: the tray application rewritten in Rust.

### Added
- Tray icon drawn by the program: number of machines online, colour by overall state.
- Per-machine menu: OS, CPU, memory, disk, uptime, address; shutdown and reboot with confirmation.
- Services described in the configuration: systemd unit, network interface, custom on/off
  commands; presets for NetBird, Kerio VPN and plain systemd units.
- Tunnels: port forward with a page in the browser, SOCKS proxy with a browser in a separate
  profile (Chromium family and Firefox).
- Docker containers: list, start / stop / restart, shell inside a container, live logs.
- This computer as a built-in entry (no SSH): system facts on Windows, Linux and macOS and local
  Docker containers when docker is installed; `"local": true` machines to customise it.
- Jump hosts and named SSH keys.
- `sudo` password prompt in a terminal window when passwordless `sudo` is not allowed.
- Desktop notifications, start with the system, single instance, settings reload without restart.
- Settings window: a separate program (`tray-remote-control-settings`) with a sidebar of keys, machines,
  services and tunnels and a form for the selected entry; validates before saving.
- `"commands"`: your own menu entries that open a terminal on the machine and run a command
  (`sudo vi /etc/hosts`), each with an icon picked from a built-in set.
- Optional `"editor"` setting: the program that opens the settings file for manual editing.
- macOS: an application bundle (*Tray Remote Control.app*, menu bar only, no Dock icon) with an
  ad-hoc signature.
- `--selftest` mode: renders the menu as text from a saved answer, no window and no network.
- Builds for Windows, Linux and macOS.

[0.13.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.13.0
[0.12.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.12.0
[0.11.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.11.0
[0.10.1]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.10.1
[0.10.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.10.0
[0.9.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.9.0
[0.8.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.8.0
[0.7.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.7.0
[0.6.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.6.0
[0.5.1]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.5.1
[0.5.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.5.0
[0.4.2]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.4.2
[0.4.1]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.4.1
[0.4.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.4.0
[0.3.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.3.0
[0.2.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.2.0
[0.1.0]: https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v0.1.0
