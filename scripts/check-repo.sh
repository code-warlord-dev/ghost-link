#!/usr/bin/env bash
# Repository hygiene checks used locally and in CI.
set -euo pipefail

if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "check-repo: not inside a Git repository" >&2
  exit 1
fi

cd "$(git rev-parse --show-toplevel)"

errors=0
note_error() {
  printf '  [FAIL] %s\n' "$*" >&2
  errors=$((errors + 1))
}

printf 'Checking repository hygiene...\n'

# --- Required governance and safety files ----------------------------------
required_files=(
  AGENTS.md
  CHANGELOG.md
  CODE_OF_CONDUCT.md
  CONTRIBUTING.md
  Cargo.lock
  Cargo.toml
  LICENSE
  config/ghost-link.example.toml
  NEXT.md
  README.md
  SECURITY.md
  STATE.md
  deny.toml
  rust-toolchain.toml
  .editorconfig
  .env.example
  .gitattributes
  .gitleaks.toml
  .gitignore
  .gitmessage
  .githooks/pre-commit
  .github/CODEOWNERS
  .github/PULL_REQUEST_TEMPLATE.md
  .github/dependabot.yml
  .github/workflows/ci.yml
  .github/rulesets/main.json
  .github/rulesets/release-tags.json
  deploy/opencode/opencode.json
  deploy/systemd/ghost-linkd.service
  deploy/systemd/opencode.service
  docs/architecture.md
  docs/configuration.md
  docs/isolation.md
  docs/isolation/2026-12-29-bubblewrap-sandbox.md
  docs/roadmap.md
  docs/security.md
  docs/secrets.md
  scripts/check-config.py
  scripts/check-markdown.sh
  scripts/check-repo.sh
  scripts/check-pr-title.sh
  scripts/health-check.py
  scripts/isolation-check.sh
  scripts/telegram-report.py
)

for file in "${required_files[@]}"; do
  if [[ ! -f "$file" ]]; then
    note_error "required file is missing: $file"
  fi
done

# --- Forbidden tracked files ------------------------------------------------
# These should be ignored by .gitignore; this catches `git add -f` mistakes.
sanitized_secret_regex='(^|/)(id_rsa|id_ed25519|id_ecdsa|id_dsa)[^/]*$|(^|/)\.envrc$|(^|/)config/[^/]*\.local\.[^/]+$|\.(pem|key|p12|pfx|jks|keystore|secret|token|db|sqlite|sqlite3)$'
while IFS= read -r -d '' file; do
  case "$file" in
    .env.example)
      ;;
    .env | .env.* | secrets/* | .secrets/* | .ssh/*)
      note_error "forbidden secret/runtime path is tracked: $file"
      ;;
    target/* | node_modules/*)
      note_error "build artifact path is tracked: $file"
      ;;
    *)
      if printf '%s\n' "$file" | grep -Eq "$sanitized_secret_regex"; then
        note_error "forbidden secret/runtime file is tracked: $file"
      fi
      ;;
  esac
done < <(git ls-files -z)

# --- Merge conflict markers ------------------------------------------------
if conflicts="$(git grep -nIE '^(<<<<<<<|>>>>>>>)( |$)|^=======$' -- . 2>/dev/null)"; then
  note_error "merge conflict markers found:"
  printf '%s\n' "$conflicts" | sed 's/^/    /' >&2
fi

# --- Executable bits --------------------------------------------------------
for file in scripts/*.sh scripts/*.py .githooks/pre-commit; do
  if [[ -f "$file" && ! -x "$file" ]]; then
    note_error "file must be executable (chmod +x): $file"
  fi
done

if ((errors > 0)); then
  printf 'Repository hygiene failed with %d error(s).\n' "$errors" >&2
  exit 1
fi

printf 'Repository hygiene checks passed.\n'
