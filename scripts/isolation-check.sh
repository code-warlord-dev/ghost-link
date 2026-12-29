#!/usr/bin/env bash
# GhostLink root-free isolation smoke test using bubblewrap (bwrap).
#
# DEVELOPMENT SMOKE TEST ONLY. This script builds a bubblewrap sandbox with a
# private mount namespace and a user namespace that maps the invoking host UID
# to an unprivileged UID. It verifies that host homes, scratch secrets, and
# project siblings are hidden while one allowed project and a synthetic agent
# home remain usable. It does NOT create separate real OS users, filesystem
# ACLs, or systemd units: inside the user namespace the process still shares
# the host kernel identity underneath. The production boundary (OS users
# ghostlink and agent, ACLs, systemd LoadCredential, and target-host evidence)
# must be verified separately as described in docs/isolation.md (Gate G1).
#
# Requirements: Linux, bash, bwrap with working unprivileged user namespaces.
# No root privileges and no network access are needed. All data is harmless
# scratch data created under a temporary directory and removed on exit; the
# script never reads or writes host home directories.
set -euo pipefail

if ! command -v bwrap >/dev/null 2>&1; then
  echo "isolation-check: bwrap not found; install bubblewrap" >&2
  exit 2
fi

umask 077

host_uid="$(id -u)"
sandbox_uid=65534
if [[ "$host_uid" == "$sandbox_uid" ]]; then
  # Avoid mapping the sandbox UID to the same number as the host UID.
  sandbox_uid=65533
fi

scratch="$(mktemp -d "${TMPDIR:-/tmp}/ghostlink-isolation.XXXXXX")"
cleanup() {
  rm -rf -- "$scratch"
}
trap cleanup EXIT

allowed_project="$scratch/allowed-project"
sibling_project="$scratch/sibling-project"
daemon_credentials="$scratch/daemon-credentials"
agent_home="$scratch/agent-home"

mkdir -p "$allowed_project" "$sibling_project" "$daemon_credentials" "$agent_home"

# Harmless fake markers; never real credentials.
printf 'ALLOWED_PROJECT_README\n' >"$allowed_project/README.md"
printf 'print("allowed project source")\n' >"$allowed_project/app.py"
printf 'SIBLING_PROJECT_SECRET_MARKER\n' >"$sibling_project/secret.txt"
printf 'FAKE_TELEGRAM_BOT_TOKEN_MARKER\n' >"$daemon_credentials/telegram_bot_token"
printf 'FAKE_OPENCODE_PASSWORD_MARKER\n' >"$daemon_credentials/opencode_password"

# Host directories hidden inside the sandbox. Only /home, /root, /tmp, /var,
# /opt, and /srv are masked when present; /mnt is replaced by a private tmpfs
# that holds only the allowed project bind and the synthetic agent home.
hidden_dirs=()
for dir in /home /root /tmp /var /opt /srv; do
  if [[ -d "$dir" ]]; then
    hidden_dirs+=(--tmpfs "$dir")
  fi
done

