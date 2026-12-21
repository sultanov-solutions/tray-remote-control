---
name: trc-dev-feature
description: Add or change a feature of Tray Remote Control the way the codebase expects - a new settings key, a tray menu item or action, a file-window operation, a Kubernetes/pod action, a settings-window field - including both languages, tests and every document that must follow. Use when implementing anything user-visible.
---

# Adding a feature

Work in thin steps: settings → model (menu) → action → page → tests → docs. Build and verify
with the `trc-dev-build-verify` skill; check command lines with `trc-dev-security`.

## A new settings key

1. `src/config.rs`: add the field to the struct (`Machine`, `Service`, `Tunnel`, `Cmd`, `Cluster`
   or `Config`) and to its default. Parse it in the matching `parse_*` function: validate with
   the existing helpers (`safe_name`, `safe_host`, `local_path`, `command_ok`, `safe_url`,
   `kube::label_ok` …) or a new strict one. On a bad value push a problem (a key in both language files):
   `problems.push(tr!("config.key", pre = pre))` and skip the value or the entry. Never panic, never
   accept "almost valid" input that will reach a command line.
2. Structs derive `PartialEq`: the tray keeps state and open tunnels of entries that did not
   change on reload (`App::load_from`). A new field automatically counts as a change.
3. Unknown keys already produce a problem line; add the key to the `match` so it is known.
4. Templates `TEMPLATE` (Russian) and `TEMPLATE_EN`: add a commented example if it helps.
5. `ui/settings.html`: add a field in `renderForm` (machine: `renderMachine`, its services,
   tunnels, commands: `kidService` / `kidTunnel` / `kidCommand`; clusters: `renderCluster`) with
   `rowText`, `rowPick`, `rowFile`, `check` / `pick` / `toggle`, each with a hint (page keys in
   both language files). Fields go into the current `card()`; look and components: `docs/design/`. Add the key to `NODE_ORDER`
   (and to `MAPS` if its value is a name → entry map) so `write()` keeps a stable order.
   The mock data in `mock()` should show it.
6. Tests in `src/tests.rs`: a good value is read; each bad value gives a problem and is skipped.
7. Docs: README.md and README.ru.md tables; `config.example.json`; CHANGELOG `Unreleased`;
   `packaging/agent/skills/tray-remote-control-settings/SKILL.md` (key table and rules) and, if it
   adds a capability, `tray-remote-control-guide/SKILL.md`.

## A menu item and its action (tray)

1. `src/model.rs`: produce an `Item` with a stable id. Formats parsed in `App::on_menu`:
   `m:<machine index>:<verb>[:<arg>[:<arg>]]`, `k:<cluster index>:<verb>:<ns>:<pod>:<container>`.
   Info lines use ids starting with `i:`, separators `s:`, submenus `sub:`; ids must be unique and
   stable (they are diffed by `menu.rs` so the open menu does not flicker). `enabled` reflects
   whether the action makes sense now (`s.online()`, `!s.busy`, pod running…).
2. `src/main.rs` `on_menu`: route the id to a method. In the method re-check everything that
   came from the id against current state (`pod_known`, container in the last answer, service
   exists) - ids are strings, not trusted references.
3. Destructive or disruptive actions ask first: `platform::confirm(title, text, danger)`; the text
   says what will happen and whether it can be undone.
4. Long work runs in `std::thread::spawn`; the thread sends a `UserEvent` (`Done`, `Kube`, `Note`,
   …) carrying `self.gen`. Handle it in the event loop; drop results whose `gen` is old.
   `notify()` only from the main thread; threads send `UserEvent::Note`.
5. Commands on a machine: `run_action` (uses `{SUDO}` → `sudo -n`, falls back to a terminal for
   the password). Terminals: `platform::terminal` / `terminal_env` (see the security skill for
   Windows quoting).
6. Tests: build `Config` + state, `model::build_with`, `model::dump`, assert texts, ids and
   `[недоступно]` markers (tests pin Russian with `lang::pin("ru")`).

## A file-window operation

1. `src/files.rs`: a constant `sh -c '…'` script; every variable part (paths, names) goes on stdin
   as lines (`run(r, SCRIPT, &[dir, name], None)`), never into the script text. Validate paths
   with `path_ok` and names with `name_ok` / `local_name_ok`. Use `MAX_ANSWER` / `drain` limits.
   This automatically works for pods too (`command()` switches to `kubectl exec`).
2. `src/files_window.rs` `work()`: a new `cmd` arm returning JSON (`{ "error": … }` on failure).
3. `ui/files.html`: call it with `call("cmd", {…})`, update `mock()` so the page works in a plain
   browser, show errors with `status(text, true)`.
4. Long transfers report progress through `files::Progress` (see `expect`, `Counting`).

## A Kubernetes / pod action

- Arguments go through `kube::base_args` (kubeconfig, context, own cache dir) and
  `kube::command` / `kube::run` (proxy env when `via` is set). Namespace, pod and container names
  come from the last poll answer and pass `kube::label_ok` / `kube::name_ok`.
- Through a machine: get the port with `App::port_for(&self.via(&cluster), …)` (tray) or
  `PodTarget::port` (window process); it starts or reuses an `ssh -D`.
- Anything that changes the cluster (delete, scale, restart, port-forward) needs a confirmation
  and must not be exercised on clusters you do not own; test the command building with unit tests
  and a fake kubectl.

## Settings window long operations

The settings page IPC is synchronous on the UI thread. Network work (like `kube_scan`) must run in
a thread: commands whose name starts with `kube_` are already dispatched that way; the reply comes
back as a user event `"\0<id>\0<json>"`. The page must drop replies that arrive after the user
switched to another entry or renamed it.

## Languages

Every user-visible string is a key in `lang/ru.json` and `lang/en.json` (flat, dotted, sorted;
the same keys and `{name}` placeholders in both; Russian with «» quotes and `-` as dash). In Rust:
`crate::lang::t("area.key")` or `tr!("area.key", name = value)`. Pages: the Rust side sends the
`page.<name>.*` texts in its init reply (`lang::texts`); the page uses `t("key")` / `tf("key", {name: v})`
(settings: `tx`) and `data-t` / `data-t-title` / `data-t-placeholder` in static HTML. Add the key to
both files in sorted position, then `cargo test` (`lang_files_*`, `every_referenced_key_exists`).

## Docs that must follow a user-visible change

- `README.md` and `README.ru.md` - same content in both, facts only (what and how).
- `CHANGELOG.md` - `Unreleased`, English, Keep a Changelog sections (`Added`, `Changed`,
  `Fixed`, `Security`).
- `packaging/agent/AGENTS.md` and `packaging/agent/skills/*` - what an agent needs to configure
  or explain the feature for a user.
- This repository's `AGENTS.md` / skills - when the architecture, a rule or a pitfall changes.
