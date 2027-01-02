# Operator runbook: "bot is silent" and laptop/systemd operations

Operational guide for the laptop/systemd deployment of GhostLink. The verified target host is on
the P1.7 cutover release `ghost-linkd` built from main `d1f1e43` (SHA256
`a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`) with SQLite schema v10
(migrated v9→v10; verified pre-v10 backup
`/var/lib/ghostlink/ghost-link.db.pre-v10.bak`; root-only backups
`/var/backups/ghostlink-4/` `pre-p17-20270102-1600`). Final state after cutover and reboot:
`ghost-linkd.service` **enabled and active** as sole Telegram poller, `opencode.service`
**enabled and active** on loopback `127.0.0.1:4096`, owner-local
`ghostlink-telegram-bridge.service` **inactive and disabled** (guarded emergency-only fallback,
no autostart), legacy user-local OpenCode port `49374` stopped/decommissioned, and the owner TUI
wrapper outside this repository routed to the system server `4096` using an owner-only credential
(`0600`). The owner TUI session was migrated to the system server and Telegram `/resume` bound the
private chat to the same session (switch marker + `Resumed`); mode remains default `pult`. P1.5
manual mirror smoke and P1.6 alias/marker pilot checks completed in the P1.7 pilot (historical
user-only/no-assistant mirror behavior). Issue #136 full-session mirror + unconditional
Telegram-origin marker are implemented repository-side; host deployment is pending an owner
local-admin window. Sanitized evidence is in the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md). P1.8 security gate
(I1–I15, including expanded full-session mirror review) and P2.1–P2.3 remain pending; no full
production-readiness claim is made.

The production configuration and security baseline remain unchanged: `/etc/opencode/opencode.json`
uses the built-in OpenCode Go provider model `opencode-go/deepseek-v4.1-flash` with the mock
provider removed and the 10-rule permission baseline unchanged (no `--auto`); the OpenCode Go
OAuth credential is in the agent-owned OpenCode data store; the current bot token was kept
without rotation; 8 trusted projects are configured with ACLs (7 from the owner's projects root
plus the existing test project); the installed `ghost-linkd.service` uses
`ProtectHome=read-only` (not `true`) for trusted project traversal with `/home` non-writable and
all other hardening unchanged; the accepted `systemd-inhibit` honest-denial policy remains (no
broad polkit exception). Voice remains disabled/postponed: no `[voice]` configuration,
`voice_enabled=false`, no voice live gate; opt-in plus a separate live gate are still required.
Fallback caveat: the owner-local fallback script (outside the repo) still has its own OpenCode
service/session configuration targeting the retired legacy local port and must be re-pointed to
`4096` or retired before relying on it; keep the primary daemon active meanwhile. `audio` music
files, PDF/voice in albums, raw PDF pass-through, local STT, and other documents remain
unsupported; bot reports remain text/emoji only (bounded reverse-mirror images excepted).

Historical earlier deployments: P0.1 on 2027-01-02 deployed release `f5d64a4`/schema v9 (albums
and single PDF documents live-verified with synthetic input; `pdftotext` 26.12.0 verified as
`ghostlink`; voice probe failed, postponed, config reverted without `[voice]`; see the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md)); Issue #33
images were deployed 2026-12-31 from `4b5f4a1`/schema v9 (see the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md)); the 2026-12-31
final production validation (`53d9304`/schema v8, real provider `/variant`/prompt/permission
flows, `ProtectHome=read-only` unit fix) is in the
[final production validation report](isolation/2026-12-31-production-validation.md), and the
production configuration setup in the
[production configuration report](isolation/2026-12-31-production-configuration.md). Gate G4 live
verification is in the [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).
Optional Phase 5 Cloudflare heartbeat remains optional and not implemented. See
[Isolation and sandbox](isolation.md).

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

Expected state under the current P1.7 cutover configuration: `opencode.service` is `active` and
`enabled` at boot, `ghost-linkd.service` is `active` and `enabled` as sole poller, and the owner's
local Telegram TUI bridge (`ghostlink-telegram-bridge.service`) is `inactive` and `disabled`
(guarded emergency-only fallback, no autostart). The legacy user-local OpenCode port `49374` is
retired. `ghost-linkd.service` is
`Type=notify` with `WatchdogSec=60`; `opencode.service` is `Type=simple` with
`SuccessExitStatus=143` installed and verified on the target host on 2026-12-31 (Issue #82;
root-only backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`). When active,
`MainPID` is non-zero and `NRestarts` counts automatic restarts. A clean `ghost-linkd.service`
stop reports `Result=success` and `ExecMainStatus=0`; a requested `opencode.service` stop reports
`Result=success` and `ExecMainStatus=143` (OpenCode 2.7.0 exits 143 on SIGTERM; systemd treats it
as success). Crashes or watchdog kills report `Result=watchdog`, `signal`, or `exit-code` and
increment `NRestarts`. See
[Service stop, start, and restart](#service-stop-start-and-restart).

### Sanitized journal review

```bash
journalctl -u ghost-linkd.service -u opencode.service --since "1 hour ago" --no-pager

journalctl -u ghost-linkd.service --since "1 hour ago" --no-pager \
  | grep -E 'daemon ready|polling iteration failed|waiting to reconnect OpenCode event stream|restart notice|outbox|sleep inhibitor|stale message|rate limit|rate_limited|image attachment|image getFile|image download|pdf attachment|pdf getFile|pdf download|pdf text extraction|pdf prompt|voice attachment|voice getFile|voice download|voice message transcribed|voice prompt|queued voice|offline gap|clean shutdown'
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
was test-only loopback mock LLM traffic, is no longer part of the configured provider path, and is
normally closed. `Connection refused` on `4096` means OpenCode is not listening. The legacy
user-local OpenCode listener on `49374` was stopped/decommissioned during the 2027-01-02 P1.7
cutover and should not be listening; the owner terminal `opencode` TUI is routed by the local
wrapper to the system server on `4096`.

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

### Read-only hybrid health check

[`scripts/health-check.py`](../scripts/health-check.py) is a Python 3 stdlib-only read-only helper
for repeatable deployment checks in either `--mode hybrid` (default; pre-cutover/rollback) or
`--mode cutover` (current host; post-cutover sole `ghost-linkd` poller). It reports static labels and aggregate counts
only; it never starts/stops services, writes SQLite, runs `sudo` itself, or prints tokens,
credentials, user/chat/session/run IDs, message content, rows, response bodies, paths, or raw
exception text. See the sanitized
[2026-12-31 host verification report](isolation/2026-12-31-hybrid-health-check.md).

Owner read-only checks (systemd states, local bridge, OpenCode loopback health; no database):

```bash
python3 scripts/health-check.py
python3 scripts/health-check.py --mode hybrid --json
python3 scripts/health-check.py --mode cutover --skip-db
python3 scripts/health-check.py --help
```

Optional database checks require reading the service-owned `0600` database from a local console.
The script opens SQLite with `mode=ro` (it never creates or modifies the database). `--skip-bridge`
avoids querying the owner user bus from a root context:

```bash
sudo python3 scripts/health-check.py --skip-bridge \
  --db /var/lib/ghostlink/ghost-link.db
```

This optional database check was also verified read-only on the target host on 2026-12-31 from a
local admin context: schema 9, `quick_check` ok, `clean_shutdown` consistent with the
inactive/disabled daemon, active runs 0, outbox pending/sending 0, and attachment metadata rows 1
with 0 base64/data URL patterns (exit 0; see the
[host verification report](isolation/2026-12-31-hybrid-health-check.md)). SQLite was opened with
`mode=ro` only; no database writes, service changes, or host configuration changes were made.
The current deployed host is schema v10, so use the default expected schema 10 with
`--mode cutover`. For rollback/transition verification pass `--expected-schema 9` explicitly with
`--mode hybrid` (see below). On 2027-01-02 after the P1.7 reboot, owner `--mode cutover --skip-db`
passed all 5 checks and privileged `--mode cutover --skip-bridge --db` passed all DB/service
checks (schema 10, `db_v10_tables`, quick_check ok, clean_shutdown consistent, active runs 0,
outbox pending/sending 0, metadata rows 7 / base64-data-URL 0); see the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md).

Options: `--mode {hybrid,cutover}` (default `hybrid`; invalid values exit 2), `--base-url` (default
`http://127.0.0.1:4096`; loopback `http/https` only, URLs with credentials/query/fragment are
rejected), `--db PATH` (optional), `--expected-schema` (default `10`; `--expected-schema 9`
remains supported for rollback/transition verification), `--skip-systemd` (SKIPs all service and
topology checks), `--skip-bridge` (SKIPs bridge/poller checks), `--skip-db` (explicit no-op when
`--db` is omitted), `--json`, and `--timeout SECONDS` (default `5`).

Expected checks under the current hybrid configuration (`--mode hybrid`, default):

- `opencode_service` PASS when `opencode.service` is active and enabled; otherwise FAIL.
- `ghost_linkd_enabled` PASS when `ghost-linkd.service` is disabled; enabled or another unexpected
  state is FAIL.
- `bridge_service` PASS when the owner user service `ghostlink-telegram-bridge.service` is active;
  not active is WARN; an unavailable user systemd bus is SKIP (never a crash).
- `hybrid_pollers` PASS for bridge active plus `ghost-linkd.service` inactive; FAIL when both
  pollers are active (token polling conflict); WARN for a manual `ghost-linkd.service` window
  (daemon active, bridge inactive) or when neither poller is active (bot silent).

Expected checks in cutover mode (`--mode cutover`, after cutover and reboot smoke):

- `opencode_service` PASS when `opencode.service` is active and enabled; otherwise FAIL.
- `ghost_linkd_service` PASS only when `ghost-linkd.service` is active and enabled; otherwise FAIL
  with a static detail (never raw command output).
- `bridge_service` PASS only when the owner user service `ghostlink-telegram-bridge.service` is
  inactive and disabled; active or enabled is FAIL with a static detail; an unavailable user systemd
  bus is SKIP (never a crash).
- `single_poller` PASS only when `ghost-linkd.service` is active and the bridge is inactive
  (`ghost-linkd.service active; bridge inactive (sole poller)`); FAIL when both are active (token
  polling conflict); WARN when the bridge is active while the daemon is not (fallback not sole
  poller) or when neither is active (bot silent); SKIP when the bridge state is unavailable or
  skipped.

Both modes share `opencode_health` and optional database semantics:

- `opencode_health` PASS only for unauthenticated loopback `GET /api/info` returning HTTP 401 with
  `Content-Type: application/json` and a valid JSON object body. HTML 200, JSON 200, 401 non-JSON
  or malformed/non-object JSON, other statuses, and connection errors/timeouts are FAIL with static
  safe reasons.
- With `--db`: read-only open must succeed; `PRAGMA user_version` must equal `--expected-schema`;
  when expected schema is at least 10, the three v10 tables (`chat_settings`, `session_aliases`,
  `bridge_cursors`) must be present (when expected schema is 9 this check is SKIP/not required);
  `PRAGMA quick_check` must return `ok`; `runtime_state.clean_shutdown` must be `1` when
  `ghost-linkd.service` is inactive/not running and `0` when it is active (with `--skip-systemd`,
  either `0` or `1` is accepted); active runs (`running`/`awaiting_input`) and outbox
  `pending`/`sending` rows are reported as aggregate counts and WARN when non-zero; attachment
  metadata rows are counted across `inbox`/`pending_actions`/`queued_prompts` and any
  case-insensitive `%base64%`, `%data:image%`, or `%data:%` match is FAIL. Missing, unreadable, or
  corrupt databases, schema mismatches, and missing columns fail safely with static messages.

Human output uses one line per check: `[PASS] check: detail`, `[WARN]`, `[FAIL]`, or `[SKIP]`.
`--json` prints the stable object `{ok, failures, warnings, checks:[{name,status,detail}]}` with no
other output. Exit codes: `0` when no check fails (warnings are allowed), `1` when any check fails,
`2` for usage or invalid arguments (including non-loopback `--base-url`). Run the checks locally
and do not treat them as permission to mutate host state or weaken hardening.

### Schema v10 migration, backup, and rollback (deployed on host 2027-01-02)

Schema v10 store code (Issue #109 / ADR-0007) adds metadata-only `chat_settings` (`pult` default /
`bridge`), `session_aliases`, and session-aware `bridge_cursors` tables while preserving all
existing tables/rows. The schema step itself adds no daemon behavior; later repository issues use
the tables without schema changes: ingress rate limits in Issue #117/I15, menu lifecycle in
Issue #119, pult/bridge `/mode` in Issue #121, bounded/full-session reverse mirror `bridge_cursors`
metadata in Issues #123/#136 (ADR-0008), and session aliases/switch markers in Issue #125/P1.6 (§ Session
aliases and switch markers below). `session_aliases` metadata is used by P1.6 with no schema
changes.

