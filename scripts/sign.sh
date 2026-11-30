#!/usr/bin/env bash
# Submits to addons.mozilla.org with your own API key, which is asked for and
# never stored. Usage: scripts/sign.sh listed|unlisted
set -euo pipefail
cd "$(dirname "$0")/.."

channel=${1:-}
if [[ "$channel" != listed && "$channel" != unlisted ]]; then
  echo "usage: $0 listed|unlisted" >&2
  exit 2
fi
if [[ -n "$(git status --porcelain)" ]]; then
  echo "Commit first: reviewers get the committed source." >&2
  exit 1
fi

./scripts/build.sh
git archive --format=zip --prefix=ebbtide/ -o dist/source.zip HEAD

if [[ -z "${WEB_EXT_API_KEY:-}" ]]; then
  read -rp "JWT issuer: " WEB_EXT_API_KEY
fi
if [[ -z "${WEB_EXT_API_SECRET:-}" ]]; then
  read -rsp "JWT secret (hidden): " WEB_EXT_API_SECRET
  echo
fi
export WEB_EXT_API_KEY WEB_EXT_API_SECRET

# Listed versions may wait on review, so don't hold the terminal for those.
wait=900000
[[ "$channel" == listed ]] && wait=0
npx --yes web-ext@10.8.0 sign \
  --no-config-discovery \
  --source-dir dist/extension \
  --artifacts-dir dist/signed \
  --channel "$channel" \
  --amo-metadata "amo/$channel.json" \
  --upload-source-code dist/source.zip \
  --approval-timeout "$wait"
