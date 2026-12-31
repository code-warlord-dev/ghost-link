# Operator runbook: "bot is silent" and laptop/systemd operations

Operational guide for the laptop/systemd deployment of GhostLink. The verified target host runs the
binary from main `03df7c2` with SQLite schema v8. After the 2026-12-31 live smoke the units are
installed but **inactive and disabled at boot**, the mock provider and test credentials remain
configured, and production decisions (real provider, credential rotation, boot enablement, and local
bridge co-existence) are still open. This document is operational guidance, not a
production-readiness claim. See [Isolation and sandbox](isolation.md) and the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).

Run `sudo`/`pkexec` and credential or state operations from a local console, never through Telegram
chat. Never send passwords, tokens, or credential files through Telegram, and never paste raw private
logs, real IDs, hostnames, personal paths, or message content into chat, issues, or pull requests.

## 1. Quick status checks (read-only)

All commands in this section only inspect state; they do not start, stop, or modify services.

### Service and unit state

```bash
systemctl status ghost-linkd.service opencode.service --no-pager
systemctl is-active ghost-linkd.service opencode.service
systemctl is-enabled ghost-linkd.service opencode.service
systemctl show -p Id -p ActiveState -p SubState -p Type -p MainPID -p NRestarts \
  -p Result -p ExecMainStatus ghost-linkd.service opencode.service

# Run as the owner's local login user (not root), since this is a user unit.
systemctl --user is-active ghostlink-telegram-bridge.service
```

Expected state after the smoke cleanup: `ghost-linkd.service` and `opencode.service` are `inactive`
and `disabled` (enablement at boot is an open decision), while the owner's local Telegram TUI bridge
may be active. `ghost-linkd.service` is `Type=notify` with `WatchdogSec=60`; `opencode.service` is
`Type=simple`. When active, `MainPID` is non-zero and `NRestarts` counts automatic restarts. A clean
stop reports `Result=success` and `ExecMainStatus=0`; crashes or watchdog kills report
`Result=watchdog`, `signal`, or `exit-code` and increment `NRestarts`. Stopping
`opencode.service` has a known exit-code quirk described in
[Service stop, start, and restart](#service-stop-start-and-restart).

### Sanitized journal review

```bash
journalctl -u ghost-linkd.service -u opencode.service --since "1 hour ago" --no-pager

journalctl -u ghost-linkd.service --since "1 hour ago" --no-pager \
  | grep -E 'daemon ready|polling iteration failed|waiting to reconnect OpenCode event stream|restart notice|outbox|sleep inhibitor|stale message|offline gap|clean shutdown'
```

If journal access is denied, run locally as root/admin. Logs follow the redacted logging policy, but
raw output can still contain local identifiers (for example chat, update, run, or session IDs) or
paths. Sanitize excerpts before sharing and never paste raw output into chat or issues.

### Loopback listeners and OpenCode health

```bash
# Run locally as root/admin to see process names.
ss -ltnp '( sport = :4096 or sport = :14099 or sport = :49374 )'

# Unauthenticated health check: expect HTTP 401 (server up, auth enforced).
curl -sS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:4096/api/info

# Authenticated health check: expect HTTP 200 (JSON API); run locally and never print the password.
read -r -s OPENCODE_PASSWORD < <(sudo cat /etc/ghostlink/credentials/opencode_password)
curl -sS -o /dev/null -w '%{http_code}\n' --user "opencode:${OPENCODE_PASSWORD}" \
  http://127.0.0.1:4096/api/info
unset OPENCODE_PASSWORD
```

Expected: OpenCode 2.7.0 listens only on loopback `127.0.0.1:4096` when active; `127.0.0.1:14099`
listens only while the test-only loopback mock LLM is running (it is stopped after the smoke).
`Connection refused` on `4096` means OpenCode is not listening. Port `49374` belongs to an unrelated,
pre-existing OpenCode instance: leave it untouched and do not kill or reconfigure it.

### Runtime state markers (optional, read-only)

If `sqlite3` is available, the numeric lifecycle markers can be queried without modifying state:

```bash
sudo -u ghostlink sqlite3 -readonly /var/lib/ghostlink/ghost-link.db \
  "SELECT key, value FROM runtime_state ORDER BY key;"
```

Expected keys are numeric only: `clean_shutdown` (`1` after a graceful stop, `0` while running or
after an unclean exit), `last_poll_at` (Unix seconds of the last successful Telegram poll), and
`last_started_at` (Unix ms). Never dump other tables or copy the database into chat, issues, or logs;
it contains private conversation state.

## 2. "Bot is silent" triage flow

Work through the steps in order and stop when the cause is identified. A single warning or lifecycle
notice is often expected behavior, not a fault.

### Check which process owns the bot token

The owner's local Telegram TUI bridge (`ghostlink-telegram-bridge.service`, a user-local operational
script outside this repository) and `ghost-linkd.service` share the same bot token. Telegram allows
only one long-polling consumer per bot token: running both causes polling conflicts (`409 Conflict`
or dropped/duplicated updates) and makes the bot silent or erratic.