For a file-backed v9 database, opening the schema v10 store requires a verified pre-migration
backup at `<db_path>.pre-v10.bak` (for the default state directory,
`/var/lib/ghostlink/ghost-link.db.pre-v10.bak`), created with mode `0600` and owned by the service
account. If the backup already exists it is opened read-only and verified (`PRAGMA user_version = 9`,
`quick_check`/`integrity_check` = `ok`, and table row counts matching the live pre-migration
database); a corrupt, wrong-schema, or mismatched-count existing backup blocks migration and
leaves the live database at schema v9. Migration runs in one transaction, then verifies
`quick_check`/`integrity_check`, preserved row counts for existing tables, and decode/validation
of all existing `attachment_json` rows (v2 lists and legacy v9 single-image objects); any failure
rolls back so the live database stays schema v9 with the backup still present for restore. Fresh
databases create v10 directly without a backup; already-v10 opens are idempotent and do not touch
a backup. In-memory test stores skip only the file backup.

Rollback from schema v10: stop `ghost-linkd` gracefully (never leave two pollers), restore the
verified `<db_path>.pre-v10.bak` over the schema v10 database with service owner and `0600`
permissions, verify `PRAGMA integrity_check`/`quick_check` = `ok` and schema version 9, restore
the previous binary/unit/config as needed, and verify with
`scripts/health-check.py --mode hybrid --skip-bridge --db <path> --expected-schema 9`
(or `--mode hybrid --db <path> --expected-schema 9` where the user bus is visible).
Health-check defaults to expected schema 10 and requires the three v10 tables when expected schema
is at least 10; `--mode cutover` is for post-cutover verification and `--mode hybrid` is default
for rollback/transition. Data written after the backup is lost on rollback. The P1.7 host
migration to schema v10 was executed on 2027-01-02 with the verified pre-v10 backup
`/var/lib/ghostlink/ghost-link.db.pre-v10.bak`; destructive rollback rehearsal was not executed in
production (see the P1.7 section below and the
[P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md)).

## P1.7 cutover, reboot smoke, fallback safeguards, and rollback (local admin console only; executed 2027-01-02)

**Status: host execution completed 2027-01-02; P1.8 security gate pending.** Issue #128 supplied
`scripts/health-check.py --mode cutover` and this operational section. On 2027-01-02 the target
host deployed the repository P1.1–P1.7 changes from main `d1f1e43` (binary SHA256
`a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`), migrated schema v9→v10 with
verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak` and root-only backups
`/var/backups/ghostlink-4/` (`pre-p17-20270102-1600`), passed `--check-config` as `ghostlink`,
completed the pilot manual smoke including the mandatory P1.5 mirror smoke and P1.6 alias/marker
pilot checklist, cut over to `ghost-linkd` as sole poller, updated and smoked the owner-local
fallback safeguards (Issue #132), ran reboot health checks all PASS, and verified rollback
readiness (destructive rollback rehearsal not executed in production). Final state:
`ghost-linkd.service` enabled+active sole poller, `opencode.service` enabled+active on loopback
`127.0.0.1:4096`, owner local bridge inactive+disabled, legacy port `49374`
stopped/decommissioned, owner TUI wrapper routed to `4096` (Issue #133), owner TUI session
migrated and `/resume` bound to the same session (mode default `pult`). Voice remains
disabled/postponed with no `[voice]`; model `opencode-go/deepseek-v4.1-flash`, no `--auto`,
10-rule baseline, and hardening are unchanged. P1.8 security gate (I1–I15) and P2.1–P2.3 remain
pending; cutover is not declared security-complete. Sanitized evidence:
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md). All steps below
remain **local admin console only**, never through Telegram. Do not change models
(`opencode-go/deepseek-v4.1-flash` stays fixed), do not add `--auto`, do not enable voice without
its separate opt-in/live gate, do not weaken hardening, and never paste secrets, real IDs, paths,
raw logs, or message content into chat, issues, or PRs. Keep one bot-token poller at all times.

### 1. Preflight and backups

For a future repeat/rollback drill, confirm the current baseline read-only and make root-only
backups before any deployment (the commands below retain the pre-cutover hybrid/transition
sequence used for the 2027-01-02 execution):

```bash
# Owner/login local session: systemd states, bridge, OpenCode health (no database).
python3 scripts/health-check.py --mode hybrid --skip-db

# Local admin console: service states and read-only schema-9 database checks.
sudo python3 scripts/health-check.py --mode hybrid --skip-bridge \
  --db /var/lib/ghostlink/ghost-link.db --expected-schema 9

systemctl is-active ghost-linkd.service opencode.service
systemctl is-enabled ghost-linkd.service opencode.service
systemctl --user is-active ghostlink-telegram-bridge.service
systemctl --user is-enabled ghostlink-telegram-bridge.service

# Confirm no active run before the quiet window (aggregate count only; never dump rows).
sudo -u ghostlink sqlite3 -readonly /var/lib/ghostlink/ghost-link.db \
  "SELECT COUNT(*) FROM runs WHERE status IN ('running','awaiting_input');"

# Root-only backups (keep root-owned backup files 0600, directory 0700).
sudo install -d -o root -g root -m 0700 /var/backups/ghostlink-4
sudo cp -a /usr/local/bin/ghost-linkd \
  /var/backups/ghostlink-4/ghost-linkd.pre-p17-<DATE>
sudo cp -a /etc/systemd/system/ghost-linkd.service \
  /var/backups/ghostlink-4/ghost-linkd.service.pre-p17-<DATE>
sudo cp -a /etc/ghostlink/ghost-link.toml \
  /var/backups/ghostlink-4/ghost-link.toml.pre-p17-<DATE>
sudo chmod 0600 /var/backups/ghostlink-4/ghost-linkd.pre-p17-<DATE> \
  /var/backups/ghostlink-4/ghost-linkd.service.pre-p17-<DATE> \
  /var/backups/ghostlink-4/ghost-link.toml.pre-p17-<DATE>
sudo sha256sum /usr/local/bin/ghost-linkd \
  /var/backups/ghostlink-4/ghost-linkd.pre-p17-<DATE>

# Consistent service-database snapshot (run while ghost-linkd is inactive; no content output).
sudo sqlite3 /var/lib/ghostlink/ghost-link.db \
  ".backup '/var/backups/ghostlink-4/ghost-link.db.pre-p17-<DATE>'"
sudo chown root:root /var/backups/ghostlink-4/ghost-link.db.pre-p17-<DATE>
sudo chmod 0600 /var/backups/ghostlink-4/ghost-link.db.pre-p17-<DATE>
sudo sqlite3 -readonly /var/backups/ghostlink-4/ghost-link.db.pre-p17-<DATE> \
  "PRAGMA user_version; PRAGMA quick_check; PRAGMA integrity_check;"
```

Expected: current health checks exit 0 (hybrid warnings for manual/inactive are expected), no
active runs, backups exist root-only, and the snapshot reports schema 9 with `quick_check` and
`integrity_check` = `ok`.

Verify the deterministic **pre-v10 migration backup** at
`/var/lib/ghostlink/ghost-link.db.pre-v10.bak` (mode `0600`, owner `ghostlink:ghostlink`). If it
already exists, verify it read-only; if absent, the new daemon creates and verifies it on the
first schema-v10 open in step 6 (do not create or replace it with an unverified copy):

```bash
sudo stat -c '%U:%G %a' /var/lib/ghostlink/ghost-link.db.pre-v10.bak
sudo -u ghostlink sqlite3 -readonly /var/lib/ghostlink/ghost-link.db.pre-v10.bak \
  "PRAGMA user_version; PRAGMA quick_check; PRAGMA integrity_check;"
```

It must report schema 9 and `ok`/`ok`, with table row counts matching the live pre-migration
database. A corrupt, wrong-schema, or mismatched-count backup blocks migration and leaves the live
database at schema 9.

### 2. Validate staged release and config with `--check-config` as `ghostlink`

Stage the new release and config with placeholders, and validate them before touching services:

```bash
sudo install -o root -g root -m 0755 <release-dir>/ghost-linkd \
  /usr/local/bin/ghost-linkd.staged
sudo install -o root -g ghostlink -m 0640 <config-file> \
  /etc/ghostlink/ghost-link.toml.staged
sudo -u ghostlink /usr/local/bin/ghost-linkd.staged \
  --config /etc/ghostlink/ghost-link.toml.staged --check-config
```

Expected: exit 0 and the safe summary only; `[rate_limits]`/`[bridge]` defaults/overrides are
valid, `[voice]` remains absent/disabled unless separately approved and live-verified, and no
model values changed. `--check-config` is side-effect free. Do not print raw secrets or project
paths.

### 3. Quiet window: stop the local bridge

As the owner login user (not root):

```bash
systemctl --user stop ghostlink-telegram-bridge.service
systemctl --user is-active ghostlink-telegram-bridge.service
systemctl --user is-enabled ghostlink-telegram-bridge.service
```

Expected: `inactive` while the unit may still be enabled during the pilot window. Keep the local
bridge stopped for the rest of the pilot and do not reboot until it is disabled in step 7.

### 4. Verify daemon inactive, lock free, OpenCode active, no active run

```bash
systemctl is-active ghost-linkd.service
systemctl is-enabled ghost-linkd.service
systemctl is-active opencode.service
curl -sS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:4096/api/info
sudo -u ghostlink flock -n /var/lib/ghostlink/ghost-link.lock true && echo lock-free
sudo -u ghostlink sqlite3 -readonly /var/lib/ghostlink/ghost-link.db \
  "SELECT COUNT(*) FROM runs WHERE status IN ('running','awaiting_input');"
```

Expected: `ghost-linkd.service` `inactive` and `disabled` (manual pilot), `opencode.service`
`active`, OpenCode health HTTP `401`, `lock-free`, and active runs `0`. If any run is active, stop
the window and let it finish or cancel it from the owner Telegram chat first.

### 5. Deploy release, unit, and config; reload and verify

```bash
sudo install -o root -g root -m 0755 /usr/local/bin/ghost-linkd.staged \
  /usr/local/bin/ghost-linkd
sudo install -o root -g ghostlink -m 0640 /etc/ghostlink/ghost-link.toml.staged \
  /etc/ghostlink/ghost-link.toml
sudo install -o root -g root -m 0644 deploy/systemd/ghost-linkd.service \
  /etc/systemd/system/ghost-linkd.service
sudo systemctl daemon-reload
sudo systemd-analyze verify /etc/systemd/system/ghost-linkd.service \
  /etc/systemd/system/opencode.service
sudo -u ghostlink /usr/local/bin/ghost-linkd \
  --config /etc/ghostlink/ghost-link.toml --check-config
```

Expected: `systemd-analyze verify` clean and installed-config `--check-config` exit 0 with the
safe summary. Hardening stays unchanged (`ProtectHome=read-only`, no `--auto`, permission
baseline unchanged); keep the root-only backups and remove `.staged` copies only after success.
If the installed unit or config fails verification, restore from backups before starting.

### 6. Pilot start with the bridge stopped (manual/disabled daemon)

```bash
sudo systemctl start ghost-linkd.service
systemctl is-active ghost-linkd.service
systemctl is-enabled ghost-linkd.service
systemctl show -p ActiveState -p SubState -p Result -p ExecMainStatus \
  ghost-linkd.service
journalctl -u ghost-linkd.service --since "2 min ago" --no-pager \
  | grep -E 'configuration is valid|state directory ready|Telegram bot commands registered|daemon lifecycle state recorded|daemon ready|WARN|ERROR'
```

Expected: `ghost-linkd.service` `active`, still `disabled` (manual pilot), startup logs show
`configuration is valid`, `state directory ready, instance lock acquired, store opened`,
`Telegram bot commands registered`, `daemon lifecycle state recorded`, and `daemon ready`, with
**no** `WARN`/`ERROR` at a clean startup. `READY=1` is sent after credentials, Telegram setup,
markers, outbox worker, and background tasks are ready. If startup fails, stop here and follow
rollback in step 11; do not retry blindly.

Verify schema 10, migration, pre-v10 backup, and legacy attachment checks without dumping rows:

```bash
sudo -u ghostlink sqlite3 -readonly /var/lib/ghostlink/ghost-link.db.pre-v10.bak \
  "PRAGMA user_version; PRAGMA quick_check; PRAGMA integrity_check;"
sudo -u ghostlink sqlite3 -readonly /var/lib/ghostlink/ghost-link.db \
  "PRAGMA user_version; PRAGMA quick_check; PRAGMA integrity_check;"
sudo python3 scripts/health-check.py --mode hybrid --skip-bridge \
  --db /var/lib/ghostlink/ghost-link.db
