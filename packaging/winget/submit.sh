#!/bin/sh
# Отправляет версию в каталог winget pull request'ом от владельца токена (gh должен быть залогинен
# или GH_TOKEN задан): packaging/winget/submit.sh <версия> <sha256 архива windows> <дата ГГГГ-ММ-ДД>
# Без клонирования огромного winget-pkgs: ветка в форке от свежего upstream и три файла через API.
set -eu
v=$1 sha=$2 date=$3
here=$(dirname "$0")
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
dir=$(sh "$here/make.sh" "$v" "$sha" "$date" "$tmp")
rel=${dir#"$tmp"/}
me=$(gh api user --jq .login)
gh repo fork microsoft/winget-pkgs --clone=false >/dev/null 2>&1 || true
for i in 1 2 3 4 5 6 7 8 9 10; do gh repo view "$me/winget-pkgs" >/dev/null 2>&1 && break; sleep 10; done
gh repo sync "$me/winget-pkgs" --branch master >/dev/null
base=$(gh api repos/microsoft/winget-pkgs/git/ref/heads/master --jq .object.sha)
branch="SultanovSolutions.TrayRemoteControl-$v"
gh api -X DELETE "repos/$me/winget-pkgs/git/refs/heads/$branch" >/dev/null 2>&1 || true
gh api -X POST "repos/$me/winget-pkgs/git/refs" -f ref="refs/heads/$branch" -f sha="$base" >/dev/null
title="New version: SultanovSolutions.TrayRemoteControl version $v"
for f in "$dir"/*.yaml; do
  gh api -X PUT "repos/$me/winget-pkgs/contents/$rel/$(basename "$f")" -f message="$title" -f branch="$branch" \
    -f content="$(base64 -w0 "$f" 2>/dev/null || base64 -i "$f")" >/dev/null
done
gh pr create --repo microsoft/winget-pkgs --head "$me:$branch" --base master --title "$title" \
  --body "Tray Remote Control $v - https://github.com/sultanov-solutions/tray-remote-control/releases/tag/v$v"
