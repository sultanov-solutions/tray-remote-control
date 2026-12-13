---
name: tray-remote-control-guide
description: Explain what Tray Remote Control can and cannot do, map an unusual wish to the feature that covers it (jump hosts, SOCKS tunnels, services with required VPN, pod filters, clusters through a machine, menu commands), and diagnose problems from the messages in its tray menu. Use when a person asks "can it…", "how do I…", or "why does it say…".
---

# Tray Remote Control - capabilities and troubleshooting

To change the settings file, use the `tray-remote-control-settings` skill.

## What it does

| Need | Feature | Where it appears |
|------|---------|------------------|
| See if servers are alive, their load | Machine entry: OS, CPU, memory, disk, uptime, address; polled every `refresh` seconds over ssh | Tray icon shows the number online; each machine is a menu entry |
| Reach a server that is only visible from another one | `jump` on the machine | Works for everything: polling, terminal, files, tunnels |
| Turn a VPN or any systemd service on/off on a server | `services` (with `iface` for VPN interfaces) | Machine menu: item with a coloured dot |
| Open an internal web page | Forward tunnel (`to` + `path`) | Machine menu: item opens the page; click again closes |
| Use an internal site with its own name, HTTPS, logins | SOCKS tunnel (`type: socks` + `url`) | Separate browser profile, all traffic and DNS through the machine |
| Only allow a tunnel when the VPN is up | `requires` on the tunnel | Item stays grey until the services are on |
| Sites and local programs one click away, without opening a machine's submenu | `quick`: `"machine/site"` entries and programs of this computer (`label`, `path`, `icon`), with `group` for submenus | Right in the tray menu under the summary line; ungrouped first, then the group submenus |
| One-click maintenance command | `commands` | Opens a terminal on the machine and runs it |
| Manage Docker containers | `docker: true` | Start/stop/restart, terminal in container, logs, mounted folders |
| Shell on the server | Built in | *Open SSH terminal* |
| Files on the server | Built in | *Open files…*: browse, edit in own editor with send-back, transfer files and folders, drag and drop, console under the list |
| Local Docker / this computer's state | Built in ("This computer") | First menu entry; no configuration |
| Pods of a Kubernetes cluster | `clusters` | Cluster → namespace → pod: state, readiness, restarts, age, node |
| Only some pods (pod names change on deploy) | `namespaces` with filters like `app-*` | Settings window suggests filters from running pods |
| Cluster only reachable from a server / VPN | `via` on the cluster | kubectl goes through `ssh -D` to that server |
| Shell in a pod (migrations, checks) | Built in | Pod → *Console in pod*: terminal window, bash or sh, with colours |
| Files in a pod | Built in | Pod → *Pod files…* |
| Pod logs | Built in | Pod → *Show logs* (`kubectl logs -f`, last 500 lines) |
| Start with the system | Built in | Menu → *Settings ▸ Start with the system* |
| Let an AI agent check or do things on servers and clusters | MCP server (`--mcp`), master switch *Settings ▸ Agent access (MCP)* in the menu, `"mcp": "read"/"act"` per machine and cluster | Agent log: menu → *Settings ▸ Agent log…*; see the `tray-remote-control-mcp` skill |

## What it does not do

Say so plainly and offer the nearest alternative:

