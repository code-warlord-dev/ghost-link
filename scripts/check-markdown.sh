#!/usr/bin/env bash
# Run the exact CI Markdown linter locally via Deno or Node.js/npx.
set -euo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd)
cd "$ROOT"

if command -v deno >/dev/null 2>&1; then
  exec deno run -A npm:markdownlint-cli2@0.25.0 "$@"
fi

if command -v npx >/dev/null 2>&1; then
  exec npx --yes markdownlint-cli2@0.25.0 "$@"
fi

printf '%s\n' 'check-markdown: markdownlint-cli2@0.25.0 requires Deno or Node.js/npx' >&2
exit 2