```bash
systemctl --user is-active ghostlink-telegram-bridge.service
systemctl is-active ghost-linkd.service
```

Only one should be `active`. If both are active, perform a coordinated handoff in a planned window:
stop one before starting the other. Handing ownership to the daemon:

```bash
# Run the --user command as the owner's login user.
systemctl --user stop ghostlink-telegram-bridge.service
sudo systemctl start ghost-linkd.service
```

Handing ownership back to the local bridge after a clean daemon stop:

```bash
sudo systemctl stop ghost-linkd.service
systemctl --user start ghostlink-telegram-bridge.service
```

Do not start both "just to test". If neither poller is active (the current default after cleanup),
a silent bot is expected rather than a failure.

### Check ghost-linkd service state, watchdog, and restarts

```bash
systemctl status ghost-linkd.service --no-pager
systemctl show -p ActiveState -p SubState -p MainPID -p NRestarts -p Result \
  -p ExecMainStatus -p WatchdogUSec ghost-linkd.service
```

- **Inactive/dead (and disabled):** expected unless someone started it. Start only in a planned
  window after confirming the local bridge is stopped: `sudo systemctl start ghost-linkd.service`.
  The unit has `Wants=opencode.service` and `After=opencode.service`, so starting it also starts
  `opencode.service` if needed; verify OpenCode separately.
- **Active and ready:** the daemon sends `READY=1` only after credentials, Telegram setup, lifecycle
  markers, the outbox worker, and background tasks are ready. Look for `daemon ready`,
  `outbox worker started`, and `OpenCode event stream connected` in the sanitized journal. If the
  service is active and the bot is still silent, continue with token ownership, network/OpenCode
  checks, and pending confirmations.
- **Failed:** inspect the sanitized journal for the failure (`journalctl -u ghost-linkd.service -b
  --no-pager`), understand and fix the cause (for example a missing credential file, invalid
  configuration, or a state-directory/single-instance lock conflict), then start it. Run
  `sudo systemctl reset-failed ghost-linkd.service` only after understanding the failure; it clears
  systemd's failed state but does not fix the cause. Do not run a second `ghost-linkd` manually
  alongside the service, and do not loop `reset-failed`/`start` blindly.
- **Watchdog/restart behavior:** `ghost-linkd.service` uses `Type=notify`, `NotifyAccess=main`,
  `WatchdogSec=60` (the daemon pings about every 20 seconds), `TimeoutStartSec=30`,
  `TimeoutStopSec=20`, `Restart=on-failure`, and `RestartSec=5`. If the daemon hangs, systemd kills
  it (`Result=watchdog`, usually `SIGABRT`) and restarts it after 5 seconds; `NRestarts` increments
  and `MainPID` changes. A crash (`kill -9`, OOM, watchdog timeout) leaves the unclean marker and
  produces a crash-restart notice on the next startup. A clean stop exits 0 and is not restarted.

### Network, Telegram backoff, and OpenCode connectivity

- **Telegram long polling/network:** transient failures log `polling iteration failed; backing off`
  with `backoff_secs` (starting at 1 second and doubling up to 30 seconds). Successful polls reset
  the backoff; a single warning after network loss or wake is expected. Telegram outage, network drop,
  or a token polling conflict can cause this. For a transient outage, wait for recovery. Investigate
  further if the warning persists without bot responses, and re-check token ownership if both pollers
  were started. Never print or paste the bot token while checking.