```

Expected: pre-v10 backup schema 9 with `ok`/`ok`; live database schema 10 with `ok`/`ok`; the
migration's transaction already verified row counts and legacy `attachment_json` decode/validation
(any mismatch would have aborted startup and rolled back to schema 9). In the pilot health-check,
`ghost_linkd_enabled` PASS (disabled), `db_schema` PASS schema 10, `db_v10_tables` PASS,
`db_quick_check` PASS, `db_clean_shutdown` PASS (`0` consistent with active daemon),
`db_attachment_metadata` PASS with zero base64/data URL patterns, and exit 0; `outbox`/`active runs`
WARN are reviewed but not failures. Run the owner-side check without the database to see the
manual-window topology:

```bash
python3 scripts/health-check.py --mode hybrid --skip-db
```

Expected: `bridge_service` WARN (stopped) and `hybrid_pollers` WARN
`manual ghost-linkd.service window; bridge inactive`, with no FAIL (exit 0). If a root/admin
context can query the owner user bus, the non-skipped database run may also be used; otherwise
combine owner and local-admin evidence.

Scan logs for warnings/errors and payload/secret leaks:

```bash
journalctl -u ghost-linkd.service --since "10 min ago" --no-pager \
  | grep -E 'WARN|ERROR' || true
journalctl -u ghost-linkd.service --since "10 min ago" --no-pager \
  | grep -Ei 'base64|data:image|data:text|authorization:|bearer |password[=:]|BEGIN .*PRIVATE KEY|api\.telegram\.org/bot' || true
```

Expected: no unexpected `WARN`/`ERROR` and no secret/content/base64/data-URL/credential matches.
A startup failure or migration error means rollback, not retry. Journal excerpts can still
contain local identifiers; sanitize before sharing and never paste raw logs.

Now execute the mandatory P1.5 manual mirror smoke and P1.6 alias/marker pilot checklist in the
sections above ("Reverse TUI→Telegram mirror (`[bridge]`) and mandatory manual smoke checklist"
and "Session aliases and switch markers (`/alias`, `/aliases`, `/unalias`, `/resume`)") against
this pilot daemon with the local bridge stopped. Confirm the scoped menu contains only working
commands, `/status` shows default `Mode: pult`, bridge-mode inbound plus durable outbox final
answer, historical reverse mirror text/images/signature/no echo/assistant skip/pause-resume,
aliases and
exactly-one switch marker behavior, rate limits/warning, graceful-stop menu clear, and fallback
refusal while the daemon is active. Return the owner chat to `/mode pult` before cutover, record
sanitized evidence for the P1.7/P1.8 report, and fix or roll back any failure before continuing.

### 7. Cut over ownership: disable+stop bridge, enable+start `ghost-linkd`

```bash
# Owner login user: disable and stop the local bridge.
systemctl --user disable --now ghostlink-telegram-bridge.service
systemctl --user is-active ghostlink-telegram-bridge.service
systemctl --user is-enabled ghostlink-telegram-bridge.service

# Local admin console: enable and start the daemon.
sudo systemctl enable --now ghost-linkd.service
systemctl is-active ghost-linkd.service
systemctl is-enabled ghost-linkd.service
```

Expected: bridge `inactive` and `disabled`; `ghost-linkd.service` `active` and `enabled`; if the
pilot daemon is already active, `enable --now` marks it enabled for boot without starting a second
process. Never run the bridge and daemon together.

### 8. Verify post-cutover health and exactly one poller

```bash
# Owner login user: user-bus bridge state and single-poller topology.
python3 scripts/health-check.py --mode cutover --skip-db
systemctl --user is-active ghostlink-telegram-bridge.service
systemctl --user is-enabled ghostlink-telegram-bridge.service
systemctl is-active opencode.service ghost-linkd.service
systemctl is-enabled opencode.service ghost-linkd.service

# Local admin console: read-only DB schema 10 checks (bridge/single_poller SKIP here).
sudo python3 scripts/health-check.py --mode cutover --skip-bridge \
  --db /var/lib/ghostlink/ghost-link.db
```

The full post-cutover command in a context that can query the owner user bus is:

```bash
sudo python3 scripts/health-check.py --mode cutover \
  --db /var/lib/ghostlink/ghost-link.db
```

If the user bus is unavailable from root, `bridge_service` and `single_poller` are explicitly
`SKIP` (never a crash/failure); the owner run above supplies those PASS results. Expected: every
non-skipped check PASS and exit 0, `ghost_linkd_service` PASS active+enabled, `bridge_service` PASS
inactive+disabled, `single_poller` PASS `ghost-linkd.service active; bridge inactive (sole poller)`,
`db_schema` PASS schema 10, `db_v10_tables` PASS, `db_clean_shutdown` PASS (`0` while active), and
exactly one enabled+active poller (`ghost-linkd`), bridge inactive+disabled, OpenCode
active+enabled. No token polling conflict/HTTP 409 logs.

### 9. Reboot smoke

In the owner-approved local-admin window, reboot (`sudo systemctl reboot`) and wait for the host
to return. Then verify:

```bash
systemctl is-active opencode.service ghost-linkd.service
systemctl is-enabled opencode.service ghost-linkd.service
systemctl --user is-active ghostlink-telegram-bridge.service
systemctl --user is-enabled ghostlink-telegram-bridge.service
python3 scripts/health-check.py --mode cutover --skip-db
sudo python3 scripts/health-check.py --mode cutover --skip-bridge \
  --db /var/lib/ghostlink/ghost-link.db
```

Also run the full `--mode cutover --db /var/lib/ghostlink/ghost-link.db` from a local context that
can reach both the owner user bus and the service database; expected all non-skipped checks PASS
(exit 0), with owner + admin evidence covering every check if root cannot query the user bus.

Checks to record after reboot:

- `opencode.service` and `ghost-linkd.service` are both enabled+active; local bridge is
  inactive+disabled and did not autostart.
- Post-cutover health check PASS; exactly one poller (`ghost-linkd`), schema 10, v10 tables
  present, `clean_shutdown=0` consistent with the active daemon, no base64/data URL metadata.
- Telegram `/status` responds, shows default `Mode: pult` (owner chat left on `pult`; new chats
  default `pult`), project/session/model intact, no active run; no crash-restart notice appears.
- Clean shutdown marker behavior: active daemon has `clean_shutdown=0`; after a planned graceful
  stop (for example during the fallback smoke below) the journal logs `clean shutdown marker
  recorded` and the database reports `clean_shutdown=1`, and the next start sends no crash notice
  and returns to `clean_shutdown=0`.
- Journal since boot has no unexpected `WARN`/`ERROR` and no secrets, credentials, tokens,
  message content, captions, base64, or data URLs; no polling conflict.

### 10. Fallback script safeguards and manual smoke

The emergency fallback script remains **outside this repository**, is emergency-only, must be
`disabled` with no autostart, and its host update/smoke is pending this owner window. Before using
it, verify it implements ADR-0007 §8:

- On start, if `ghost-linkd.service` is active or the daemon single-instance lock is held: log a
  static reason, send a static Telegram warning, and exit non-zero. It must **never** stop or
  signal the daemon and must never start polling.
- If the daemon is inactive and the lock is free: acquire its own single-instance lock, clear the
  scoped Telegram command menu, send an explicit static warning that fallback is active, the daemon
  is stopped, the menu was cleared, and the owner should stop the fallback and enable/check the
  daemon afterwards, and only then begin polling.
- Single poller at all times; no autostart/unit enablement; static logs only (no secrets, content,
  or raw IDs beyond operationally required display); the script stays outside the repository.

Manual smoke cases (local console only; record sanitized evidence):

1. **Refuse while daemon active:** with `ghost-linkd.service` active+enabled after step 8/9,
   launch the host-adapted fallback script as the owner. Expect static refusal reason in logs, a
   static Telegram warning, non-zero exit, no polling, and the daemon still active with the same
   PID/state (never stopped or signaled).
2. **Refuse while lock held:** in a planned maintenance sub-window, gracefully stop the daemon
   (`sudo systemctl stop ghost-linkd.service`, verify inactive; bridge is already
   inactive+disabled) and hold the daemon advisory lock safely from local admin without polling
   (`sudo -u ghostlink flock /var/lib/ghostlink/ghost-link.lock -c 'sleep 60' &`). Launch the
   fallback as the owner; expect static refusal/warning and non-zero exit with no polling and the
   lock holder untouched. Release the holder and confirm the lock is free.
3. **Inactive daemon + lock free path:** with `ghost-linkd.service` still inactive and the lock
   free, start the updated fallback as the owner. Verify it acquires its own lock, clears the
   scoped menu, sends the static fallback-active warning (daemon stopped, menu cleared, stop
   fallback and enable/check daemon afterwards), and only then polls; verify exactly one poller
   (daemon inactive, fallback active) and static logs. Stop the fallback cleanly, confirm no lock
   is held, and confirm the bridge unit remains disabled/no autostart.
4. **Restore normal daemon:** with fallback stopped and bridge still inactive+disabled, run
   `sudo systemctl start ghost-linkd.service` (unit remains enabled), verify the startup resyncs
   the scoped menu and sends no crash notice, and run the owner + admin `--mode cutover` checks
   above to confirm all PASS and one poller again.

If the host fallback script has not yet been updated with these safeguards, do not use it; keep
`ghost-linkd.service` enabled+active and the bridge inactive+disabled.

### 11. Rollback

Trigger rollback on any failed startup/migration/health gate, failed P1.5/P1.6 smoke, reboot
failure, or failed P1.8 security gate. The old binary is not required or expected to understand
schema 10, so restore the schema-9 backup before running the old release.

```bash
# 1. Stop the daemon gracefully and disable autostart; stop any fallback first; never leave two pollers.
sudo systemctl stop ghost-linkd.service
systemctl is-active ghost-linkd.service
sudo systemctl disable ghost-linkd.service

# 2. Restore the verified pre-v10 backup over the live database (daemon stopped; remove stale WAL/SHM if present).
sudo rm -f /var/lib/ghostlink/ghost-link.db-wal /var/lib/ghostlink/ghost-link.db-shm
sudo install -o ghostlink -g ghostlink -m 0600 \
  /var/lib/ghostlink/ghost-link.db.pre-v10.bak /var/lib/ghostlink/ghost-link.db
sudo -u ghostlink sqlite3 -readonly /var/lib/ghostlink/ghost-link.db \
  "PRAGMA user_version; PRAGMA quick_check; PRAGMA integrity_check;"

# 3. Restore previous binary/unit/config as needed (root-only backups from step 1).
sudo install -o root -g root -m 0755 \
  /var/backups/ghostlink-4/ghost-linkd.pre-p17-<DATE> /usr/local/bin/ghost-linkd
sudo install -o root -g root -m 0644 \
  /var/backups/ghostlink-4/ghost-linkd.service.pre-p17-<DATE> /etc/systemd/system/ghost-linkd.service
sudo install -o root -g ghostlink -m 0640 \
  /var/backups/ghostlink-4/ghost-link.toml.pre-p17-<DATE> /etc/ghostlink/ghost-link.toml
sudo systemctl daemon-reload
sudo systemd-analyze verify /etc/systemd/system/ghost-linkd.service \
  /etc/systemd/system/opencode.service
sudo -u ghostlink /usr/local/bin/ghost-linkd \
  --config /etc/ghostlink/ghost-link.toml --check-config

# 4. Verify schema 9 transition state with hybrid mode.
sudo python3 scripts/health-check.py --mode hybrid --skip-bridge \
  --db /var/lib/ghostlink/ghost-link.db --expected-schema 9
