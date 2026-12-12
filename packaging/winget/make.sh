#!/bin/sh
# Манифесты winget для выпуска из шаблонов рядом:
#   packaging/winget/make.sh <версия> <sha256 архива windows> <дата ГГГГ-ММ-ДД> <папка>
# В папке появится manifests/s/SultanovSolutions/TrayRemoteControl/<версия>/ - как в winget-pkgs.
set -eu
v=$1 sha=$(echo "$2" | tr a-f A-F) date=$3 out=$4
echo "$v" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "bad version: $v" >&2; exit 2; }
echo "$sha" | grep -Eq '^[0-9A-F]{64}$' || { echo "bad sha256" >&2; exit 2; }
echo "$date" | grep -Eq '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' || { echo "bad date" >&2; exit 2; }
here=$(dirname "$0")
dir="$out/manifests/s/SultanovSolutions/TrayRemoteControl/$v"
mkdir -p "$dir"
for f in "$here"/SultanovSolutions.TrayRemoteControl*.yaml; do
  sed -e "s/{VERSION}/$v/g" -e "s/{SHA256}/$sha/" -e "s/{DATE}/$date/" "$f" > "$dir/$(basename "$f")"
done
echo "$dir"