- **OpenCode on `127.0.0.1:4096`:** the daemon can start while OpenCode is unreachable and returns
  honest errors in `/status`. If OpenCode restarts or goes offline, `ghost-linkd` remains active and
  logs SSE errors followed by `waiting to reconnect OpenCode event stream` with `backoff_ms`; after
  reconnecting it reconciles active runs and open confirmations. Check the 401/200 health endpoints
  above and `systemctl status opencode.service`; start `opencode.service` in a planned window if
  needed. `opencode.service` stays `Type=simple` with `Restart=on-failure`/`RestartSec=5` and no
  watchdog because OpenCode 2.7.0 does not implement `sd_notify`. Keep port `49374` untouched.
- **Mock provider on `14099`:** relevant only while the test-only loopback mock LLM is running (for
  example during a verification run). It is not part of production and is normally stopped with the
  port closed.

### Crash-restart notice (`clean_shutdown=0`) vs clean stop (`clean_shutdown=1`)

The daemon persists `runtime_state.clean_shutdown`: `0` while running or after an unclean exit, `1`
after a graceful stop.

- **Clean stop/restart:** SIGTERM/SIGINT triggers cooperative shutdown. The journal logs
  `shutdown signal received; stopping tasks`, `outbox worker stopped`, and
  `clean shutdown marker recorded`; the daemon sends `STOPPING=1`, writes `clean_shutdown=1`, and
  exits 0. The next startup sends no crash notice.
- **Unclean exit (crash, `kill -9`, watchdog kill, power loss):** the marker remains `0`. On the next
  startup the journal logs `previous daemon run did not shut down cleanly; restart notice
  processed`, and the daemon enqueues **one** deduplicated, content-free notice per allowlisted
  private chat through the durable outbox: `GhostLink restarted after an unexpected shutdown. Active
  runs and pending confirmations will be reconciled.` (`RESTART_AFTER_CRASH_NOTICE`). A single
  notice after a crash is expected. Repeated notices mean repeated restarts or a crash loop: check
  `NRestarts`, `Result`, and the sanitized journal, and fix the cause instead of repeatedly clearing
  failed state. First start and clean restarts do not emit the notice.

### Stale-message confirmation and >24-hour offline-gap notice

Both are expected recovery behaviors, not bugs:

- **Stale inbound message:** if `message.date` is older than `timeouts.stale_message_secs` (default
  `300` seconds), the daemon does not execute the message silently. It logs
  `stale message requires confirmation` and shows the full original message (or a
  `stale-message-*.txt` document before the buttons when long) with one-time **Send anyway** /
  **Discard** buttons that expire after `timeouts.confirmation_ttl_secs` (default `300` seconds).
  Send anyway dispatches once through the normal path; Discard (or expiry) discards it without
  execution. If a message is still needed after expiry, resend it manually; prompts are never
  auto-replayed.
- **Offline gap over 24 hours:** the first successful Telegram poll records `last_poll_at` in
  `runtime_state`. If the gap since the previous successful poll is strictly greater than 24 hours
  (86,400 seconds), the next successful poll logs `offline gap over 24 hours detected; notice
  enqueued` and enqueues one deduplicated outbox notice per allowlisted private chat: `GhostLink was
  offline for more than 24 hours. Telegram may have dropped updates sent during that time. Older
  messages that still arrive will be confirmed before running.` Failed polls do not advance
  `last_poll_at`; first start, gaps of 24 hours or less, and repeated polls/restarts for the same
  incident do not duplicate it. This is expected, not a crash or missed-message error. Stale messages
  that still arrive are confirmed normally.

### Pending permissions and forms can block a run

An active run can wait on an OpenCode permission request or form/question and will not progress until
answered in Telegram. Use the Telegram UI: Once / Always / Deny for permissions, option buttons,
Cancel, or free-text answers for forms. `/cancel` (`/stop`) interrupts the active run and clears
queued prompts. Do not approve or answer through OpenCode directly, edit OS permissions, or bypass
the sandbox; approvals and form answers stay one-time and TTL-limited, expiry auto-denies/cancels
once, and stale keyboards are cleaned up. On startup and SSE reconnect, pending confirmations are
reconciled fail-safe: missed cards are recovered, stale local actions absent server-side are
cleared, and read errors preserve local progress without automatic approvals or answers. If a run
looks stuck, check `/status` pending counts and the sanitized journal; never resend prompts
automatically.

