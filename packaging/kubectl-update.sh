#!/usr/bin/env bash
# Moves the pinned kubectl (packaging/kubectl.sha256) to the latest stable release with the official
# checksums. Does nothing when the pin is current.
#
# When CHANGELOG.md has nothing unreleased, it also bumps the patch version and writes the release
# section, so the change can be published on its own. Otherwise the change joins [Unreleased] and
# waits for the next release made by hand (unreleased work is never published by the robot).
#
#   packaging/kubectl-update.sh     → prints and writes to $GITHUB_OUTPUT: kubectl=<new>, tag=<vX.Y.Z or empty>
set -euo pipefail
cd "$(dirname "$0")/.."
LIST=packaging/kubectl.sha256
out() { echo "$1"; [ -z "${GITHUB_OUTPUT:-}" ] || echo "$1" >> "$GITHUB_OUTPUT"; }

NEW=$(curl -fsSL https://dl.k8s.io/release/stable.txt)
[[ "$NEW" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "unexpected stable.txt: $NEW" >&2; exit 2; }
OLD=$(awk '$1 == "version" { print $2 }' "$LIST")
if [ "$(printf '%s\n%s\n' "$OLD" "$NEW" | sort -V | tail -1)" = "$OLD" ]; then
    echo "kubectl $OLD is current (stable: $NEW)"
    exit 0
fi

tmp=$(mktemp)
grep '^#' "$LIST" > "$tmp"
echo "version $NEW" >> "$tmp"
for rel in windows/amd64/kubectl.exe linux/amd64/kubectl darwin/amd64/kubectl darwin/arm64/kubectl; do
    sum=$(curl -fsSL "https://dl.k8s.io/release/$NEW/bin/$rel.sha256" | cut -c1-64)
    [[ "$sum" =~ ^[0-9a-f]{64}$ ]] || { echo "no checksum for $rel $NEW" >&2; rm -f "$tmp"; exit 2; }
    echo "$sum  $rel" >> "$tmp"
done
mv "$tmp" "$LIST"

TAG=$(python3 - "$OLD" "$NEW" <<'PY'
import re, sys, datetime
old, new = sys.argv[1], sys.argv[2]
line = f"- kubectl {new.lstrip('v')} (was {old.lstrip('v')}), updated automatically.\n"
log = open("CHANGELOG.md", encoding="utf-8").read()
head, rest = log.split("## [Unreleased]\n", 1)
nxt = rest.index("\n## [")
unreleased, older = rest[:nxt], rest[nxt + 1:]
if unreleased.strip():
    # есть неизданная работа: строка ждёт выпуска вручную
    if "### Changed\n" in unreleased:
        unreleased = unreleased.replace("### Changed\n", "### Changed\n" + line, 1)
    else:
        unreleased = unreleased.rstrip("\n") + "\n\n### Changed\n" + line
    open("CHANGELOG.md", "w", encoding="utf-8").write(head + "## [Unreleased]\n" + unreleased + "\n" + older)
    print("")
    sys.exit()
toml = open("Cargo.toml", encoding="utf-8").read()
cur = re.search(r'^version = "(\d+)\.(\d+)\.(\d+)"', toml, re.M)
ver = f"{cur[1]}.{cur[2]}.{int(cur[3]) + 1}"
open("Cargo.toml", "w", encoding="utf-8").write(toml.replace(cur[0], f'version = "{ver}"', 1))
lock = open("Cargo.lock", encoding="utf-8").read()
pkg = f'name = "tray-remote-control"\nversion = "{cur[1]}.{cur[2]}.{cur[3]}"'
assert lock.count(pkg) == 1, "tray-remote-control not found in Cargo.lock"
open("Cargo.lock", "w", encoding="utf-8").write(lock.replace(pkg, f'name = "tray-remote-control"\nversion = "{ver}"'))
today = datetime.datetime.now(datetime.timezone.utc).date().isoformat()
section = f"## [{ver}] - {today}\n\nkubectl {new.lstrip('v')}.\n\n### Changed\n{line}\n"
link = re.search(r"^\[\d+\.\d+\.\d+\]: (https://\S+/releases/tag/)v", log, re.M)
log = head + "## [Unreleased]\n\n" + section + older
log = log.replace(link[0], f"[{ver}]: {link[1]}v{ver}\n{link[0]}", 1)
open("CHANGELOG.md", "w", encoding="utf-8").write(log)
print(f"v{ver}")
PY
)
out "kubectl=$NEW"
out "tag=$TAG"
