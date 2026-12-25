# Tray Remote Control - instructions for AI agents

This file ships with the program. It tells an AI agent how to help a person **use** Tray Remote
Control: write and fix its settings, explain what it can do, and find out why something does not
work. It is not about changing the program's code.

**Asked to connect to the program ("connect", "подключись", "there is an MCP here")?** Follow the
section *Connect* below exactly.

Answer the person in their own language. The program itself speaks English and Russian.

## What the program is

A tray icon that manages Linux machines over SSH and Kubernetes clusters through a bundled
kubectl. Everything it does is driven by one JSON settings file. The person clicks; the program
runs `ssh` / `kubectl` commands for them.

| Part | File | Role |
|------|------|------|
| Tray icon | `tray-remote-control(.exe)` | Polls machines and clusters, shows the menu, runs actions. |
| Settings and file windows | `tray-remote-control-settings(.exe)` | Started by the tray: *Settings ▸ Configuration…*, *Settings ▸ Connect a device…*, *Open files…*, *Pod files…*, *Screen…*. |
| kubectl | `kubectl(.exe)` | Pinned Kubernetes client used for clusters. Must stay next to the tray executable. |

On macOS all three are inside `Tray Remote Control.app/Contents/MacOS/`.

## Connect: add the program's MCP server to your own client

When the person says "connect", "подключись", "there is an MCP here" or similar, they want *you*
(the agent reading this) to get the program's tools. The program has an MCP server over stdio:

- **Command**: the settings executable with one argument `--mcp`, by **absolute path**. You are
  probably started in the program's folder - take the path from it:
  Windows `<folder>\tray-remote-control-settings.exe`, Linux `<folder>/tray-remote-control-settings`,
  macOS `<folder>/Tray Remote Control.app/Contents/MacOS/tray-remote-control-settings`
  (installed apps: `/Applications/Tray Remote Control.app/...`). Check that the file exists.
- **Name**: `tray-remote-control`. **Transport**: stdio. No URL, port, token or environment.
- Do not add a settings path after `--mcp`.

Find out which client you are running in, then use its way. Clients differ in details (`--` before
the command, default scope), so check `<cli> mcp add --help` before using a command; if unsure, edit
the config file. Add the server for the user (all projects), not only for this folder.

| Client | Command | Or config file |
|--------|---------|----------------|
| Claude Code | `claude mcp add --scope user tray-remote-control -- "<path>" --mcp` (`--` is required) | `~/.claude.json` → `mcpServers` |
| Codex CLI | `codex mcp add tray-remote-control -- "<path>" --mcp` (`--` is required; always global) | `~/.codex/config.toml`: `[mcp_servers.tray-remote-control]` with `command = '<path>'` and `args = ["--mcp"]` (single quotes keep Windows backslashes) |
| Gemini CLI | edit the file (the default scope of `gemini mcp add` is the project, and how it passes `--mcp` is not confirmed) | `~/.gemini/settings.json` → `mcpServers` |
| Qwen Code | `qwen mcp add tray-remote-control "<path>" --mcp` (**no** `--`: it breaks the command; user scope by default) | `~/.qwen/settings.json` → `mcpServers` |
| opencode | - (`opencode mcp add` is interactive) | `~/.config/opencode/opencode.json` (or `.jsonc`): current versions `"mcp": { "servers": { "tray-remote-control": { "type": "local", "command": ["<path>", "--mcp"] } } }`; older ones `"mcp": { "tray-remote-control": { "type": "local", "command": ["<path>", "--mcp"], "enabled": true } }` - follow the shape already in the file or the version's docs |
| Cursor | - | `~/.cursor/mcp.json` → `mcpServers` |
| VS Code (Copilot, Cline, Continue …) | - | the extension's MCP settings; VS Code itself: `mcp.json` → `"servers": { "tray-remote-control": { "type": "stdio", "command": "<path>", "args": ["--mcp"] } }` |
| Claude Desktop | - | `claude_desktop_config.json` → `mcpServers` |

`mcpServers` means this entry (JSON: escape Windows backslashes as `\\` or use `/`):

```json
{ "mcpServers": { "tray-remote-control": { "command": "<path>", "args": ["--mcp"] } } }
```

A model name (GLM, Qwen, DeepSeek, Kimi …) says nothing about the client: these models run inside
one of the clients above (or another one) - configure that client. An unknown client: look for
"MCP" in its documentation or `--help`; any client that runs a local stdio server with a command and
arguments will do.

Then:
1. Add the server, keep the rest of the client's config as it is (back it up first if you edit a file).
   Then check what was written (`<cli> mcp list` or the file): command = the full path, arguments =
   exactly `--mcp`. Config files can hold other servers' tokens: do not print them.