### Durable outbox: final answers and notices retry automatically

Final answers, notices (including crash and offline-gap notices), and run notices are stored in the
SQLite `outbox` table and delivered by a background worker in strict FIFO order. The worker retries
network failures/timeouts/5xx with bounded backoff, honors Telegram HTTP 429 `retry_after`, recovers
interrupted sends on startup, and scrubs terminal payloads. Pending rows survive restarts and
graceful stops, so a delayed final answer after network loss or sleep is retried without operator
action — do not resend the prompt. Interactive keyboards, callback answers, and streaming drafts are
direct/ephemeral and are not retried through the outbox; actions and approvals are never outboxed or
retried, so a decision cannot be duplicated. See [Architecture](architecture.md) and
[Configuration](configuration.md) for details.

## 3. Laptop and service operations

### Service stop, start, and restart

```bash
sudo systemctl stop ghost-linkd.service
sudo systemctl start ghost-linkd.service
sudo systemctl restart ghost-linkd.service

sudo systemctl stop opencode.service
sudo systemctl start opencode.service
```

Starting `ghost-linkd.service` also pulls in `opencode.service` through `Wants=opencode.service` and
orders after it; the daemon tolerates OpenCode being unreachable at startup and reconnects/reconciles
once it is up. Before starting or restarting the daemon while the local TUI bridge is active, stop
the bridge first and confirm only one bot-token poller runs. Prefer a quiet window for maintenance;
active runs and pending confirmations are reconciled on startup, but an in-flight request can be
interrupted (use `/cancel` in Telegram first if appropriate).

Expected clean shutdown evidence:

- journal lines `shutdown signal received; stopping tasks`, `outbox worker stopped`, and
  `clean shutdown marker recorded`;
- `STOPPING=1` sent to systemd, exit code 0, `Result=success`, `ExecMainStatus=0`;
- `runtime_state.clean_shutdown=1`; systemd does not restart it (`Restart=on-failure` only restarts
  failures), and the next startup sends no crash notice.

If the process is killed or hangs instead, `clean_shutdown` remains `0`, systemd may restart it
after `RestartSec=5`, and the next startup emits the crash notice. Do not use `kill -9` for normal
maintenance.

**Known `opencode.service` stop quirk:** `systemctl stop opencode.service` can leave the unit with
`ActiveState=failed`, `Result=exit-code`, and `ExecMainStatus=143` (SIGTERM exit) until cleared. This
is a known minor unit issue, not a GhostLink crash. After a requested stop, clear it with
`sudo systemctl reset-failed opencode.service`. The optional follow-up `SuccessExitStatus=143` in
`deploy/systemd/opencode.service` has not been applied; do not weaken hardening to address it.

### Sleep/wake and `systemd-inhibit`

Expected behavior across suspend/wake, verified on the target host:

- `ghost-linkd.service` and `opencode.service` remain `active/running` with unchanged `MainPID`s,
  `NRestarts=0`, and `Result=success`; no crash notice is sent;
- one transient `WARN polling iteration failed ... backoff_secs=1` (and/or SSE reconnect logs) is
  expected after wake while networking recovers; it normally clears without intervention;
- post-wake Telegram `/status` responds with OpenCode connected, project/session/model intact, no
  active run, and expected pending counts.

Check `MainPID` and `NRestarts` before and after wake. If a PID changed or `NRestarts` incremented,
inspect the sanitized journal for a crash/watchdog event and expect a crash-restart notice. If
`/status` does not respond after network recovery, follow the triage flow.

While a run is active, `ghost-linkd` makes a best-effort request:
`systemd-inhibit --what=sleep --who=GhostLink --why="Active OpenCode run" --mode=block cat`. Under
the hardened `ghostlink` service user the live probe was honestly denied: the journal logged
`WARN sleep inhibitor exited early; continuing without sleep lock exit_code=Some(1)`, no GhostLink
sleep lock was held, and runs continued normally. This is current expected behavior; it means
suspend is not blocked during an active run. Manual probe (expected to be denied under the current
policy):

```bash
sudo -u ghostlink timeout 3 systemd-inhibit --what=sleep --who=GhostLink \
  --why="Active OpenCode run" --mode=block cat </dev/null || true
```

