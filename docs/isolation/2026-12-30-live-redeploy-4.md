# Live Phase 4 redeploy and Gate G4 technical smoke (2026-12-30)

- **Date:** 2026-12-30
- **Status:** live redeploy to main `03df7c2` (Phase 4.4) completed on the target host; SQLite
  migrated in place from schema v6 to v8 preserving existing rows; startup and non-interactive
  Gate G4 technical smoke passed (`Type=notify`/`READY`/watchdog, `kill -9` self-restart with one
  crash notice delivered through the outbox, OpenCode restart reconnect, watchdog timeout restart
  with crash notice, and graceful stop with clean-shutdown marker). The temporary smoke stack was
  stopped afterwards and both units remain **disabled at boot**. **Gate G4 is not closed:**
  interactive owner-driven live Telegram smoke of the Phase 3.3/4.1–4.4 paths, laptop sleep/wake
  recovery, a live `systemd-inhibit` probe under the hardened service user, and production
  readiness decisions remain open. This is not a production-readiness claim.
- **Environment:** Linux x86_64 target host with systemd; separate OS users `ghostlink` (daemon)
  and `agent` (OpenCode); OpenCode 2.7.0 on `127.0.0.1:4096`; loopback mock LLM provider on
  `127.0.0.1:14099`; trusted `[projects]` entry configured as `test-app`; the pre-existing
  unrelated OpenCode service on `127.0.0.1:49374` was left untouched; the owner's local Telegram
  TUI bridge was restarted active after the smoke.
- **Scope:** build/install of `ghost-linkd` from current `main`, systemd unit update and
  verification, root-only pre-upgrade backups, configuration validation, in-place SQLite
  v6→v8 migration, `Type=notify` startup and health checks, sanitized journal review, `kill -9`
  recovery with crash notice, OpenCode restart reconnect, watchdog timeout restart, graceful
  stop, listener and permission checks. Interactive Telegram smoke was not part of this run.
- **Credentials/privacy:** no token, password, Basic auth header, allowlist/user ID, owner chat
  ID, username, hostname, personal path, or raw private chat content is recorded. Raw logs remain
  outside the repository; only sanitized evidence is summarized here. The sanitized journal
  secret-pattern scan found 0 token, password, or Basic auth hits. Pre-upgrade artifacts are kept
  in the root-only backup directory `/var/backups/ghostlink-4`.

## Deployed artifacts

| Item | Observed |
| --- | --- |
| Source commit | main `03df7c2` (Phase 4.4) |
| Release binary | `ghost-linkd` SHA256 `784cb5dda571e22228457f7c579bff5ee67d3e6b0037ffe8c64763608e987d88`, built from that commit |
| Installed binary | `/usr/local/bin/ghost-linkd`, `root:root`, mode `0755`; previous binary was the `33445d4` build (`f7990f16...`) |
| Backup | Root-only `/var/backups/ghostlink-4` containing the pre-upgrade database, binary, `ghost-link` config, `opencode` config, and old unit files |
| Unit files | `ghost-linkd.service` and `opencode.service` installed from `deploy/systemd`. `ghost-linkd.service`: `Type=notify`, `NotifyAccess=main`, `WatchdogSec=60` (runtime `watchdog_usec=1min` observed while active), `TimeoutStartSec=30`, `TimeoutStopSec=20`, `Restart=on-failure`/`RestartSec=5`, `User=ghostlink`. `opencode.service`: `Type=simple`, `Restart=on-failure`/`RestartSec=5`, `User=agent`, `Environment=XDG_CONFIG_HOME=/etc` |
| Validation | `systemd-analyze verify` passed for both units; `ghost-linkd --check-config` passed as `ghostlink`; OpenCode 2.7.0 health checked: `/api/info` returned 401 without auth and 200 with auth |

## SQLite migration

The pre-upgrade database was schema v6. Starting the updated daemon migrated it in place to
schema v8 (v6→v7→v8) preserving all pre-existing rows.

| Table or check | Pre-upgrade (v6) | Post-start (v8) |
| --- | --- | --- |
| Schema version | v6 | v8; `outbox` and `runtime_state` tables added |
| `inbox` | 16 rows, all `done` | Preserved |
| `chat_state` | 1 row | Preserved |
| `runs` | 6 rows (5 `done`, 1 `aborted`) | Preserved |
| `pending_actions` | 1 row (`busy_choice`) | Preserved |
| `pending_forms` | 0 rows | 0 rows |
| `queued_prompts` | 0 rows | 0 rows |
| `outbox` | Table absent | Table present, 0 rows |
| `runtime_state` | Table absent | Table present, 2 rows; `clean_shutdown=0` and `last_started_at` set while running |
| Active runs | 0 | 0 |
| `PRAGMA quick_check` | `ok` | `ok` |

## Startup smoke