```

Expected: restored database schema 9 with `quick_check`/`integrity_check` = `ok`, database owned
`ghostlink:ghostlink` mode `0600`; `health-check.py --mode hybrid --expected-schema 9` reports
`ghost_linkd_enabled` PASS (disabled), `db_schema` PASS schema 9, `db_v10_tables` SKIP,
`db_quick_check` PASS, `db_clean_shutdown` PASS (`1` with inactive daemon), active runs 0, outbox
0, attachment metadata base64/data URL patterns 0, and exit 0 (manual/no-poller warnings are
expected while the bridge is not yet re-enabled). If a local context sees the owner bus, the
non-skipped `--mode hybrid --db ... --expected-schema 9` must also have no FAIL.

Re-enable the local bridge only via the guarded fallback single-poller procedure (ground rules in
ADR-0007 §8 and step 10): daemon stopped and disabled, lock free, bridge/fallback started through
the guarded path with static menu clear/warning, then verify exactly one poller is active and
owner health-check shows `bridge_service` PASS plus `hybrid_pollers` PASS local bridge active.
Never enable/start the bridge while `ghost-linkd` is active. **Data-loss caveat:** every database
write after the verified pre-v10 backup is lost when restoring it; this is the accepted local-admin
recovery trade-off. On 2027-01-02 the pre-v10 backup was verified read-only (schema 9, integrity
and `quick_check` ok) and the rollback procedure plus `--expected-schema 9` were documented/tested;
the destructive rollback itself was **not** rehearsed or executed in production. The owner-local
fallback script's own OpenCode service/session configuration still targets the retired legacy
local port and must be re-pointed to `4096` or retired before relying on fallback; keep the
primary daemon active meanwhile.

### 12. Completion gate

P1.7 host steps 1–11 (deploy/migration, pilot manual smoke including P1.5/P1.6, cutover, fallback
safeguards/smoke, reboot health checks, and rollback readiness) were executed on 2027-01-02 and
recorded in the [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md). Do **not** declare
cutover security-complete until the P1.8 security gate (I1–I15) is completed with sanitized
evidence. Current host state is the P1.7 cutover state described at the top of this document
(`ghost-linkd.service` enabled+active sole poller, `opencode.service` enabled+active, owner local
bridge inactive+disabled, legacy `49374` retired, schema v10, voice disabled/postponed, no
`[voice]`). P2.1–P2.3 remain pending, including resolving the fallback legacy-target caveat.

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

Under the current P1.7 cutover state, `ghost-linkd.service` is active and enabled as sole poller
while the owner-local bridge is inactive and disabled, so only `ghost-linkd` should be polling. If
both are active, perform a coordinated handoff in a planned local-admin window: stop one before
starting the other. Handing ownership back to the daemon from the emergency fallback:

```bash
# Run the --user command as the owner's login user.
systemctl --user stop ghostlink-telegram-bridge.service
sudo systemctl start ghost-linkd.service
```

Handing ownership to the local bridge is emergency fallback only, after a clean daemon stop, via
the guarded ADR-0007 §8 procedure (the fallback refuses while the daemon is active and needs its
own OpenCode target re-pointed to `4096` or retired first):

```bash
sudo systemctl stop ghost-linkd.service
systemctl --user start ghostlink-telegram-bridge.service
```

Do not start both "just to test". If neither poller is active, a silent bot is expected rather
than a failure; start exactly one owner per the guarded procedure. Keep the primary daemon active
while P1.8/P2 work and the fallback legacy-target caveat remain.

### Check ghost-linkd service state, watchdog, and restarts

```bash
systemctl status ghost-linkd.service --no-pager
systemctl show -p ActiveState -p SubState -p MainPID -p NRestarts -p Result \
  -p ExecMainStatus -p WatchdogUSec ghost-linkd.service
