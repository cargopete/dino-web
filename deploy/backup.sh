#!/usr/bin/env bash
# Nightly copy of dancho web's data to the Helsinki box.
# The key is accepted there only from this machine's tailnet address and only
# for write-only rrsync into /root/backups/dancho-web, so it can add, not read.
set -euo pipefail

data="$HOME/dancho-web/data"
key="$HOME/.ssh/dancho-backup"
dest="root@89.167.109.4"
stamp=$(date -u +%Y%m%dT%H%M%SZ)
snapshot=$(mktemp --suffix=.sqlite)
trap 'rm -f "$snapshot"' EXIT

# SQLite's own backup, so a write in progress cannot tear the copy.
python3 - "$data/dancho-web.sqlite" "$snapshot" <<'PY'
import sqlite3, sys
src = sqlite3.connect(sys.argv[1])
dst = sqlite3.connect(sys.argv[2])
src.backup(dst)
dst.close()
PY

ssh_cmd="ssh -i $key -o IdentitiesOnly=yes -o BatchMode=yes"
rsync -e "$ssh_cmd" "$snapshot" "$dest:db/dancho-web-$stamp.sqlite"
# Images are never changed once written, so only new ones travel.
rsync -a -e "$ssh_cmd" "$data/files/" "$dest:files/"
echo "backed up $stamp"