Do **not** weaken unit hardening (for example `User=ghostlink`, `ProtectSystem`, `ProtectHome`,
`NoNewPrivileges`, capability restrictions, or broad polkit rights) to force the sleep lock. Whether
to keep the honest denial or add a narrow polkit permission without weakening hardening is an open
policy decision; any change requires a narrow unit/polkit review, root-only backup,
`systemd-analyze verify`, and a fresh live check.

## 4. Credential and configuration hygiene

### Root-only credentials and systemd delivery

Production credentials are root-only source files read by systemd as root via `LoadCredential=` and
exposed read-only to each service under `$CREDENTIALS_DIRECTORY`. The daemon reads only its exposed
copies (or local-development environment fallbacks), never the root-only source files directly, and
never logs values.

| Path | Expected owner/mode | Purpose |
| --- | --- | --- |
| `/etc/ghostlink/credentials/telegram_bot_token` | `root:root 0600` (dir `0700`) | Telegram bot token source for `ghost-linkd` |
| `/etc/ghostlink/credentials/opencode_password` | `root:root 0600` (dir `0700`) | OpenCode password source for `ghost-linkd` |
| `/etc/opencode/credentials/opencode_password` | `root:root 0600` (dir `0700`) | Same OpenCode password source for `opencode.service` |
| `/etc/ghostlink/ghost-link.toml` | `root:ghostlink 0640` | Non-secret daemon configuration |
| `/etc/opencode/opencode.json` | `root:root 0644` | Non-secret OpenCode provider and permission config |
| `/var/lib/ghostlink/ghost-link.db` | `ghostlink:ghostlink 0600` (dir `0700`) | SQLite state; may contain private content |

Check metadata only, never content:

```bash
stat -c '%a %U:%G %n' /etc/ghostlink /etc/ghostlink/ghost-link.toml \
  /etc/ghostlink/credentials /etc/ghostlink/credentials/telegram_bot_token \
  /etc/ghostlink/credentials/opencode_password /etc/opencode \
  /etc/opencode/opencode.json /etc/opencode/credentials \
  /etc/opencode/credentials/opencode_password /var/lib/ghostlink \
  /var/lib/ghostlink/ghost-link.db
```

Rules:

- Never print, `cat`, echo, screenshot, or copy credential files or their contents into chat,
  issues, PRs, shell history, or logs. Edit them with a root-only editor or secret manager while
  preserving owner/mode. Never put credentials in TOML or repository `.env` files.
- Keep both `LoadCredential=` lines in `ghost-linkd.service` and the `LoadCredential=` line in
  `opencode.service`; missing source files make systemd refuse to start the unit.
- The local TUI bridge uses user-local credential files outside this repository. Keep them private
  and never copy them into the repo or chat.
- Validate configuration before restarting as the service user:
  `sudo -u ghostlink /usr/local/bin/ghost-linkd --config /etc/ghostlink/ghost-link.toml --check-config`.
  `--check-config` is side-effect free (no network, credentials, lock, state directory, or lifecycle
  markers) and validates strict TOML keys, allowlist shape, loopback URL, project directories, and
  timeouts. Keep the config non-secret; unknown keys fail fast.
- Back up before editing. Existing pre-upgrade and smoke backups are root-only under
  `/var/backups/ghostlink-4` (including `ghost-link.toml.pre-stale-smoke`); keep backup directories
  `0700` and files `0600` owned by root, outside the repository, and never attach them to chat or
  issues. Before changing `/etc/ghostlink/ghost-link.toml` or installed units, make a fresh root-only
  backup and verify: `--check-config` as `ghostlink` for config; after unit edits, run
  `sudo systemd-analyze verify /etc/systemd/system/ghost-linkd.service /etc/systemd/system/opencode.service`
  and `sudo systemctl daemon-reload`. Roll back from backup if validation or start fails. Never edit
  `/etc/ghostlink` or units without a backup and verification.

### Credential rotation outline (never print values)