```

- **Inactive/dead:** unexpected under the current P1.7 cutover state (where `ghost-linkd.service`
  is enabled and active as sole poller). Check the sanitized journal and service state, fix the
  cause, and start it in a planned window only after confirming the local bridge is inactive:
  `sudo systemctl start ghost-linkd.service`. The unit has `Wants=opencode.service` and
  `After=opencode.service`; `opencode.service` is normally already enabled and active, but verify
  OpenCode separately.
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
  needed. `opencode.service` stays `Type=simple` with `Restart=on-failure`/`RestartSec=5`,
  `SuccessExitStatus=143`, and no watchdog because OpenCode 2.7.0 does not implement `sd_notify`.
  The legacy local port `49374` was retired in the 2027-01-02 P1.7 cutover; the owner terminal TUI
  wrapper routes to `4096`.
- **Provider/model and cold-start `/models`:** `/etc/opencode/opencode.json` is configured for the
  built-in OpenCode Go provider model `opencode-go/deepseek-v4.1-flash`; the mock provider on
  `14099` has been removed and its port is normally closed. For a newly configured trusted project
  path, `/api/model` can return 0 models until the first session/provider warm-up for that project,
  so `/models` may temporarily report no models on a cold project or fresh OpenCode start; retry
  after opening a session. `/status` and `/models` showing model/auth errors usually point to
  OpenCode or the provider credential: as `agent`, run `opencode auth list --standalone` without
  printing secrets (expect `OpenCode Default stored`) and check the sanitized OpenCode journal. A
  missing OpenCode credential previously produced `provider.free-limit` on free-tier models; the
  OpenCode Go credential is now stored in the agent-owned OpenCode data store. See
  [Secrets](secrets.md#opencode-go-provider-credential-agent-owned) for the re-import outline. Never
  print or paste credential values.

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

### Telegram command menu missing, stale, or not clearing at stop

ADR-0007 §6 / Issue #119 scopes the Telegram command menu to positive allowlisted owner private
chats. Normal startup calls `setMyCommands` with `{commands, scope:{type:"chat", chat_id}}` for each
allowlisted owner chat (never globally and never for strangers), advertising only validated
implemented commands (`start`, `help`, `mode`, `projects`, `project`, `new`, `sessions`, `resume`,
`models`, `model`, `variant`, `status`, `cancel`; the same list is used in both modes). The journal
logs
`Telegram bot commands registered` with static `targets`/`registered`/`failed`/`timed_out`/`commands`
counts. Sync is best-effort under a 5 s total budget: a Telegram error or timeout logs only static
`operation`, `error_kind`, numeric `status` (for API errors), and counts—never chat IDs, tokens,
command content, or raw error descriptions—and startup still reaches `daemon ready` / `READY=1`.
The same menu syncs again on the next startup (or a future mode/command-list change).

On graceful SIGTERM/SIGINT shutdown, after poll/event loops, background tasks, inhibitor/watchdog,
and the outbox worker stop, the daemon sends scoped `deleteMyCommands` for each allowlisted owner
chat under a bounded 5 s total budget, then writes `clean_shutdown=1` and exits 0. The journal logs
`Telegram bot command menu cleared` with static counts; delete failures/timeouts log static fields
only and never block shutdown or the clean marker. Repeated cleanup is idempotent. Crash edge: a
crash, `kill -9`, watchdog kill, or power loss can leave the scoped menu visible until the next
daemon start resynchronizes it or the P1.7 emergency fallback script clears it on start. Normal
startup and graceful stop never leave non-working command hints. If the menu looks stale after a
clean stop/start, inspect the sanitized journal for `Telegram command menu` warnings/error kinds
and Telegram connectivity; do not clear other chats' menus or send commands manually. Fallback
menu clearing and refusal/clear/warning safeguards are specified in ADR-0007 §8 and the P1.7
section above; the fallback script remains outside this repository, was updated and smoked on
2027-01-02 (Issue #132), and stays disabled/no-autostart. Its own OpenCode target still needs to
be re-pointed to `4096` or retired before relying on fallback.

### Pult and bridge modes (`/mode`)

ADR-0007 §1–§2 / Issue #121 implements per-chat modes in repository code/tests and deployed on
the target host in the 2027-01-02 P1.7 release (`d1f1e43`/schema v10); P1.5 reverse mirror and
P1.6 aliases/markers were also deployed and their manual smoke completed in the P1.7 pilot. Every
chat defaults to `pult` when no
`chat_settings` row exists or the chat is new; `pult` preserves existing behavior (auto-create a
session when none is bound) and both modes append the Telegram-origin marker per ADR-0008.
`bridge` is entered only by explicit
`/mode bridge` from the allowlisted owner in a private chat; `/mode pult` returns to default, and
`/mode` without arguments shows the current mode. Invalid or extra arguments receive static
usage/invalid replies. Mode switches are allowed during an active run and never switch
projects/sessions, or replay history; an explicit mode change emits one durable switch marker
(§ aliases/markers below), while a same-mode `/mode pult|bridge` reply emits none and still
rechecks the mirror; `/mode` uses the normal Message rate-limit stream. In bridge mode without a
bound session, ordinary text/media gets the static instruction to use `/resume
<alias|session-id>` or `/new` with no download/preparation, OpenCode
call, session creation, run, or queue; commands still work and stale input still confirms before
the same no-session check. With a bound session, bridge input uses the existing daemon pipeline
(allowlist, rate limits, inbox, stale/busy Queue/Interrupt, queue, permissions/forms, media limits)
targeting the exact bound session; it never auto-creates a session. Every Telegram-originated
prompt in both `pult` and `bridge` modes carries the plain-text final line
`└─ Отправлено из Telegram` appended transiently at dispatch exactly once (text, image/album
caption/fallback, PDF extracted-text block, voice transcript, queued/busy/stale-confirmed
dispatch), never persisted in SQLite inbox/`prompt_text`/pending/queued/outbox rows and never
logged with content. Final answers and notices use the durable outbox in both modes
(retries/429/FIFO/dedupe). `/status` and `/help` show `Mode:`, trusted `Project:`, bound
`Session:` (or `none`), and the live mirror state line (`Mirror: disabled` only when no session
is bound, `Mirror: active` for any bound session in `pult` or `bridge`, or `Mirror: paused:
session unavailable`), never paths, with alias labels shown when present. The scoped menu
includes `/mode`, `/alias`, `/aliases`, and `/unalias` and stays identical in both modes.
Full-session mirror (Issues #123/#136, ADR-0008) and aliases/switch markers (P1.6, Issue #125)
are implemented in repository code/tests; P1.5/P1.6 were deployed in the 2027-01-02 P1.7
release (`d1f1e43`/schema v10), while Issue #136 host deploy is pending an owner local-admin
window. Host cutover and fallback script update/smoke completed in P1.7 (report:
[2027-01-02 P1.7 cutover/reboot](isolation/2027-01-02-p17-cutover-reboot.md)), and the mandatory
P1.5 manual mirror smoke (historical user-only) plus P1.6 pilot checks completed in the P1.7
pilot. P1.8 security gate (including expanded mirror review) and P2.1–P2.3 remain pending; no
model, unit-hardening, or voice changes.

### Session aliases and switch markers (`/alias`, `/aliases`, `/unalias`, `/resume`)

ADR-0007 §7 / Issue #125/P1.6 implements chat-scoped aliases and durable switch markers in
repository code/tests with no additional config, schema, unit, or model changes; they are deployed
on the target host in the 2027-01-02 P1.7 release (`d1f1e43`/schema v10) and were smoke-tested in
the P1.7 pilot:

- `/alias <name>` assigns an alias to the currently bound session; `/alias <name> <session-id>`
  validates and assigns an alias to a session in the current trusted project even when unbound;
  `/aliases` lists aliases for this chat across currently trusted projects with trusted project
  key, alias, and bounded short session ID (first 8 ASCII chars), capped at 50 with an omitted
  note; `/unalias <name>` removes a chat alias without changing binding. Syntax is
  `[a-z0-9][a-z0-9_-]{0,31}` (1–32 ASCII bytes). `/resume <alias|session-id>` resolves a current
  chat/project alias first, rejects an alias that belongs to another project in this chat without
  falling back to a session ID, and otherwise treats the argument as a session ID as before.
  `/sessions` shows `- <alias> (<short-id>) — <title>` for aliases in the current project;
  `/status` and `/help` show `Session: <alias> (<id>)` when the bound session has a chat/project
  alias (otherwise existing `Session: <id>`/`none`), keeping live mirror state unchanged.
- Validation runs before saving or resolving: safe session ID, OpenCode `get_session` success
  (404/error static), non-archived session, and exact `location.directory` equality with the
  current trusted project's configured path (no canonicalization, no user paths). Replies are
  static and never echo raw arguments, paths, titles, or content; validation failures,
  collisions/duplicates/other-project conflicts, and store errors do not save, change binding, or
  emit a marker. Alias commands are allowed during an active run because they do not switch the
  bound session. `/status`/`/help` alias labels are chat/project scoped (aliases in other projects
  are ignored).
- Successful `/project` (only when the project actually changes), `/resume` (including explicit
  resume of the same session), `/new` and automatic pult session creation, and explicit `/mode`
  only when the mode actually differs enqueue exactly one plain-text marker
  `─── переключено на <project> / <label> ───` through the durable outbox before the command
  reply (FIFO/retry/intact; terminal cleanup scrubs payload). `<project>` is the trusted project
  key; `<label>` is the bound session's chat/project alias, else its short 8-character ID, else
  `none`. Failed/blocked/invalid/no-op commands and alias create/list/delete emit no marker.
  Markers are informational Telegram messages only: never sent to OpenCode/model, never in
  prompts/captions/queued/pending/inbox, and logs contain only static events without marker text,
  project, alias, or session label. `/project` also triggers mirror `request_recheck`, and `/new`
  emits the marker once inside `ensure_new_session` before the reply/prompt.

### Full-session TUI/GUI↔Telegram mirror (`[bridge]`) and mandatory manual smoke checklist

ADR-0007 §3 / Issue #123 + ADR-0008 / Issue #136 implement the bounded full-session mirror in
repository code/tests. P1.5 user-only mirror was deployed on the target host in the 2027-01-02
P1.7 release (`d1f1e43`/schema v10) and its historical bounded reverse-mirror smoke (with
signature; no echo/assistant mirror) completed in the P1.7 pilot; Issue #136 host deployment is
pending an owner local-admin window. Configuration is the optional strict `[bridge]` section
(config file + restart, no live reload):

- `mirror_poll_ms = 1000` valid `750..=5000`; `max_concurrent_mirrors = 4` valid `1..=32`;
  `instance_label = "GhostLink"` valid 1–32 ASCII `[A-Za-z0-9._-]` (never hostname-derived).
  Invalid/unknown values fail `--check-config`/startup with static errors that never echo raw
  values; the safe summary logs numeric values and the safe label; `Config::Debug` remains
  redacted for allowlist/paths.
- Allowlisted positive private chats with a bound safe session are polled in both `pult` and
  `bridge` modes; unbound chats never poll, and idle sessions mirror. Selection includes
  `type=user` and `type=assistant` messages; other types are ignored. User text/images keep the
  existing bounds/signature; Telegram-origin echoes (`└─ Отправлено из Telegram`, legacy prefix,
  `msg_tg_<update_id>`, daemon `msg_<32 lowercase hex>` prompt IDs, own bot messages) are
  skipped with static reasons and cursor advance.
- Assistant text mirrors only completed visible text (`assistant_text()`, text content parts
  only; reasoning/tools/non-text ignored; no assistant images). If `finish` is absent (partial/
  streaming), nothing is sent and the cursor does not advance past it; the cycle stops and
  retries. Finalized empty/whitespace/tool-only assistant messages are skipped/advanced with a
  static reason. Finalized non-empty text is HTML-escaped/chunked ≤4000 UTF-16 with the distinct
  italic signature `<i>└─ Ответ из <instance_label>.OpenCode.TUI</i>` on the last chunk only.
  Each assistant message's nearest preceding user message determines origin: Telegram-origin
  user prompts cause all assistant entries until the next user prompt to be skipped with a
  static reason and cursor advance (final answer stays outbox-only, no duplicate); TUI-origin
  finalized assistant entries with visible text mirror once (empty/tool-only tool steps
  skipped/advanced). Origin lookup uses bounded OpenCode message pagination (`limit` ≤200,
  first page `order=asc|desc`, optional `type=user|assistant`, opaque `cursor`): at most 4
  message pages + 4 older origin-lookup pages per cycle. Cursor pages omit `order` (API rejects
  cursor combined with order) and keep the same optional `type` filter as the first page; origin
  lookup follows the same unfiltered cursor chain as the first message page and retains only
  `type=user` nodes. Unknown/orphan origin is fail-safe skipped with a static reason and cursor
  advance.
- User images are inline JPEG/PNG/WebP with matching MIME/magic, at most 4 valid per message,
  ≤10 MiB decoded each, validated before any send; unsupported files skip with static reasons.
  User text is HTML-escaped/chunked ≤4000 UTF-16 with the user signature
  `<i>└─ Отправлено с <instance_label>.OpenCode.TUI</i>` on the last chunk only; first image
  caption carries escaped text + newline + signature when ≤1000 UTF-16 units, otherwise a
  signature-only caption and separate text chunks; later images have no caption.
- Cursors are `bridge_cursors` metadata per `(chat_id, session_id)` (schema v10 unchanged);
  first bind or session switch bootstraps to the newest mirrorable user/assistant message or
  empty marker without forwarding history; mode switches with the same session preserve/resume
  the cursor; restart resumes it. Errors back off 1/2/4/8/15 s capped at 15 s and reset on
  success; global concurrency is capped. Direct delivery is best-effort and not durable:
  ambiguity/crash can duplicate at-least-once or lose a message; no mirror payload/text/bytes/
  base64/signature/marker is stored in SQLite or logged, and outbox/menu/permissions are
  untouched.
- Session availability requires successful `get_session` and exact `location.directory` equality
  with the chat's trusted project path (no canonicalization); 404/deleted, archived, missing/
  mismatched location, or invalid session IDs pause the chat/session with one static content-free
  notice (`Reverse mirror paused: bound session unavailable. Use /resume, /new, or /mode to
  resume mirroring.`) and status `Mirror: paused: session unavailable`, without spam or
  auto-switch. Transient 5xx/network errors back off without pausing. Resume only after an
  explicit successful `/resume`, `/new`, or `/mode` change (failed commands do not clear pause);
  switching to pult with a bound session keeps mirroring active and `/mode` rechecks.
- Logs contain only static event/status/reason/error kind/HTTP status/count/safe IDs; never text,
  captions, filenames, base64/bytes, tokens/passwords, project paths, prompt marker, or full
  signatures.

**Manual mirror and P1.6 alias/marker smoke checklist (P1.5/P1.6 steps completed historically in
the 2027-01-02 P1.7 pilot; repeat all steps including Issue #136 full-session mirror checks after
the next owner local-admin deploy/rollback verification):**

1. Confirm the host is on the new release/schema as recorded by that deploy step, `--check-config`
   passes with `[bridge]` defaults/overrides as configured, and `ghost-linkd.service` is the sole
   poller.
2. In an allowlisted private chat, verify unbound `/status` and `/help` show `Mirror: disabled`;
   bind with `/new` or `/resume`, then verify `Mirror: active` and no paths in both `pult` and
   `bridge` modes.
3. Send new text in the bound session's TUI (not Telegram): verify escaped HTML text and exact
   user signature in Telegram; send a long (>4000 UTF-16) text and verify ordered chunks ≤4000
   with one signature on the last chunk. Verify a finalized TUI-originated assistant reply mirrors
   with the distinct `Ответ из` signature on the last chunk (long assistant reply chunked/escaped),
   partial/streaming assistant text is not sent before completion, empty/tool-only steps are
   skipped, and no Telegram-originated prompt echoes back.
4. Send a Telegram-originated prompt in both `pult` and `bridge` modes: verify the OpenCode prompt
   ends with exactly one `└─ Отправлено из Telegram` marker (also for image/album, PDF, voice, and
   queued/stale-confirmed dispatch), no marker is stored in SQLite/logs/outbox, the final answer
   arrives once via the durable outbox, and the corresponding assistant session entries are not
   mirrored again (no duplicate).
5. Send 1–4 supported JPEG/PNG/WebP user images from the TUI with a short caption and with
   >1000-UTF-16 text: verify caption fit vs signature-only caption plus text chunks, later images
   captionless, and unsupported/oversize/more-than-4 files skipped without blocking remaining
   valid content. Optionally verify a long tool-heavy TUI run resolves origin through bounded
   pagination without duplicates or unbounded requests.
6. Verify existing TUI history is not forwarded on first bind/session switch; verify a new
   message after cursor resumes; switch `/mode pult` with the same bound session, add a TUI
   user/assistant message, and verify mirroring continues without replaying old history; switch
   back `/mode bridge` and verify cursor resume; restart the daemon and verify stored cursor
   resume.
7. Delete/archive or mismatch a bound session or make it unavailable: verify one static pause
   notice, `/status` `Mirror: paused: session unavailable`, no repeated notices while paused, and
   resume only after explicit successful `/resume`, `/new`, or `/mode` change; verify a transient
   backend error backs off without pausing.
8. Confirm graceful shutdown remains prompt, menu clearing/`clean_shutdown=1` work, SQLite
   `bridge_cursors` contains metadata only (no text/base64), outbox/inbox contain no mirror
   payload/marker, and logs contain no mirror text/caption/filename/base64/token/path/marker/full
   signature.
9. Aliases and switch markers (P1.6): verify scoped menu includes `/alias`, `/aliases`, `/unalias`;
   `/alias <name>` (bound) and `/alias <name> <session-id>` (unbound/current project),
   `/aliases` across trusted projects capped/no titles/paths, `/unalias`, `/sessions` alias/short
   labels, `/status`/`/help` alias plus ID, and `/resume <alias>`/`/resume <session-id>` including
   current-project alias precedence, other-project alias rejection, archived/404/wrong-project
   static failures, and active-run behavior. Verify exactly one durable outbox marker
   `─── переключено на <project> / <label> ───` (alias, short ID, or `none`) arrives FIFO before
   the relevant reply on successful `/project` change, `/resume`, `/new`/auto-session, and actual
   `/mode` change; same-mode `/mode`, `/project` same/blocked/unknown, invalid/failed `/resume`/
   `/new`, and alias CRUD/list emit none. Confirm markers are absent from prompts/OpenCode
   requests/captions/queued/pending/inbox and logs contain no marker/project/alias/session labels;
   outbox terminal rows are scrubbed.
10. Record sanitized evidence in the P1.7/P1.8 report (P1.8 must include the expanded full-session
    mirror security review), then proceed to cutover/fallback gates.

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

### Ingress rate limits: drops, static warning, triage, and tuning

ADR-0007 §5 / invariant I15 adds memory-only ingress rate limiting in `ghost-linkd` with an
optional `[rate_limits]` configuration section (defaults: `enabled = true`,
`message_capacity = 20`, `message_refill_per_min = 30`, `callback_capacity = 12`,
`callback_refill_per_min = 12`, `emergency_capacity = 5`, `emergency_refill_per_min = 5`).
Capacities are bounded to 1–1000 and refill rates to 1–10,000 per minute. Configuration is loaded
only at startup: edit the config file and restart `ghost-linkd` (there is no live reload);
restarting also resets all in-memory buckets, album reservations, and warning windows.
`enabled = false` bypasses limiting for rollback. Invalid/unknown values fail `--check-config` and
startup fast without logging raw values.

Behavior and drop semantics:

- Rate limiting applies only to allowlisted owners in private chats, after allowlist/private
  admission and, for messages, after the duplicate `update_id` check (duplicates consume no
  tokens), and before inbox insertion, parsing, backend calls, pending-action consumption, queued
  changes, or Telegram actions. Strangers and group/channel updates remain silent and never reach
  the limiter.
- Buckets are per `(from_id, chat_id)` for three independent streams: Message (all text, media,
  and non-emergency commands), Callback (callback queries), and Emergency (`/cancel` and `/stop`,
  including an optional valid `@bot` suffix and no extra arguments, matched before general command
  parsing). Refill is continuous per second from the per-minute rate.
- Album media groups reserve one Message token per `(chat_id, media_group_id)` on the first item;
  covered members do not consume additional tokens even if the Message bucket is depleted. If the
  first item is over limit, the group is marked denied for a 15 s TTL (longer than the 3 s album
  collection maximum) so all of its items are dropped without consuming tokens or inserting
  partial inbox rows.
- Over-limit updates advance the Telegram offset (so they are not redelivered) and are dropped
  with no inbox row, parse, backend call, pending-action consumption, or Telegram action. At most
  one static content-free warning (`Rate limit exceeded. Some updates were dropped; please wait
  and try again.`) per chat per 60 s window is sent directly best-effort for over-limit
  message/emergency drops. Callback drops are silent (no callback answer or warning). Warning
  send failures log statically and never fail the poll loop.
- Bucket, album-reservation, and warning maps are bounded in memory (512 entries each) with idle
  GC/eviction and are reset on restart. No SQLite schema change or persisted rate-limit state
  exists; dropped updates are intentionally not persisted and never replayed.
- Logs contain only static metrics/identifiers: `poll batch processed` includes `rate_limited`,
  drops log `Telegram update dropped by ingress rate limit` / `Telegram callback dropped by
  ingress rate limit` with `update_id`, `chat_id`, `stream`, and `warning` (no message text,
  caption, command arguments, callback data, file IDs, or tokens); warning send failure logs
  `failed to send rate limit warning; continuing poll loop` with `error_kind` only.

Triage:

- A burst of drops with one static warning is expected during an accidental flood or a tight
  client loop; confirm the owner client is not retrying/resending automatically and wait for the
  refill rate (or check the caller's loop). Check the sanitized journal for
  `Telegram update dropped by ingress rate limit` and `rate_limited=` count; `stream=emergency`
  means `/cancel`/`/stop` hit their independent bucket. A callback spam burst logs
  `Telegram callback dropped by ingress rate limit` and produces no answer/action. If no inbox row
  exists for a dropped update, that is expected; do not manually insert rows or replay prompts.
- If the bot stops replying to normal messages, check whether Message capacity is exhausted by a
  flood and whether `/cancel` and `/stop` still work via their independent Emergency bucket
  (unless Emergency is also exhausted). `/cancel` and `/stop` are the emergency escape path; if
  those are dropped too, wait for emergency refill or restart the daemon after identifying the
  source.
- A warning send failure (`failed to send rate limit warning; continuing poll loop`) is non-fatal
  and does not retry that warning; subsequent drops are still rate-limited and the 60 s warning
  window still suppresses flooding. Check Telegram connectivity separately if warnings are being
  lost.
- State is memory-only: restarting `ghost-linkd` clears all buckets/reservations/warnings and
  temporarily restores full capacity. This is a deliberate operational trade-off, not a way to
  bypass limits under sustained flooding.

Tuning and rollback (local admin console + config file/restart only):

- Edit `[rate_limits]` in the config file; keep `enabled = true` unless performing a temporary
  rollback. Values must be positive and bounded (capacities 1–1000, refills 1–10,000 per minute);
  changes require a standard daemon restart and are not live-reloaded.
- Validate with `ghost-linkd --config <path> --check-config` (safe summary logs
  `rate_limits_enabled` and the numeric limits only; invalid/unknown values fail without echoing
  raw contents). Then restart `ghost-linkd` in a planned window using the single-poller handoff
  procedure; confirm the new summary in the journal and that normal traffic is no longer hitting
  limits.
- For an emergency rollback, set `enabled = false` in the config file, validate with
  `--check-config`, and restart. Re-enable and restart once the flood/loop source is fixed.
  Warning, bucket, and album-reservation state resets on every restart; there is no schema
  migration or persistent state to clean up.

### Incoming image attachments and albums and polite refusals

Allowlisted private-chat messages may carry one photo or one JPEG/PNG/WebP image document up to
10 MiB with an optional caption (the caption becomes the prompt text, or `Please analyze the
attached image.` when absent), or a Telegram media-group album of 1–10 such image items (up to
10 MiB per image and 30 MiB decoded total) sharing `media_group_id`. Albums are collected in
memory across adjacent polls with a 750 ms idle debounce and a 3 s maximum wait, flush at 10 items
or before a same-chat non-album message, and are ordered by `message_id` ascending. While an album
is pending the next `getUpdates` uses a 1 s timeout so the debounce flushes promptly. Every
rate-limit-admitted album item is inserted into `inbox` before its offset is acknowledged (I15
rate-limit drops are acknowledged without inbox rows); duplicate `update_id` values are ignored
without consuming rate-limit tokens, and collection state is memory-only, so a crash/restart never
auto-dispatches or replays uncertain album rows.

At dispatch the daemon validates metadata for all items first, calls `getFile` and the Bot API
file endpoint for each item with bounded chunks, 30 s timeout, disabled redirects, validated
relative paths, per-item 10 MiB and total 30 MiB decoded caps, zero-byte rejection, and magic-byte
validation matching each declared MIME; only then does it send one transient OpenCode prompt
`files` array (single images keep `name: image.<ext>`; albums use ordered `image-1.<ext>`,
`image-2.<ext>`, ... up to `MAX_PROMPT_FILES = 10`) and one no-retry prompt call. Any item failure
(unsupported/malformed media, >10 items, oversized metadata or download, magic mismatch, download
failure) refuses the whole album atomically with no partial prompt, OpenCode call/run, or automatic
retry. Album captions are non-empty item captions joined by a blank line in order, or the static
fallback `Please analyze the attached images.`; captions bypass free-text form answers and slash
captions never run commands.

Stale images/albums show the normal Send anyway / Discard confirmation with the full caption (or
`(image attachment)` for a single image / `(image album, N images)` for an album) plus per-item
MIME/size metadata, use the full-document-before-buttons path when long, and re-download only
after confirmation. Stale album metadata is validated before creating the confirmation:
unsupported/invalid metadata, >10 items, >10 MiB per item, or >30 MiB reported total receive the
static refusal with no pending action, keyboard, or download; albums with unknown reported sizes
still confirm and enforce the 30 MiB decoded cap at dispatch. Busy Queue/Interrupt pending actions and queued prompts keep only safe
metadata lists and caption text and download at dispatch, so a failed download/preparation leaves
a failed run/notice without prompt replay. Discard and expiry never download. Schema v9 is
unchanged: `attachment_json` on `inbox`, `pending_actions`, and `queued_prompts` stores a v2 JSON
list (`version:2`, `attachments` array) of safe metadata and also decodes legacy v9 single-image
objects as one-item lists; schema v10 preserves these columns (the media model itself needed no
SQL migration). Raw bytes, base64, file IDs, filenames,
captions, and tokens are never in logs or `Debug` output (captions remain only in the existing
prompt text fields). Never paste raw image payloads, file IDs, or captions into chat or issues
when triaging.

The owner's local TUI bridge (outside this repository) also supports images in both directions
and was live-verified on 2026-12-31: Telegram→TUI forwards photos (largest size) and image
documents JPEG/PNG/WebP up to 10 MiB with caption/fallback, magic/limit checks, and a transient
`files` data URL to the local OpenCode TUI with no echo back; TUI→Telegram sends up to 4 images
per message (10 MiB each) via `sendPhoto` with an HTML-escaped caption plus an italic signature
line and no echo. Both paths log no content or secrets (31 loopback bridge tests: 16 forward, 15
reverse). Current repository limits: the bot daemon supports single images, bounded albums (1–10
images, 10 MiB each / 30 MiB total), single PDF documents (10 MiB; bounded local `pdftotext` with
`poppler-utils` required and verified separately below), and opt-in single voice messages (10 MiB,
1–300 s Ogg/Opus with explicit `[voice] transcription_model`; disabled by default and requiring
the live-verification gate below); JPEG/PNG/WebP, PDF, and opt-in voice only, no `audio` music
files or other document types; GhostLink bot reports remain text/emoji only (no outbound bot
media attachments). P0.1 on 2027-01-02 deployed release `f5d64a4`/schema v9 and live-verified
albums and single PDF documents with synthetic input and the durable outbox; later that day P1.7
deployed `d1f1e43`/schema v10 preserving the same media behavior and metadata model. Voice
remains disabled/postponed and was not live-verified. See the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md) and the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md). The owner's
local TUI bridge parity for albums/PDF/opt-in voice was done operationally outside this
repository (Issue #99) and is owner-operated.

Expected non-failure refusals: `Only text, images (JPEG, PNG, WebP), PDF documents, and voice
messages are supported.` for unsupported/non-image/non-PDF/non-voice documents, stickers, video,
`audio` music files, animations, PDF or voice in an album, malformed metadata, or an album
containing such an item; `Voice messages are not enabled.` for any voice message without
`[voice] transcription_model` (checked before download/busy/pending); `Voice transcription is not
available right now.` when the configured model is missing/disabled/non-audio/wrong-type or the
location-scoped catalog fails; `Image is
too large. The maximum size is 10 MiB.` for a single oversized image; `The PDF document is too
large. The maximum size is 10 MiB.` for an oversized PDF metadata report/download; `The album is
too large. Each image must be at most 10 MiB and the total at most 30 MiB.` for album size limits;
`An album can contain at most 10 images.` for over-limit albums; the static PDF download/magic/
extraction refusals above; safe static notices for `getFile`/download failures or unknown/
mismatched image bytes. These paths never call OpenCode and are never retried automatically; the
owner can resend valid media/text manually.

### Incoming PDF documents, limits, refusals, and `poppler-utils` verification

Issue #94 adds single non-album `application/pdf` documents for allowlisted private chats; under
P0.1 on 2027-01-02 the feature was deployed on release `f5d64a4`/schema v9 and live-verified with
a synthetic 622-byte PDF (bounded local extraction produced 47 characters, prompt accepted, final
answer delivered through the durable outbox; see the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md)). A PDF message up to
10 MiB with an optional caption becomes one no-retry text-only OpenCode prompt; raw PDF bytes are
never sent as prompt `files`. PDF inside a media group (album) is refused atomically together
with the album and never downloaded. The adapter validates exact trimmed/case-normalized MIME,
bounded metadata, optional sanitized filename, and accepts Telegram-reported sizes up to 1 GiB
metadata only to refuse >10 MiB before download. At fresh/confirmed stale/queued dispatch the
daemon reuses the validated `getFile`/Bot API file endpoint download (disabled redirects, 30 s
timeout, zero-byte rejection, hard 10 MiB streaming cap), requires the `%PDF-` magic prefix, and
writes validated bytes to a unique service-private temporary file (mode `0600`, removed on every
success/error/timeout/drop path). It then runs fixed `pdftotext` with fixed argv
`-q -enc UTF-8 -f 1 -l 101 <temp_path> -`, no shell, cleared environment plus minimal
`PATH=/usr/bin:/bin`, null stdin/stderr, and a 10 s timeout with kill+reap. The `-l 101` bound is
a bounded page probe for the first 100 pages plus one extra: poppler emits one form-feed
(`\x0c`) separator per page including the last, so stdout is split on form feeds, the single
trailing empty segment after the final separator is dropped, only the first 100 pages are joined
and kept, and an extra 101st page (including an empty page) marks truncation. Stdout is capped at
a 1 MiB raw read and 100,000 Unicode characters (UTF-8 boundary) with a fixed truncation marker
appended once; NUL/control characters except newline/tab are dropped, text is trimmed, and
empty/whitespace output fails. Extracted text is transient: the prompt text is the caption (or `Please analyze the
attached PDF document.`) followed by fixed `----- BEGIN EXTRACTED PDF TEXT -----` /
`----- END EXTRACTED PDF TEXT -----` delimiters. Extracted text, PDF bytes/base64, `file_id`,
filename, and caption never appear in logs/`Debug`; SQLite preserves the metadata-only v9
`attachment_json` model (v2 list, kind `pdf`) in schema v10 plus existing caption text columns. Stale PDFs
show the full caption (or `(PDF document)`) and `PDF: application/pdf (<size> bytes)` metadata
without file_id/filename, with document-before-buttons for long content; Discard/expiry never
download, Send anyway downloads/extracts once. Busy Queue/Interrupt and queued prompts keep only
metadata+caption and extract once at dispatch; failures get static refusals/notices with no
automatic retry. Unsupported media refusal text is `Only text, images (JPEG, PNG, WebP), PDF
documents, and voice messages are supported.` (`audio` music files and all other media remain
unsupported; voice without opt-in gets the specific `Voice messages are not enabled.` refusal).

Static PDF refusals (no OpenCode call/run/retry): `The PDF document is too large. The maximum
size is 10 MiB.`, `Could not download the PDF document from Telegram. It was not sent to
OpenCode.`, `The PDF document could not be verified as a valid PDF file. It was not sent to
OpenCode.`, and `Could not extract readable text from the PDF document. It was not sent to
OpenCode.` (empty/whitespace, timeout, encrypted/unreadable/corrupt, non-zero exit, I/O error, or
missing binary). These paths never include filenames or raw errors.

**Deployment prerequisite (`poppler-utils`)**: PDF support requires `pdftotext` from
`poppler-utils` on the runtime host; GhostLink does not install packages automatically. Before
enabling/deploying PDF support, verify on the target host under the hardened service identity:

```bash
command -v pdftotext
pdftotext -v
sudo -u ghostlink pdftotext -v
# If the service user cannot execute/read the binary (for example due to hardening), verify the
# installed package/path and unit sandboxing without weakening hardening; do not auto-install.
```

`pdftotext -v` prints version information to stderr (sanitized/static verification only; do not
paste raw environment/paths into chat or issues). On 2027-01-02 P0.1 verified `pdftotext` 26.12.0
executable and working as OS user `ghostlink` under service hardening on the target host; see the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md). If `pdftotext`
is missing or not executable under the service user, PDF messages receive the static extraction
refusal with no OpenCode call and no retry; fix the dependency under normal change control and
re-verify. No host/package or unit configuration was changed by Issue #94 or P0.1 for PDF. The
locked-down temp handling relies on the service's private temp directory and `0600` mode; temp
files are removed on every path.

### Incoming voice messages, opt-in enablement, refusals, and live-verification gate

Issue #95 adds opt-in Telegram voice messages for allowlisted private chats (deployed in the
`f5d64a4`/schema v9 P0.1 release and carried into the `d1f1e43`/schema v10 P1.7 release, but
**not live-verified**; voice live
verification did not pass, the temporary probe failed with HTTP 404 then empty/transient timeout,
the owner postponed voice, and config was reverted to pre-media without `[voice]`; see the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md)). Voice is **disabled by default**:
when `[voice] transcription_model` is absent or empty, every fresh, stale, busy, or queued voice
message receives the static refusal `Voice messages are not enabled.` with no `getFile`, download,
catalog query, transcription, prompt, run, or retry (checked before metadata/busy work too). Only
single non-album `message.voice` messages are accepted; `audio` music files, stickers, video,
combined media keys, and voice inside albums remain unsupported. Metadata requires a bounded
`file_id`, duration 1–300 s, optional `mime_type` absent or `audio/ogg`, and optional positive
size up to 1 GiB metadata (>10 MiB retained to refuse before download); no filename is stored.
Download runs only at fresh/confirmed-stale/queued dispatch with the existing validated relative
path, disabled redirects, 30 s timeout, zero-byte rejection, hard 10 MiB streaming cap, and
token/`file_id` scrubbing; bytes must match Ogg/Opus magic (`OggS` at start and `OpusHead` within
the first 64 bytes). Mismatches, oversized files, and download failures get static refusals with no
transcription/prompt/run/retry.

**Enablement steps (after review/merge and explicit owner approval; not performed by Issue #95):**

1. Confirm the intended project-scoped catalog contains an enabled audio-capable model. The
   production catalog already lists some audio-capable chat models; `opencode-go/mimo-v2.6-flash`
   is **only an example to verify**, not a default or enabled setting. Query the catalog locally
   with the configured OpenCode credentials without printing secrets (the location is the exact
   trusted project path):

   ```bash
   # Example read-only check; run locally, never paste credentials or raw catalog dumps.
   read -r -s OPENCODE_PASSWORD < <(sudo cat /etc/ghostlink/credentials/opencode_password)
   curl -sS --user "opencode:${OPENCODE_PASSWORD}" \
     'http://127.0.0.1:4096/api/model?location%5Bdirectory%5D=%2Fpath%2Fto%2Ftrusted-project&types=chat' \
     | jq '.data[] | select(.type == "chat" or .type == "transcription")
            | select((.capabilities.input // []) | index("audio"))
            | {providerID, modelID, enabled, type}'
   unset OPENCODE_PASSWORD
   ```

   If a fresh project path returns 0 models, warm OpenCode with a normal session/provider call
   first (cold-start behavior is documented above).
2. Choose an exact enabled `provider/model` from that output and edit the root-only production
   configuration `/etc/ghostlink/ghost-link.toml` under normal change control with a root-only
   backup: add `[voice]` and `transcription_model = "<provider>/<model>"` (strict plain
   `provider/model`, no `#variant`, whitespace, URL, or path syntax). Keep the config file
   root-only/service-readable per existing ACLs.
3. Run `ghost-linkd --config /etc/ghostlink/ghost-link.toml --check-config` as the `ghostlink`
   service user and verify exit 0 plus safe summary showing `voice_enabled=true` without the model
   value; `--check-config` is side-effect free.
4. **Live-verification gate (mandatory before enabling production voice):** with a synthetic
   Ogg/Opus voice sample (no personal audio) verify through a test/staging or controlled bot
   session that (a) the location-scoped catalog validation accepts the configured audio-capable
   model, (b) the experimental `POST /api/experimental/generate/transcription` endpoint returns a
   trimmed non-empty transcript and real model behavior works, (c) the transcript reaches OpenCode
   as a single text-only prompt with no `files` and no slash-command/form execution, and (d) logs
   and SQLite (`attachment_json` metadata only) contain no transcript, audio, base64, `file_id`
   in logs/`Debug`, or token, with zero base64/data-URL patterns. If any step fails, revert
   `[voice]` to disabled/remove it and keep the static refusal behavior; do not add a local
   STT/Whisper bridge.
5. Only after the live gate passes may production voice be enabled. Never enable it by default in
   the example config or docs; on the current target host (`d1f1e43`/schema v10) voice remains
   disabled/postponed and not live-verified, with config kept without `[voice]`
   (`640 root:ghostlink`, `voice_enabled=false`).

Safety/refusals: transcription uses only the experimental endpoint single-attempt (60 s timeout,
no retry) with locally validated model/Ogg bytes, transient base64 in memory/loopback request,
error scrubbing (password/base URL/model/base64/data URI/filename/URI tokens), and redacted
`Debug`; no request body or transcript is logged. A valid transcript becomes transient prompt text
as-is, is never stored in SQLite/logs/`Debug`, and never executes commands/forms even if it begins
with `/`. Static voice refusals (no OpenCode prompt/run/retry): `Voice messages are not enabled.`,
`Voice transcription is not available right now.`, `The voice message is too large. The maximum
size is 10 MiB.`, `Could not download the voice message from Telegram. It was not sent to
OpenCode.`, `The voice message could not be verified as a valid Ogg/Opus audio file. It was not
sent to OpenCode.`, and `Could not transcribe the voice message. It was not sent to OpenCode.`
Stale voice confirmations show `(voice message)` (or caption) plus `audio/ogg`, duration, and size
metadata without `file_id`/filename, document-before-buttons for long content, Send anyway
transcribes once, Discard/expiry never download/transcribe. Busy Queue/Interrupt and queued voice
store only metadata (no transcript) and transcribe once at dispatch; failures mark the run failed
with a static notice and never requeue/retry. No local STT engine; production voice remains
disabled/postponed and not live-verified until the owner explicitly opts in and performs the gate
above (P0.1 temporary probe failed and was reverted).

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
orders after it; `opencode.service` is enabled at boot and normally already active. The daemon
tolerates OpenCode being unreachable at startup and reconnects/reconciles once it is up. The current
hybrid configuration keeps `ghost-linkd.service` disabled at boot; do not enable it without a new
decision. Before starting or restarting the daemon while the local TUI bridge is active (the default
state), stop the bridge first and confirm only one bot-token poller runs. Prefer a quiet window for
maintenance; active runs and pending confirmations are reconciled on startup, but an in-flight
request can be interrupted (use `/cancel` in Telegram first if appropriate). After a manual
`ghost-linkd` window, stop the daemon cleanly and restore the local bridge active.

Expected clean shutdown evidence:

- journal lines `Telegram bot commands registered` (static startup counts),
  `shutdown signal received; stopping tasks`, `outbox worker stopped`,
  `Telegram bot command menu cleared`, and `clean shutdown marker recorded`;
- `STOPPING=1` sent to systemd, exit code 0, `Result=success`, `ExecMainStatus=0`;
- `runtime_state.clean_shutdown=1`; systemd does not restart it (`Restart=on-failure` only restarts
  failures), and the next startup sends no crash notice.

If the process is killed or hangs instead, `clean_shutdown` remains `0`, systemd may restart it
after `RestartSec=5`, and the next startup emits the crash notice and resynchronizes the scoped
command menu. A crash can leave the scoped menu visible until that restart or the guarded P1.7
fallback clear (fallback updated/smoked 2027-01-02; keep it disabled/no-autostart); `kill -9`
skips graceful menu cleanup.
Do not use `kill -9` for normal maintenance.

**`opencode.service` stop behavior (resolved 2026-12-31):** OpenCode 2.7.0 exits 143 on SIGTERM
(a requested stop). The repository template `deploy/systemd/opencode.service` sets
`SuccessExitStatus=143` (Issue #80), and the target host's installed unit was updated and verified
on 2026-12-31 (Issue #82; root-only backup
`/var/backups/ghostlink-4/opencode.service.pre-success-exit`): `systemd-analyze verify` passed, a
requested `systemctl stop opencode.service` ended `ActiveState=inactive`, `Result=success`,
`ExecMainStatus=143` with no `failed` state and no `reset-failed` needed, and `systemctl start
opencode.service` returned `active`/`Result=success` while remaining `enabled`; unauthenticated
`http://127.0.0.1:4096/api/info` returned HTTP 401 (health/auth intact). If an older unit without
this directive is ever restored, a requested stop can show `failed`/`exit-code`/143 until
`reset-failed`; that is not a GhostLink crash and does not justify weakening hardening. For any
future unit change, keep the root-only backup convention under `/var/backups/ghostlink-4`, run
`systemctl daemon-reload` and `systemd-analyze verify /etc/systemd/system/opencode.service`, then
verify clean stop/start.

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

Do **not** weaken unit hardening (for example `User=ghostlink`, `ProtectSystem`,
`ProtectHome=read-only` (do not relax it), `NoNewPrivileges`, capability restrictions, or broad
polkit rights) to force the sleep lock. The accepted policy is to keep this honest denial
(`exit_code=Some(1)`, no sleep lock, runs unaffected, unit hardening unchanged); do not add a
broad polkit exception. Any optional future narrow polkit change would require security review,
a narrow unit/polkit review, root-only backup, `systemd-analyze verify`, and a fresh live check.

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
| `/etc/opencode/opencode.json` | `root:root 0644` | Non-secret OpenCode provider (`opencode-go/deepseek-v4.1-flash`) and 10-rule permission baseline |
| `/var/lib/opencode/data/opencode/opencode.db` | `agent:agent 0600` (dir `/var/lib/opencode` `0700`) | OpenCode Go provider OAuth credential; necessarily readable by the `agent` OpenCode process, not other OS users |
| `/var/lib/ghostlink/ghost-link.db` | `ghostlink:ghostlink 0600` (dir `0700`) | SQLite state; may contain private content |

Check metadata only, never content:

```bash
stat -c '%a %U:%G %n' /etc/ghostlink /etc/ghostlink/ghost-link.toml \
  /etc/ghostlink/credentials /etc/ghostlink/credentials/telegram_bot_token \
  /etc/ghostlink/credentials/opencode_password /etc/opencode \
  /etc/opencode/opencode.json /etc/opencode/credentials \
  /etc/opencode/credentials/opencode_password /var/lib/opencode \
  /var/lib/opencode/data/opencode/opencode.db /var/lib/ghostlink \
  /var/lib/ghostlink/ghost-link.db
```

Rules:

- Never print, `cat`, echo, screenshot, or copy credential files or their contents into chat,
  issues, PRs, shell history, or logs. Edit root-only credential files with a root-only editor or
  secret manager while preserving owner/mode. Never put credentials in TOML or repository `.env`
  files. The OpenCode Go OAuth credential is agent-owned in
  `/var/lib/opencode/data/opencode/opencode.db` (`0600`); import it without printing values and
  delete any temporary export.
- Keep both `LoadCredential=` lines in `ghost-linkd.service` and the `LoadCredential=` line in
  `opencode.service`; missing source files make systemd refuse to start the unit.
- The local TUI bridge uses user-local credential files outside this repository. Keep them private
  and never copy them into the repo or chat.
- Validate configuration before restarting as the service user:
  `sudo -u ghostlink /usr/local/bin/ghost-linkd --config /etc/ghostlink/ghost-link.toml --check-config`.
  `--check-config` is side-effect free (no network, credentials, lock, state directory, or lifecycle
  markers) and validates strict TOML keys, allowlist shape, loopback URL, project directories, and
  timeouts. Keep the config non-secret; unknown keys fail fast.
- Back up before editing. Existing pre-upgrade, smoke, and production-configuration backups are
  root-only under `/var/backups/ghostlink-4` (including `ghost-link.toml.pre-stale-smoke`,
  `opencode.json.pre-opencode-free`, `opencode.json.pre-go-model`, and
  `ghost-link.toml.pre-projects-production`); keep backup directories `0700` and files `0600` owned
  by root, outside the repository, and never attach them to chat or issues. Before changing
  `/etc/ghostlink/ghost-link.toml`, `/etc/opencode/opencode.json`, or installed units, make a fresh
  root-only backup and verify: `--check-config` as `ghostlink` for config; after unit edits, run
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
- **OpenCode Go provider OAuth credential:** when the owner's subscription or token changes, export
  it locally from the owner's OpenCode profile (`opencode auth export`) without printing it, stage
  it briefly in a root-only `0600` temporary file outside the repository, and import it as `agent`
  with `opencode auth import --standalone` (use `--standalone` so the CLI does not attempt to bind
  a local server port; the legacy port `49374` is retired). Verify
  `opencode auth list --standalone` as `agent` shows
  `OpenCode Default stored`, delete the temporary export, and test a temporary session. Never print
  or commit the value; `/etc/opencode/opencode.json` stays secret-free and keeps the 10-rule
  baseline. See [Secrets](secrets.md#opencode-go-provider-credential-agent-owned).
- **Local TUI bridge credentials:** user-local files outside the repository; update them in the same
  window as the shared bot token and never commit or paste them.

### Applied production configuration and remaining decisions

Applied on 2026-12-31 (see the
[production configuration report](isolation/2026-12-31-production-configuration.md) and the
[final production validation report](isolation/2026-12-31-production-validation.md)):

- **Provider:** `/etc/opencode/opencode.json` uses the built-in OpenCode Go provider model
  `opencode-go/deepseek-v4.1-flash`; the mock provider is removed; the 10-rule permission baseline
  from [`deploy/opencode/opencode.json`](../deploy/opencode/opencode.json) is unchanged; no
  `--auto` or relaxed rules. Root-only backups are under `/var/backups/ghostlink-4`.
- **OpenCode Go credential:** imported into the agent-owned OpenCode data store
  (`/var/lib/opencode/data/opencode/opencode.db`, `0600` under `0700`) with
  `opencode auth import --standalone`; the real provider probe succeeded and the temporary session
  was deleted; the temporary root-only export was deleted.
- **Bot token:** the current test bot token is kept without rotation; it was never logged or
  published.
- **Enablement (2026-12-31 historical; superseded by the 2027-01-02 P1.7 cutover):** at that time
  `opencode.service` was enabled at boot and active on loopback `4096` (OpenCode 2.7.0),
  `ghost-linkd.service` stayed disabled and inactive for manual starts, and the local Telegram TUI
  bridge was active and owning the bot by default. Current P1.7 state: `ghost-linkd.service`
  enabled+active sole poller, `opencode.service` enabled+active, owner local bridge
  inactive+disabled, legacy port `49374` retired, owner TUI wrapper routed to `4096`, schema v10.
  `ghost-linkd.service` uses `ProtectHome=read-only` (no bind mounts; all other hardening lines
  unchanged) because trusted projects under `/home` need read-only traversal for startup
  validation; `/home` remains non-writable and OS permissions/ACLs protect owner home, SSH files,
  and non-trusted files.
- **Trusted projects:** 8 trusted projects are configured in `/etc/ghostlink/ghost-link.toml`
  (7 from the owner's projects root plus the existing test project), with parent traversal ACLs,
  recursive/default `agent` ACLs, `ghostlink` traversal ACL, and scoped git `safe.directory`
  entries; `--check-config` passed as `ghostlink`. Project names/paths are not listed in public
  docs.
- **Final production validation (2026-12-31, historical earlier release):** deployed release
  `ghost-linkd` from main `53d9304` (SHA256
  `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary backup
  `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`); the installed unit switched
  `ProtectHome=true` -> `ProtectHome=read-only` (previous unit backup
  `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`); `systemd-analyze verify` and
  `--check-config` as `ghostlink` passed; with local bridge handoff, the real OpenCode Go flows
  passed: `/help` includes `/variant <name>`, `/projects` lists 8 trusted projects, `/models`
  returned 42 models including `opencode-go/deepseek-v4.1-flash`, `/variant max`/`turbo`/`default`
  and `/model ...#high` updated `/status` as expected, a synthetic prompt returned
  `GHOSTLINK_REAL_OK` through the outbox (`attempts=1`), and a real permission Once flow for
  `printf 'ghostlink-real-permission-ok\n'` delivered its answer through the outbox (`attempts=1`);
  `systemd-inhibit` was still honestly denied (`exit_code=Some(1)`, no sleep lock). Clean stop
  recorded `clean_shutdown=1`, active runs 0, runs 12 done + 10 aborted, outbox 50 rows all done,
  `queued_prompts` 0, `quick_check` ok, schema v8; `opencode.service` remains enabled and active,
  `ghost-linkd.service` disabled and inactive, the local bridge active, config still OpenCode
  Go/no mock, and the 10-rule permission baseline, permissions, and credentials unchanged. The
  host was later updated the same day to `4b5f4a1`/schema v9; see the next bullet.
- **Image attachments deploy and live verification (2026-12-31, Issue #33/#84/#85):** release
  `ghost-linkd` built from main `4b5f4a1` (SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) installed with root-only
  backups `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
  `/var/backups/ghostlink-4/ghost-link.db.pre-v9`; `--check-config` as `ghostlink` passed; SQLite
  migrated v8→v9 preserving rows (pre counts: inbox 62, chat_state 1, runs 22, pending_actions 10,
  pending_forms 3, queued_prompts 0, outbox 50, runtime_state 3; post-start schema v9 with
  `attachment_json` columns present, active runs 0, `quick_check` ok); startup logs clean (daemon
  ready, outbox worker started, OpenCode event stream connected). Owner's local TUI bridge updated
  outside the repository for images both ways (Telegram→TUI photo/image document ≤10 MiB with
  caption/fallback and no echo; TUI→Telegram `sendPhoto` up to 4 images/10 MiB with escaped
  caption + italic signature and no echo; 31 loopback bridge tests) and live-verified. GhostLink
  bot live-verified with a real synthetic-caption JPEG photo through the real OpenCode Go
  provider (`image attachment downloaded and validated` `bytes=5418`, `image prompt accepted`
  `run_id=23`, real model answer through durable outbox `outbox_id=51 attempts=1`) and a real
  `shell` permission card approved Once (`decision="once"`); leak scan found 0 base64/data URLs
  in journal and attachment metadata only in SQLite (inbox count 1, pending/queued 0). Cleanup:
  `clean_shutdown=1`, active runs 0, outbox 51 rows all done, schema v9; `opencode.service`
  enabled+active (health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), local
  bridge active; no host config/hardening changes beyond the previous state. Limits: one image per
  Telegram message, ≤10 MiB, JPEG/PNG/WebP only; no albums/grouping, voice/PDF/other docs, or
  outbound bot images; bridge TUI→Telegram supports up to 4 images per message while the bot path
  stays single-attachment. Report:
  [image attachments live report](isolation/2026-12-31-image-attachments-live.md).
- **P0.1 media deploy/live verification (2027-01-02, Issue #102):** release `ghost-linkd` built
  from main `f5d64a4` (media release albums/PDF/opt-in voice; later docs-only guide `361124c` did
  not alter code; SHA256 `cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`)
  installed with root-only backups `/var/backups/ghostlink-4/ghost-linkd.pre-f5d64a4`,
  `/var/backups/ghostlink-4/ghost-link.toml.pre-media`, and
  `/var/backups/ghostlink-4/ghost-link.db.pre-media`; no hardening changes (unit retained
  `ProtectHome=read-only`/hardening), no schema migration (schema v9 unchanged), config/unit and
  10-rule OpenCode permission baseline unchanged, no `--auto`, production model remains
  `opencode-go/deepseek-v4.1-flash`. `pdftotext` 26.12.0 was verified executable/working as
  `ghostlink` under service hardening. Synthetic live verification: two-image album accepted as
  one ordered prompt with final answer through durable outbox; 622-byte synthetic PDF locally
  extracted to 47 characters, prompt accepted, final answer through durable outbox. Voice gate not
  completed: temporary probe failed (HTTP 404 then empty/transient timeout), owner postponed
  voice, config reverted to pre-media without `[voice]` (`640 root:ghostlink`,
  `voice_enabled=false`), no model switch remains. Cleanup: graceful stop `clean_shutdown=1`,
  active runs 0, outbox 56 rows all done, schema v9, attachment metadata rows 7 (`image:3`,
  `pdf:2`, `voice:2`), bad payload/base64/data-URL counts `[0,0,0]`, journal payload scan 0
  findings; privileged read-only health-check all PASS (schema 9 expected, `quick_check` ok,
  `clean_shutdown` consistent, active runs 0, outbox pending/sending 0, attachment metadata 7 / 0
  base64-data-URL patterns) and owner read-only health-check PASS (`opencode.service`
  active+enabled, `ghost-linkd.service` disabled+inactive, local bridge active). Final state:
  `opencode.service` enabled+active (unauth loopback health 401), `ghost-linkd.service`
  disabled+inactive (hybrid manual), local bridge active, no host changes left beyond restored
  pre-media config. Report:
  [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).
- **P1.7 host cutover, fallback, and reboot (2027-01-02, Issues #132/#133 and P1.7 report PR):**
  release `ghost-linkd` built from main `d1f1e43` (SHA256
  `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`) deployed with SQLite schema
  v9→v10 migration and verified pre-v10 backup
  `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`; root-only backups under
  `/var/backups/ghostlink-4/` (`pre-p17-20270102-1600`); `--check-config` passed as `ghostlink`.
  Pilot manual smoke (bridge stopped, daemon active) completed P1.5/P1.6 checks (`/status`
  default `pult`, `/new`, aliases, `/resume`, `/mode`, synthetic `PILOT_OK` via durable outbox,
  bounded reverse mirror with signature/no echo/no assistant mirror (historical pre-ADR-0008 P1.5 behavior), switch markers, schema 10
  and legacy attachment decode checks, metadata rows 7 / base64-data-URL 0, active runs 0, outbox
  pending/sending 0). Cutover final state: `ghost-linkd.service` enabled+active sole poller,
  `opencode.service` enabled+active on loopback `127.0.0.1:4096`, owner local bridge
  inactive+disabled, legacy port `49374` stopped/decommissioned, owner TUI wrapper routed to
  `4096` (28 mock routing checks, session-list verification), owner TUI session migrated and
  `/resume` bound to the same session (switch marker + `Resumed`, mode `pult`). Fallback
  safeguards updated/smoked (Issue #132): 16 loopback mock tests, active-daemon refusal exit 3
  with daemon PID/state unchanged, inactive path lock/menu-clear/static warning/start, clean
  stop/restart with 16 commands and no crash notice; lock-file check is best-effort under OS
  isolation; fallback script's own OpenCode target still needs re-pointing to `4096` or retiring.
  Reboot smoke: both system services enabled+active, bridge inactive+disabled, owner
  `--mode cutover --skip-db` 5/5 PASS, privileged `--mode cutover --skip-bridge --db` all PASS
  (schema 10, v10 tables, quick_check ok, clean_shutdown consistent, active runs 0, outbox 0,
  metadata rows 7 / base64-data-URL 0); first boot start at 16:45:05 failed with Telegram request
  send error before network ready, systemd `Restart=on-failure` restarted 5 s later
  (`NRestarts=1`), second start clean (16 commands, `restart_notices=0`, no crash notice, no
  WARN/ERROR/leaks, poll `rejected=0`/`rate_limited=0`). Rollback readiness: verified schema-9
  pre-v10 backup read-only with integrity/quick_check ok; procedure and `--expected-schema 9`
  documented/tested; destructive rollback rehearsal not executed in production. Model
  (`opencode-go/deepseek-v4.1-flash`), no `--auto`, 10-rule baseline, hardening unchanged; voice
  disabled/postponed. P1.8 security gate and P2.1–P2.3 remain pending. Report:
  [P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md).
- **Host unit verification (2026-12-31, Issue #82):** the installed
  `/etc/systemd/system/opencode.service` was updated with `SuccessExitStatus=143` (root-only
  backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`); `systemd-analyze verify`
  passed; `systemctl stop opencode.service` ended `inactive`/`Result=success`/`ExecMainStatus=143`
  without `failed`/`reset-failed`; `systemctl start opencode.service` returned `active`/
  `Result=success` and remained `enabled`; unauthenticated `http://127.0.0.1:4096/api/info`
  returned HTTP 401; final state is `opencode.service` active+enabled, `ghost-linkd.service`
  inactive+disabled, and the local bridge active; Issue #80 follow-ups are closed with no
  hardening changes.

Remaining follow-ups (no full production-readiness claim yet; P1.7 host execution and its report
are complete, P0.1 media report Issue #102 and Issue #80/Issue #33 follow-ups are complete,
albums/PDF are live-verified, and voice stays disabled/postponed/not live-verified):

- `systemd-inhibit` policy is accepted (Issue #80): keep honest denial and do not add a broad
  polkit exception; an optional future narrow polkit exception would need security review and live
  verification; P2.2 re-confirms this policy post-cutover;
- keep the P1.7 cutover state (`ghost-linkd.service` enabled+active sole poller,
  `opencode.service` enabled+active, owner local bridge inactive+disabled, legacy `49374` retired,
  schema v10) and use `scripts/health-check.py --mode cutover` for periodic post-cutover
  health checks; P1.8 security gate (I1–I15) and P2.1–P2.3 remain pending;
- P1.7 fallback caveat: the owner-local fallback script is updated/smoked (Issue #132) but its own
  OpenCode service/session configuration still targets the retired legacy local port and must be
  re-pointed to `4096` or retired before relying on fallback; keep the primary daemon active
  meanwhile. Destructive rollback rehearsal was not executed in production;
- P0.1 media deploy/live verification completed on `f5d64a4`/schema v9 and was carried into the
  P1.7 `d1f1e43`/schema v10 release: albums and PDF are live-verified (`pdftotext` 26.12.0
  verified under `ghostlink` hardening), and voice remains disabled/postponed/not live-verified
  with config without `[voice]` and requires explicit opt-in plus a separate live gate before
  enabling. Any future feature needs a new Issue/ADR and security review without scope creep;
  optional Phase 5 Cloudflare heartbeat remains optional and not implemented.

No full production-readiness claim is made; the remaining follow-ups above stay open. See [Isolation](isolation.md), [Secrets](secrets.md), the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md), the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md), the
[production configuration report](isolation/2026-12-31-production-configuration.md), the
[final production validation report](isolation/2026-12-31-production-validation.md), the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md), and the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).

## 5. Safety rules

- **Secrets and private data:** never include tokens, passwords, auth headers, real Telegram user or
  chat IDs, usernames, hostnames, personal paths, message text, prompts, tool output, database rows,
  or raw logs in chat, issues, PRs, commits, or docs. Credential files stay root-only and are never
  printed or copied. Sanitize journal excerpts before sharing.
- **No `--auto`, no bypass:** never add `--auto` to OpenCode, disable or edit the permission
  baseline, approve requests outside the Telegram one-time TTL flow, answer forms directly, or
  weaken OS users, filesystem permissions/ACLs, or systemd hardening.
- **No automatic replay:** prompts, image/PDF/voice downloads, validation/magic/extraction/
  transcription failures, and failed runs are never replayed automatically. Stale messages and
  stale media require one-time Send anyway/Discard confirmation; after expiry or failure the user
  must resend explicitly. Confirmations are one-time and TTL-limited.
- **Safe maintenance:** do not edit `/etc/ghostlink` or installed systemd units without a root-only
  backup and verification (`--check-config`, `systemd-analyze verify`, `systemctl daemon-reload`),
  and never remove `LoadCredential=` or hardening lines. Keep one `ghost-linkd` instance per state
  directory (single-instance lock) and one active run per session.
- **Single poller / retired legacy service:** never run the local TUI bridge and `ghost-linkd`
  simultaneously on the same bot token; keep the legacy user-local OpenCode port `49374` retired
  and do not start another poller or repurpose legacy state outside a planned local-admin window.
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
- [Production configuration applied](isolation/2026-12-31-production-configuration.md)
- [Final production validation](isolation/2026-12-31-production-validation.md)
- [Image attachments deploy and live verification](isolation/2026-12-31-image-attachments-live.md)
- [Media albums and PDF deploy and live verification](isolation/2027-01-02-media-albums-pdf-live.md)
- [Hybrid read-only health check](isolation/2026-12-31-hybrid-health-check.md)
- [Roadmap](roadmap.md) — phases, gates, and exit criteria.
- [Documentation index](README.md)
