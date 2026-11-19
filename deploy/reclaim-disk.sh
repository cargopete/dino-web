#!/bin/sh
# Reclaims scratch left by document builds, OCR and LibreOffice.
#
# Safe while the server is running. It removes only dancho scratch (page
# images, job directories, fetched files) and LibreOffice headless leftovers
# in the temp directory that have not been touched for an hour. A book that
# is still being read is younger than that and is left alone.
#
# After stopping the service, pass --all to remove the younger ones too:
#
#   systemctl --user stop dancho-web
#   deploy/reclaim-disk.sh --all
#   systemctl --user start dancho-web
#
# The data directory is not touched: the database, uploads and downloads stay.
# User journal data above 200 MB is vacuumed, which is the log the service writes.
set -eu

minutes=60
if [ "${1:-}" = "--all" ]; then
  minutes=
elif [ $# -gt 0 ]; then
  echo "usage: deploy/reclaim-disk.sh [--all]" >&2
  exit 2
fi

list=$(mktemp)
trap 'rm -f "$list"' EXIT

collect() {
  dir=$1
  [ -d "$dir" ] || return 0
  if [ -n "$minutes" ]; then
    find "$dir" -mindepth 1 -maxdepth 1 \( \
        -name 'dancho-*' -o -name 'lu*.tmp' -o -name 'OSL_PIPE_*' \
      \) -mmin "+$minutes" -print
  else
    find "$dir" -mindepth 1 -maxdepth 1 \( \
        -name 'dancho-*' -o -name 'lu*.tmp' -o -name 'OSL_PIPE_*' \
      \) -print
  fi
}

collect "${TMPDIR:-/tmp}" > "$list"
if [ "${TMPDIR:-/tmp}" != /tmp ]; then
  collect /tmp >> "$list"
fi
sort -u "$list" -o "$list"

freed=0
removed=0
while IFS= read -r path; do
  [ -n "$path" ] || continue
  kb=$(du -sk "$path" 2>/dev/null | awk '{ print $1 }')
  kb=${kb:-0}
  rm -rf -- "$path"
  echo "removed $path ($kb KB)"
  freed=$((freed + kb))
  removed=$((removed + 1))
done < "$list"

if command -v journalctl >/dev/null 2>&1; then
  journalctl --user --vacuum-size=200M || true
fi

echo "reclaimed $removed paths, about $freed KB"