- **Telegram bot token:** use a planned window and stop the pollers first (`ghost-linkd.service` and
  the local TUI bridge if active) so only one owner exists after rotation. In @BotFather use
  `/revoke` to obtain the new token, write it directly into the root-only `0600` file
  `/etc/ghostlink/credentials/telegram_bot_token` without echoing it, and update the local bridge's
  user-local token file if it shares the token. Start only one poller, verify the bot responds in
  Telegram (or an authenticated Bot API `getMe` call without printing the token), and confirm the
  old token is rejected (HTTP 401). Never paste either token into logs, chat, issues, or shell
  history. If a token leaked, rotate first and follow [Secrets](secrets.md#leak-response).
- **OpenCode password:** generate a new high-entropy random value locally and update both
  `/etc/opencode/credentials/opencode_password` and `/etc/ghostlink/credentials/opencode_password`
  identically (root-only `0600`, without printing). Restart `opencode.service` and
  `ghost-linkd.service` in a planned window, verify `/api/info` returns 401 with the old value and
  200 with the new one, then unset shell variables. Record the verified rotation.
- **Local TUI bridge credentials:** user-local files outside the repository; update them in the same
  window as the shared bot token and never commit or paste them.

### Open production decisions

The target deployment still uses the test-only mock provider and test credentials, and the units are
inactive and disabled at boot. Before production use:

- replace the mock provider in `/etc/opencode/opencode.json` with a real trusted provider while
  preserving the 10-rule permission baseline from
  [`deploy/opencode/opencode.json`](../deploy/opencode/opencode.json) unchanged; never add `--auto`
  or relax rules;
- decide whether to keep or rotate the test bot token and credentials, and rotate them if needed;
- decide whether to enable `ghost-linkd.service` and `opencode.service` at boot;
- decide how the local TUI bridge and `ghost-linkd` co-exist when the daemon is enabled (they share
  the same bot token today, so only one poller can run at a time; coordinated handoff or a deliberate
  token/ownership split is required);
- decide the `systemd-inhibit` policy (keep honest denial or add a narrow polkit permission without
  weakening hardening) and optionally apply `SuccessExitStatus=143` for `opencode.service`.

No production-readiness claim is made until those decisions and a live smoke with the real provider
are complete. See [Isolation](isolation.md), [Secrets](secrets.md), and the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).

## 5. Safety rules

- **Secrets and private data:** never include tokens, passwords, auth headers, real Telegram user or
  chat IDs, usernames, hostnames, personal paths, message text, prompts, tool output, database rows,
  or raw logs in chat, issues, PRs, commits, or docs. Credential files stay root-only and are never
  printed or copied. Sanitize journal excerpts before sharing.
- **No `--auto`, no bypass:** never add `--auto` to OpenCode, disable or edit the permission
  baseline, approve requests outside the Telegram one-time TTL flow, answer forms directly, or
  weaken OS users, filesystem permissions/ACLs, or systemd hardening.
- **No automatic replay:** prompts and failed runs are never replayed automatically. Stale messages
  require one-time Send anyway/Discard confirmation; after expiry or failure the user must resend
  explicitly. Confirmations are one-time and TTL-limited.
- **Safe maintenance:** do not edit `/etc/ghostlink` or installed systemd units without a root-only
  backup and verification (`--check-config`, `systemd-analyze verify`, `systemctl daemon-reload`),
  and never remove `LoadCredential=` or hardening lines. Keep one `ghost-linkd` instance per state
  directory (single-instance lock) and one active run per session.
- **Single poller / unrelated services:** never run the local TUI bridge and `ghost-linkd`
  simultaneously on the same bot token; do not stop, kill, or reconfigure the unrelated OpenCode
  instance on `127.0.0.1:49374`.
- **Local admin only:** run `sudo`/`pkexec` and credential operations from a local console, not via
  Telegram messages; never route passwords or credentials through Telegram chat.

## 6. Related documents

- [Architecture](architecture.md) — components, outbox and delivery semantics, failure handling.
- [Configuration](configuration.md) — TOML validation, timeouts, systemd lifecycle behavior, logging.
- [Isolation and sandbox](isolation.md) — OS users, paths, hardening, provisioning, repeat checks.
- [Secrets and credentials](secrets.md) — credential delivery, rotation, and leak response.
- [Security model](security.md) — threat model and invariants.
- [Live Phase 4 redeploy and Gate G4 technical smoke](isolation/2026-12-30-live-redeploy-4.md)
- [Gate G4 live smoke](isolation/2026-12-31-gate-g4-smoke.md)
- [Roadmap](roadmap.md) — phases, gates, and exit criteria.
- [Documentation index](README.md)
