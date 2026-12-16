#!/usr/bin/env bash
set -euo pipefail
: "${CNOX_SERVER:?Set the CNox HTTPS origin}"
: "${CNOX_API_KEY:?Set a scoped CNox API key}"
curl --fail-with-body -sS "$CNOX_SERVER/api/v1/notifications" \
  -H "Authorization: Bearer $CNOX_API_KEY" -H 'Content-Type: application/json' \
  --data-binary @-