- **SSH password login** - only keys (or keys in `ssh-agent`). Suggest `ssh-copy-id`.
- **Windows or other non-Linux remote machines** - remote machines must be Linux with `sh`.
- **Installing anything on servers or in clusters** - never needed; no agents.
- **Changing Kubernetes objects** (scale, restart a deployment, delete a pod, port-forward a
  service, apply manifests) - not available. Shell, files and logs of a pod are. A web UI
  inside the cluster can be reached with a tunnel on a machine that can reach the service
  (forward `to` the service's ClusterIP or NodePort as that machine sees it).
- **Notifications about pods** - clusters are silent by design (deploys would flood them).
- **Several jump levels** - a jump machine must be reachable directly.
- **Commands with quotes, `%`, backticks or `{ }` in the settings** - put them into a script on the
  machine and call the script.
- **Aliases from `~/.ssh/config`** - the program uses its own ssh config; copy the real host, user,
  port, key and jump into the settings.
- **IPv6 address literals** in `host` or tunnel `to` - use an IPv4 address or a DNS name.
- **"This computer"** has no file window, SSH terminal, shutdown or tunnels (it is the local
  machine; use its own file manager and terminal).
- **Console and files of a pod that is not running** (Completed, CrashLoopBackOff…) - only logs.
- **Pods whose image has no `sh`** (distroless) - no console or files; logs work. Without `tar`
  in the image, single files work but not whole folders.

## Translating wishes

- "Server X is only reachable from Y" → machine X with `"jump": "Y"`; Y must be direct.
- "Cluster is in a VPN that only server Y has" → cluster `"via": "Y"`.
- "Open Grafana that runs on the server on port 3000" → forward tunnel
  `{ "port": 3001, "to": "127.0.0.1:3000", "path": "/" }`.
- "Open https://gitlab.internal from home" → SOCKS tunnel with that `url` on a machine inside.
- "Only show the toolbox pods" → `namespaces: { "<ns>": ["<app>-toolbox-*"] }`.
- "Restart nginx with one click" → `commands`: `{ "run": "sudo systemctl restart nginx" }`,
  or a `service` for nginx if on/off state should be visible.
- "Edit a config on the server in VS Code" → set `editor` to the VS Code executable; *Open files…*
  → open the file; saving offers to send it back (or turn on *Auto-send*).

## Reading the menu

| Message (English; the Russian text means the same) | Cause | Fix |
|---------|-------|-----|
| `⚠ tray-remote-control.json: …` at the top | A problem in the settings | Use the settings skill; the message names the entry and key |
| the SSH key was not accepted (key login without a password prompt is required) | Key not authorised, or needs a passphrase | `ssh-copy-id`; load the key into `ssh-agent`; check `identity` |
| ssh refuses the key file: other users can access it | Key file permissions too open | Restrict the key file to the user |
| the host key has changed - check the known_hosts file | Server reinstalled or address reused | Remove the old line from `~/.ssh/known_hosts` after confirming the change is expected |
| name not found - is the network (VPN) on this computer turned on? | DNS name unknown | Check VPN / name; or use `jump` |
| the machine is not answering - it is off or unreachable over the network | No route, firewall, machine off | Check network; use `jump` if it is behind a gateway |
| the SSH port is closed | sshd not listening on `port` | Check `port` and sshd |
| no access to docker: add the user on the machine to the docker group | User may not run docker | `sudo usermod -aG docker <user>` on the machine, then log in again |
| local port N is already in use by another program / the local port is busy | Another program (or another tunnel) uses the tunnel's `port` | Pick another `port` |
| the key file from the settings was not found | `identity` or `keys` points to a missing file | Fix the path |
| the docker service is not running / docker is not found on the machine | Docker stopped or absent | Start or install Docker on the machine, or remove `docker: true` |
| kubectl was not found next to the program | `kubectl` was removed from the program folder | Put back the `kubectl` from the release archive |
| the kubeconfig file cannot be read | Wrong path or no access | Fix `kubeconfig` |
| the API server address was not found - is the network (VPN) on? / the API server refuses connections | Name or port of the API server not reachable from here | Turn on the VPN or set `via` |
| the machine did not answer within 20 seconds (cluster through `via`) | The `via` machine does not answer | Check that machine in the menu first |
| the cluster did not accept the credentials from kubeconfig | Token expired or revoked | Get a fresh kubeconfig from the cluster owner |
| access denied: … - choose the namespaces in the cluster settings | Token may not list all namespaces | Add `namespaces` with the ones the token may read |
| the API server is not answering - is the network (VPN) on? | API server unreachable from here | Set `via` to a machine that can reach it |
| could not reach the cluster through the machine: it cannot reach the API server | The `via` machine has no route either | Use another machine for `via` |
| the API server certificate did not pass the check | Address does not match the certificate, or wrong CA | Fix the kubeconfig (ask the cluster owner) |
| there is no such context in kubeconfig | `context` misspelled | Pick it in the settings window (list of contexts) |
| there is no sh shell in the container | Image without a shell | Only logs are available for this pod |
| the cluster refused: no permission for this action | RBAC forbids `pods/exec` | Ask the cluster owner for exec rights |
| the pod is gone / container not found - was the pod recreated? | Pod replaced by a deploy | Open the new pod from the menu |
| there is no tar on the machine - whole folders cannot be transferred | No `tar` there | Transfer single files, or install tar (the person's decision) |

A sudo action that needs a password opens a terminal window where `sudo` asks for it; the program
never sees it. Shutdown and reboot always ask for confirmation; a machine cannot be powered on from
the program.
