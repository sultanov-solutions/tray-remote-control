# Contributing

Thank you for helping. Bug reports, ideas and pull requests are welcome.

## Reporting a problem

Open an issue with the *Bug report* form. Include:

- the system (Windows / Linux / macOS and version) and the program version (the release you
  downloaded);
- what you did, what you expected, what happened;
- the exact text of the `⚠` line or the error in the tray menu or window.

Remove addresses, user names, cluster names and anything private from the settings you paste.
Never paste private keys or kubeconfig files. Security problems go through
[SECURITY.md](SECURITY.md), not through public issues.

## Changing the code

The development guide is [AGENTS.md](AGENTS.md): source map, architecture, rules, and the skills
in `.claude/skills/` (build and verify, adding a feature, security rules, release). It is written
for AI agents and works the same for people.

In short:

1. Build and test: `cargo build --release`, `cargo test` (or the build container and `build.sh`,
   see the README).
2. Anything from the settings, a machine or a cluster that reaches a command line or a local path
   must pass a strict validator; see `.claude/skills/trc-dev-security/SKILL.md`.
3. Every user-visible text exists in English and Russian (`lang::t`, `tr!`; `t()` / `tx()` in the
   pages).
4. Add tests to `src/tests.rs` for parsing, validation and menu logic.
5. Update `README.md` and `README.ru.md`, `CHANGELOG.md` (`Unreleased`) and, for settings or
   features users configure, `packaging/agent/skills/`.
6. No personal data in commits: addresses, host names, real user or company names, e-mails.

Keep pull requests focused: one feature or fix per pull request. Describe what changed and how you
checked it.

By contributing you agree that your contribution is licensed under the [MIT License](LICENSE).