2. Most clients load MCP servers only at start: tell the person to restart the client or the
   session, or reload MCP servers if the client can.
3. The tools answer only after the person allows it: *Settings ▸ Agent access (MCP)* on in the tray menu, and
   `read` or `act` on each machine or cluster (Settings → the machine → *Agent access (MCP)*). Off
   by default. Tell the person; do not change it yourself.
4. Check with the `list_targets` tool. What to do next: the `tray-remote-control-mcp` skill.

## Skills

Read the skill that fits the task before acting:

| Skill | Use it when |
|-------|-------------|
| [skills/tray-remote-control-settings](skills/tray-remote-control-settings/SKILL.md) | Adding, changing or fixing anything in the settings file: machines, keys, jump hosts, services, tunnels, commands, quick links (sites and local programs), Kubernetes clusters. |
| [skills/tray-remote-control-guide](skills/tray-remote-control-guide/SKILL.md) | The person asks what the program can do, wants something unusual, or something does not work. |
| [skills/tray-remote-control-mcp](skills/tray-remote-control-mcp/SKILL.md) | Connecting an agent client to the program's MCP server and using its tools on the person's machines and clusters. |

Agents that support skills natively (for example Claude Code) can load them by copying the
`skills/` folders into their skills directory (`~/.claude/skills/`).

## Where the settings are

The program uses the first that exists:

1. `tray-remote-control.json` next to the tray executable (portable mode);
2. Windows `%APPDATA%\TrayRemoteControl\tray-remote-control.json`,
   Linux `~/.config/tray-remote-control/tray-remote-control.json`,
   macOS `~/Library/Application Support/TrayRemoteControl/tray-remote-control.json`.

## Rules

- **Change only what the person asked for.** Keep everything else in the file as it is: order,
  names, other machines.
- **Back up before writing**: copy the file to `tray-remote-control.json.agent-bak` first.
- **Validate after writing** (see below) and fix every new warning before you report success.
- **Do not print secrets.** Never show the contents of private keys or kubeconfig files (tokens,
  certificates). Paths to them are fine.
- **Do not guess hosts, users or ports.** Ask the person or take them from files they point to.
  The program does not read `~/.ssh/config`: if the person's ssh config has
  `Host myserver` with a `HostName`, `User`, `Port`, `IdentityFile` and `ProxyJump`, write those
  real values into the program's settings (`host`, `user`, `port`, `identity`, `jump`), not the
  alias.
- **Nothing is installed on machines or in clusters.** Do not suggest installing an agent there;
  the program needs only SSH access (and `sudo` for actions that need root).
- The tray applies a saved file by itself within a few seconds. The person does not need to restart
  anything. *Settings ▸ Open the program folder* in the menu opens the folder where the program is, *Open the settings file* opens the settings file in an editor.

## Validate a settings file

The tray executable prints the menu for a settings file without a window and without network
when given an empty "machine answer". Warnings about the settings are its first lines, marked `⚠`.

```sh
# empty answer file, then the check; the menu is written to <answer>.menu.txt
touch empty-answer.txt                       # Windows PowerShell: New-Item empty-answer.txt
tray-remote-control --selftest <settings.json> empty-answer.txt
# read empty-answer.txt.menu.txt: every line starting with ⚠ is a problem in the settings
```

- The exit code is 2 when there are machines (the built-in "This computer" counts) - with an empty
  answer that is expected. Only the `⚠` lines matter.
- At most 8 problems are listed, then "…and N more issues": fix them and run the check again.
- The language of the warnings follows `"language"` in the file (or the system).
- Delete `empty-answer.txt` and `empty-answer.txt.menu.txt` afterwards.
- `tray-remote-control-settings --kube-check <settings.json> <cluster name> <report.txt>` checks a
  cluster for real, read only: bundled kubectl, contexts, the connection (through `via` if set),
  namespaces, pods and filters, and the last 3 log lines of one running pod. The report is in
  Russian. Run it only when the person agrees that the program may contact the cluster.
- Call both executables with exactly these arguments. With anything else
  `tray-remote-control-settings` takes its first argument as a settings path and creates a
  template file with that name, and `tray-remote-control` starts the tray.

## What the person sees

- Problems in the settings: at the top of the tray menu (up to 8), each starting with
  `⚠ tray-remote-control.json:`. A file that does not parse at all is not applied; the settings
  loaded before stay in use.
- A machine that does not answer: its menu entry is red and its first line says why
  (for example "the SSH key was not accepted").
- A cluster that does not answer: the same inside the cluster's entry.
- Notifications: a machine went away or came back, an action finished or failed. Clusters send none.