| Check | Observed | Status |
| --- | --- | --- |
| `opencode.service` | Active as `agent`; OpenCode 2.7.0 ready | PASS |
| OpenCode authentication | `/api/info` without auth returned HTTP 401; with auth returned HTTP 200 JSON | PASS |
| `ghost-linkd.service` | `systemctl start` returned 0; active after `READY`; `Type=notify` with `WatchdogSec=60` (`watchdog_usec=1min` observed while active) | PASS |
| Sanitized startup journal | Zero `WARN`/`ERROR` lines; required markers present: `daemon first start; lifecycle marker initialized`, `daemon lifecycle state recorded`, `daemon ready`, `outbox worker started`, `OpenCode event stream connected` | PASS |
| Unit/config validation | `systemd-analyze verify` passed for both units; `ghost-linkd --check-config` passed as `ghostlink` | PASS |
| Isolation and permissions | State directory `700 ghostlink:ghostlink`; database `600 ghostlink:ghostlink`; bot-token credential `600 root:root`; config `640 root:ghostlink`; listeners only on loopback ports `14099` (mock) and `4096` (OpenCode); unrelated real OpenCode on loopback port `49374` untouched | PASS |

## Gate G4 technical checks

| Check | Observed | Status |
| --- | --- | --- |
| `kill -9` of `ghost-linkd` | systemd restarted the daemon after the 5-second restart backoff (`NRestarts` 0→1, new MainPID). Startup logged `previous daemon run did not shut down cleanly; restart notice processed recipients=1 inserted=1`; the crash notice was delivered through the outbox (`outbox item delivered ... purpose=notification attempts=1`); `clean_shutdown=0` was persisted; the outbox row reached terminal/scrubbed state. Only the expected lifecycle `WARN` appeared | PASS |
| `kill -9` of OpenCode | systemd restarted OpenCode (new PID) while `ghost-linkd` stayed active with an unchanged PID. The SSE stream logged decode/connection errors with reconnect backoff 776 ms → 1331 ms → 3332 ms and then `OpenCode event stream connected`; OpenCode 2.7.0 health was restored | PASS |
| Watchdog timeout | `SIGSTOP` on the `ghost-linkd` MainPID for longer than `WatchdogSec=60`: systemd logged `Watchdog timeout (limit 1min)!`, `Killing process ... with signal SIGABRT`, and `Failed with result 'watchdog'`; restart counter 1→2 with a new active MainPID. A crash notice was again enqueued and delivered through the outbox (`outbox_id=2`); `clean_shutdown` stayed 0 until the graceful stop. The expected default `SIGABRT` core-dump entry appeared in the journal | PASS |
| Graceful stop | `systemctl stop ghost-linkd.service` returned 0; journal showed `shutdown signal received; stopping tasks`, `outbox worker stopped`, `clean shutdown marker recorded`; `runtime_state.clean_shutdown=1`; `Result=success` | PASS |

**Methodology note:** two automated journal-assertion checks in the deployment script failed only
because the script constructed an invalid `date -d "@<systemd formatted timestamp>"` expression.
The journal was re-extracted with explicit ISO timestamps and all required markers plus the
secret-pattern scan (0 hits) were verified manually. This was not a product failure and the two
script checks are not counted as product failures.

## Findings and production-readiness notes

- **Temporary stack stopped:** after the smoke the temporary stack was stopped and the mock LLM
  provider was stopped; both units remain **disabled at boot**. The owner's local Telegram TUI
  bridge was restarted active.
- **Gate G4 remains open:** the non-interactive technical checks above pass, but the following
  live checks still require a coordinated window on the target host:
  - interactive owner-driven live Telegram smoke of the Phase 3.3/4.1–4.4 paths: streaming
    drafts, native Stop, durable outbox/`retry_after`, stale confirmation/gap, reconciliation,
    permissions/forms/context/models. This requires an exclusive bot-token window or a separate
    test token;
  - laptop sleep/wake recovery;
  - live `systemd-inhibit` check under the hardened `ghostlink` service user during an active run
    (or a sanitized honest denial without weakening unit hardening).
- **Mock provider remains configured:** replace the mock provider in `/etc/opencode/opencode.json`
  with a real trusted provider while preserving the 10-rule permission baseline unchanged.
- **Credentials and enablement remain open decisions:** decide test-token/credentials rotation and
  whether to enable `ghost-linkd.service` and `opencode.service` at boot.
- **No production-readiness claim:** this run verified redeploy, schema migration, notify/watchdog
  operation, crash/restart recovery, OpenCode reconnect, graceful stop, and unchanged isolation
  permissions only. Gate G4 is not closed.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, provisioning, and repeat checks.
- [Live Phase 3.4 redeploy](2026-12-29-live-redeploy-3.4.md) — previous target-host redeploy and
  startup smoke.
- [Roadmap](../roadmap.md) — Phase 4 status and Gate G4 exit criteria.
- [Security model](../security.md) — invariants, threat controls, and deployment checklist.
- [Secrets and credentials](../secrets.md) — credential layout, delivery, and rotation.
- [Configuration](../configuration.md) — laptop/systemd operational behavior.