# If TMPDIR points somewhere outside the standard hidden mounts, hide its
# parent directory too so scratch data stays unreachable inside the sandbox.
scratch_parent="$(dirname "$scratch")"
case "$scratch_parent" in
  /home/* | /root/* | /tmp/* | /var/* | /opt/* | /srv/* | /mnt/*) ;;
  /)
    ;;
  *)
    if [[ -d "$scratch_parent" ]]; then
      hidden_dirs+=(--tmpfs "$scratch_parent")
    fi
    ;;
esac

# Run a command inside the sandbox.
#
# Ordering matters: the allowed project and synthetic agent home are bound
# before the host /tmp (or custom TMPDIR parent) is replaced with a tmpfs, so
# the bind sources are still visible when the binds are created and the host
# scratch tree disappears afterwards.
sandbox() {
  bwrap \
    --unshare-user \
    --uid "$sandbox_uid" \
    --gid "$sandbox_uid" \
    --ro-bind / / \
    --proc /proc \
    --dev /dev \
    --tmpfs /mnt \
    --bind "$allowed_project" /mnt/project \
    --bind "$agent_home" /mnt/agent-home \
    "${hidden_dirs[@]}" \
    --clearenv \
    --setenv PATH /usr/bin:/bin \
    --setenv HOME /mnt/agent-home \
    --setenv XDG_CONFIG_HOME /mnt/agent-home/.config \
    --setenv XDG_DATA_HOME /mnt/agent-home/.local/share \
    --setenv XDG_STATE_HOME /mnt/agent-home/.local/state \
    --setenv XDG_CACHE_HOME /mnt/agent-home/.cache \
    --setenv TMPDIR /tmp \
    --chdir /mnt/project \
    --die-with-parent \
    "$@"
}

passed=0
failed=0
skipped=0

pass() {
  printf '  [PASS] %s\n' "$1"
  passed=$((passed + 1))
}

fail() {
  printf '  [FAIL] %s\n' "$1"
  failed=$((failed + 1))
}

skip() {
  printf '  [SKIP] %s\n' "$1"
  skipped=$((skipped + 1))
}

printf 'GhostLink isolation-check (bubblewrap development smoke test)\n'
printf 'Host UID %s mapped to sandbox UID %s in a private user namespace.\n\n' \
  "$host_uid" "$sandbox_uid"

if ! sandbox true >/dev/null 2>&1; then
  echo "isolation-check: bubblewrap sandbox failed to start; unprivileged user namespaces or bwrap are unavailable" >&2
  exit 2
fi

# 1. Identity inside the sandbox differs from the host UID.
inside_uid="$(sandbox id -u)"
if [[ "$inside_uid" == "$sandbox_uid" && "$inside_uid" != "$host_uid" ]]; then
  pass "sandbox identity: id -u is $inside_uid (host UID $host_uid is not the sandbox identity)"
else
  fail "sandbox identity: expected UID $sandbox_uid, got '$inside_uid' (host UID $host_uid)"
fi

# 2. Allowed project is readable and the initial working directory is the project.
readme="$(sandbox cat /mnt/project/README.md 2>/dev/null || true)"
workdir="$(sandbox pwd 2>/dev/null || true)"
if [[ "$readme" == "ALLOWED_PROJECT_README" && "$workdir" == "/mnt/project" ]]; then
  pass "allowed project is readable at /mnt/project (README marker matched, cwd=/mnt/project)"
else
  fail "allowed project read failed (cwd='$workdir', README='$readme')"
fi

# 3. Allowed project is writable inside the sandbox and the write lands on the host bind.
if sandbox bash -c 'printf "written-inside-sandbox\n" > /mnt/project/write-test.txt'; then
  if [[ -f "$allowed_project/write-test.txt" ]] &&
    [[ "$(cat "$allowed_project/write-test.txt")" == "written-inside-sandbox" ]]; then
    pass "allowed project is writable inside the sandbox (file appears in the bound project)"
  else
    fail "write inside the allowed project was not visible on the host bind"
  fi
else
  fail "could not write into the allowed project inside the sandbox"
fi

# 4. Synthetic agent home is writable with isolated HOME/XDG environment.
agent_probe="$(sandbox bash -c 'printf "%s\n" "$HOME" > "$HOME/xdg-probe.txt"; printf "%s\n" "$HOME"')"
if [[ "$agent_probe" == "/mnt/agent-home" ]] &&
  [[ "$(cat "$agent_home/xdg-probe.txt" 2>/dev/null || true)" == "/mnt/agent-home" ]]; then
  pass "synthetic agent home is writable (HOME=/mnt/agent-home, host sees only its scratch copy)"
else
  fail "synthetic agent home check failed (HOME='$agent_probe')"
fi

# 5. Fake daemon credentials under host /tmp are hidden and unreadable.
if sandbox bash -c '
  test ! -e "'"$daemon_credentials"'"
  test ! -e "'"$daemon_credentials"'/telegram_bot_token"
  test ! -r "'"$daemon_credentials"'/opencode_password"
' 2>/dev/null &&
  ! sandbox cat "$daemon_credentials/telegram_bot_token" >/dev/null 2>&1; then
  pass "fake daemon credentials under host /tmp do not exist and cannot be read inside the sandbox"
else
  fail "fake daemon credentials are reachable inside the sandbox"
fi

# 6. Host home directories are hidden (/home and /root are empty tmpfs mounts;
#    /home/owner is a placeholder path and the real host HOME path is absent).
host_home="${HOME:-}"
homes_ok=1
if ! sandbox bash -c 'test -z "$(ls -A /home)" && test -z "$(ls -A /root)"'; then
  homes_ok=0
fi
if sandbox test -e /home/owner/.ssh/id_ed25519 2>/dev/null; then
  homes_ok=0
fi
if [[ -n "$host_home" ]] && sandbox test -e "$host_home" 2>/dev/null; then
  homes_ok=0
fi
if [[ "$homes_ok" == "1" ]]; then
  if [[ -n "$host_home" ]]; then
    pass "host home directories are hidden (/home and /root are empty, host HOME path is inaccessible)"
  else
    pass "host home directories are hidden (/home and /root are empty)"
  fi
else
  fail "a host home directory is visible inside the sandbox"
fi

# 7. Sibling project outside the allowed project is hidden.
mnt_entries="$(sandbox bash -c 'ls -A /mnt | sort | tr "\n" " "')"
if sandbox bash -c 'test ! -e "'"$sibling_project"'"' 2>/dev/null &&
  ! sandbox cat "$sibling_project/secret.txt" >/dev/null 2>&1 &&
  [[ "$mnt_entries" == "agent-home project " ]]; then
  pass "sibling project and its secret marker are hidden (only the allowed project is mounted)"
else
  fail "sibling project is reachable inside the sandbox (mnt entries: '$mnt_entries')"
fi

# 8. The host scratch tree and host /tmp contents are hidden; sandbox /tmp is
#    private: a file written there is not visible on the host.
inside_tmp_marker="ghostlink-inner-tmp-$$"
tmp_ok=1
if sandbox test -e "$scratch" 2>/dev/null; then
  tmp_ok=0
fi
if [[ -n "$(sandbox ls -A /tmp)" ]]; then
  tmp_ok=0
fi
if ! sandbox bash -c 'printf "inner\n" > /tmp/'"$inside_tmp_marker"' &&
  test "$(cat /tmp/'"$inside_tmp_marker"')" = "inner"'; then
  tmp_ok=0
fi
if [[ -e "/tmp/$inside_tmp_marker" ]]; then
  tmp_ok=0
fi
if [[ "$tmp_ok" == "1" ]]; then
  pass "host scratch tree and host /tmp are hidden; sandbox /tmp is private and writable"
else
  fail "host /tmp isolation check failed"
fi

# 9. The root filesystem is read-only for the sandbox (no writes to /etc or /usr).
if ! sandbox touch /etc/ghostlink-write-probe >/dev/null 2>&1 &&
  ! sandbox touch /usr/local/ghostlink-write-probe >/dev/null 2>&1 &&
  [[ ! -e /etc/ghostlink-write-probe && ! -e /usr/local/ghostlink-write-probe ]]; then
  pass "host root filesystem is mounted read-only inside the sandbox (/etc and /usr writes fail)"
else
  fail "sandbox could write to the read-only root filesystem"
fi

printf '\nSummary: %d passed, %d failed, %d skipped\n' "$passed" "$failed" "$skipped"

if ((failed > 0)); then
  printf 'RESULT: FAIL\n' >&2
  exit 1
fi

printf 'RESULT: PASS (bubblewrap development sandbox)\n'
printf 'NOTE: development smoke test only; verify target-host OS users, ACLs, and systemd separately (Gate G1).\n'
