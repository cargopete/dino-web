#!/usr/bin/env bash
set -euo pipefail
set +x
if [[ $# != 1 ]]; then
  echo 'Usage: feedback-since.sh <iso timestamp>' >&2
  exit 2
fi
: "${DANCHO_WEB_URL:?Set DANCHO_WEB_URL to the server origin}"
: "${DANCHO_ADMIN_COOKIE_FILE:?Set DANCHO_ADMIN_COOKIE_FILE to an admin session cookie jar}"
curl --silent --show-error --fail --get \
  --cookie "$DANCHO_ADMIN_COOKIE_FILE" \
  --data-urlencode "since=$1" \
  "${DANCHO_WEB_URL%/}/api/admin/feedback"
printf '\n'
