#!/usr/bin/env bash
# Validate a pull request title as a Conventional Commit subject.
# Usage: scripts/check-pr-title.sh "feat(tg): add private-chat filter"
set -euo pipefail

title="${1:-}"
max_length="${PR_TITLE_MAX_LENGTH:-100}"
types='feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert'
pattern="^(${types})(\([a-z0-9][a-z0-9._/-]*\))?!?: [^[:space:]].*$"

if [[ -z "$title" ]]; then
  echo "PR title is empty." >&2
  exit 1
fi

if [[ ! "$title" =~ $pattern ]]; then
  cat >&2 <<'EOF'
PR title must follow Conventional Commits:

  <type>(<scope>): <summary>

Allowed types: feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert
Scope is optional, lowercase (for example: tg, opencode, core, store, ci, docs).
A breaking change may use "!" before the colon: feat(core)!: drop legacy api.
The summary must start with a non-space character.

Examples:
  feat(tg): add private-chat filter
  fix(core): prevent duplicate prompts after restart
  docs: describe the permission flow
EOF
  exit 1
fi

if (( ${#title} > max_length )); then
  echo "PR title is ${#title} characters; the limit is ${max_length}." >&2
  exit 1
fi

if [[ "$title" =~ \.$ ]]; then
  echo "PR title must not end with a period." >&2
  exit 1
fi

printf 'PR title OK: %s\n' "$title"
