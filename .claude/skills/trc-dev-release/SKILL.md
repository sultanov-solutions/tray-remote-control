---
name: trc-dev-release
description: Publish a new version of Tray Remote Control - version bump, changelog, CI on main, the release tag that builds the archives, checking the published archives, and updating the pinned kubectl. Use only when the repository owner asked for a release or a push.
---

# Release

Pushing and tagging are done only on the owner's explicit request.

## Steps

1. All work is committed locally; `build.sh … test`, Windows and Linux builds pass (see
   `trc-dev-build-verify`).
2. Version: `Cargo.toml` `version`, and the same number for the `tray-remote-control` package in
   `Cargo.lock` (CI builds with `--locked`; check with `cargo metadata --locked`).
3. `CHANGELOG.md`: rename the content of `Unreleased` into `## [X.Y.Z] - YYYY-MM-DD` with a one-line
   summary under the heading, leave an empty `## [Unreleased]` above it, add the link
   `[X.Y.Z]: https://github.com/<owner>/<repo>/releases/tag/vX.Y.Z` at the bottom. The release
   notes are cut from this section by the release workflow.
4. Grep the whole diff since the last release for personal data.
5. Commit `Release X.Y.Z`, push `main`, wait for CI (`.github/workflows/ci.yml`: tests, build,
   self-checks on Windows, Linux, macOS, macOS bundle and signature check). Without the `gh`
   CLI the public API works:
   `https://api.github.com/repos/<owner>/<repo>/actions/runs?head_sha=<sha>`.
6. Only after CI is green: `git tag -a vX.Y.Z -m "Tray Remote Control X.Y.Z"` and push the tag.
   `.github/workflows/release.yml` creates the release and uploads four archives
   (windows-x86_64 zip, linux-x86_64 tar.gz, macos-arm64 and macos-x86_64 zip with the app bundle).
7. Check the published release: four assets; an archive lists the two executables, `kubectl`,
   `LICENSE-kubectl`, READMEs, `AGENTS.md` and `skills/`.

## Package managers (Windows)

- Scoop: `sultanov-solutions/scoop-bucket`, manifest `bucket/tray-remote-control.json` with
  `checkver`/`autoupdate`; its Excavator workflow picks up each release by itself (every 4 hours).
- winget: `SultanovSolutions.TrayRemoteControl`. The `winget` job of `release.yml` runs
  `packaging/winget/submit.sh` after each release: manifests from the templates in
  `packaging/winget/` → a pull request to `microsoft/winget-pkgs` from the owner of the
  `WINGET_TOKEN` secret (classic token, `public_repo`). Without the secret the job only warns.
  Microsoft's bots and a moderator review each PR. Template changes: check them against the
  schemas `https://aka.ms/winget-manifest.<type>.1.28.0.schema.json`.

## Nightly builds

`release.yml` also runs after every successful CI run of a push to `main` (`workflow_run`): it
moves the tag `nightly` to that commit, uploads the four archives with fixed names
(`tray-remote-control-nightly-<system>`) into the pre-release `nightly`, and only then
(`nightly-ready` job) writes `commit: <sha>` into its notes. Programs with `"updates": "nightly"`
compare that line with the commit built into them (`TRC_COMMIT` → `update::commit()`); no line
means "still building". So a push to `main` is what the owner tests on Windows before a release;
a push still needs the owner's word. Do not turn on GitHub's release immutability without moving
nightly elsewhere: it replaces its assets.

## Archive contents

The `Package` step of `release.yml` copies into each archive: the two executables, `README.md`,
`README.ru.md`, `LICENSE`, `CHANGELOG.md`, `config.example.json`, `vendor/LICENSE-kubectl`,
`packaging/agent/AGENTS.md` (as `AGENTS.md`), `packaging/agent/{CLAUDE,GEMINI,QWEN}.md` (pointers to it for clients that read their own file) and `packaging/agent/skills/` (as `skills/`), plus the
pinned kubectl from `packaging/fetch-kubectl.sh`. On macOS the executables and kubectl go into
`Tray Remote Control.app/Contents/MacOS/` (`packaging/macos/bundle.sh`, ad-hoc signature).
Files added from Windows are stored without the executable bit (`core.fileMode` is false):
`fetch-kubectl.sh` is called as `bash …` in workflows; `packaging/macos/bundle.sh` is executed
directly, so keep its mode `100755` (`git update-index --chmod=+x` for any new script).

## Updating kubectl

Automatic: `.github/workflows/kubectl-update.yml` runs every Monday (and by hand from the Actions
tab). `packaging/kubectl-update.sh` moves the pin to `https://dl.k8s.io/release/stable.txt` with
the official checksums; the full CI runs on branch `auto/kubectl` (plus `--kube-check` against a
kind cluster); then main is fast-forwarded. With an empty `[Unreleased]` the script also bumps the
patch version and writes the changelog section, and the workflow tags it and starts `release.yml`
(a tag pushed by a workflow starts nothing by itself). With unreleased work on main the kubectl
line joins `[Unreleased]` and nothing is published. If main moved during the run, the push is
refused and the next run tries again. Keep `[Unreleased]` empty after a release: CI-only changes
do not go to the changelog.

By hand (another version, or the robot is off):

1. Pick a release from `https://dl.k8s.io/release/stable.txt`.
2. Fetch the official checksums
   `https://dl.k8s.io/release/<v>/bin/<os>/<arch>/kubectl[.exe].sha256` for windows/amd64,
   linux/amd64, darwin/amd64, darwin/arm64.
3. Write the version and the four lines into `packaging/kubectl.sha256`.
4. `bash packaging/fetch-kubectl.sh windows amd64 dist` must download and accept it; run
   `dist/kubectl.exe version --client`; run `--kube-check` on a cluster you may read.
5. Note it in `CHANGELOG.md`.
