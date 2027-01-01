#!/bin/sh
# Releases main: bumps VERSION (unless this one was never tagged), tags it,
# deploys the API to the ThinkPad and the web to Vercel, and checks both.
# A release needs its "what is new" note in web/changelog/bg.json;
# --silent releases without one.
set -eu
silent=
case "${1-}" in
    --silent) silent=1 ;;
    "") ;;
    *) echo "usage: deploy/release.sh [--silent]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
[ "$(git branch --show-current)" = main ] || { echo "release from main" >&2; exit 1; }
git diff --quiet && git diff --cached --quiet || { echo "commit or stash first" >&2; exit 1; }
git pull -q --ff-only
# An unlinked web/ makes `vercel deploy` create a new project instead.
grep -q '"projectName":"dancho-web"' web/.vercel/project.json 2>/dev/null \
    || { echo "link web/ first: cd web && vercel link --project dancho-web --scope nbgn" >&2; exit 1; }

version=$(cat VERSION)
bump=
if git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
    version=$(echo "$version" | awk -F. '{ print $1 "." $2 "." $3 + 1 }')
    bump=1
fi
# Before anything is committed or tagged.
if [ -n "$silent" ]; then
    echo "silent release: $version is not checked for a what-is-new note"
else
    node web/scripts/check-changelog.mjs "$version"
fi
if [ -n "$bump" ]; then
    echo "$version" > VERSION
    git commit -q -m "Release $version" VERSION
fi
git tag -a "v$version" -m "v$version"
git push -q origin main "v$version"
commit=$(git rev-parse --short=7 HEAD)
echo "releasing $version ($commit)"

rsync -az --exclude .git --exclude target --exclude data --exclude ops --exclude web/node_modules \
    --exclude web/.next --exclude .venv ./ thinkpad:dancho-web/
# The host's /tmp is a small tmpfs other jobs fill; pip and the linker build on the data disk.
ssh thinkpad "cd ~/dancho-web && . ~/.cargo/env 2>/dev/null; mkdir -p data/tmp && export TMPDIR=\$HOME/dancho-web/data/tmp; .venv/bin/pip install -q -r deploy/requirements.txt \
    && DANCHO_WEB_COMMIT=$commit cargo build --release -q \
    && cp deploy/dancho-web.service ~/.config/systemd/user/ && systemctl --user daemon-reload \
    && systemctl --user restart dancho-web"
(cd web && vercel deploy --prod --yes --scope nbgn \
    --build-env NEXT_PUBLIC_VERSION="$version" --build-env NEXT_PUBLIC_COMMIT="$commit" >/dev/null)

sleep 3
health=$(curl -s https://api.dino-web.online/api/health)
echo "api: $health"
echo "$health" | grep -q "\"version\":\"$version\"" || { echo "the API is not on $version" >&2; exit 1; }
