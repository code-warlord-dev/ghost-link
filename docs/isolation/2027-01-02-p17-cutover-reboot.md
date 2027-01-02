# P1.7 host cutover, fallback, and reboot operational report (2027-01-02)

- **Date:** 2027-01-02
- **Status:** P1.7 host deploy, schema v10 migration, pilot smoke, cutover, fallback
  safeguards, and reboot evidence recorded on the target host (release built from main
  `d1f1e43`). P1.8 security gate remains pending; P2.1–P2.3 remain pending. This is a
  bounded operational report, not a full production-readiness claim. This docs-only PR
  records sanitized evidence for the P1.7 execution and accompanying status docs.
- **Environment:** Linux target host with systemd; separate OS users `ghostlink` (daemon) and
  `agent` (OpenCode); production provider model remains `opencode-go/deepseek-v4.1-flash`
  (unchanged); no `--auto`; 10-rule OpenCode permission baseline unchanged; systemd hardening
  unchanged; voice disabled/postponed with no `[voice]` configuration.
- **Deployed artifact:** release `ghost-linkd` built from main `d1f1e43`; installed binary
  SHA256 `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`. SQLite schema
  migrated v9 → v10. Verified pre-v10 backup
  `/var/lib/ghostlink/ghost-link.db.pre-v10.bak` (schema 9, `quick_check`/`integrity_check`
  ok). Root-only backups under `/var/backups/ghostlink-4/` (`pre-p17-20270102-1600`).
  Config/unit validated; `--check-config` as `ghostlink` passed.
- **Scope:** document the local-admin P1.7 host execution summary, final cutover state,
  pilot manual smoke, fallback safeguards/smoke, reboot health checks, and rollback
  readiness. This docs-only report does not modify code, config, units, scripts, tests,
  or host state.
- **Credentials/privacy:** sanitized operational report. No real numeric IDs, full session
  IDs, hostnames, personal paths, secrets, tokens, raw logs, or message content are
  published; only aggregate counts, static statuses, and synthetic verification markers
  are recorded.

## Cutover and final state

Final state after cutover and reboot:

| Check | Observed | Status |
| --- | --- | --- |
| Release and schema | `ghost-linkd` from main `d1f1e43`; SQLite schema v10 migrated from v9; pre-v10 backup verified | PASS |
| `ghost-linkd.service` | Enabled and active; sole Telegram poller | PASS |
| `opencode.service` | Enabled and active on loopback `127.0.0.1:4096` | PASS |
| Owner local `ghostlink-telegram-bridge.service` | Inactive and disabled (emergency-only fallback, no autostart) | PASS |
| Legacy user-local OpenCode on port `49374` | Stopped/decommissioned | PASS |
| Owner local TUI routing (operational issue #133) | Wrapper outside repo routes owner terminal `opencode` TUI to system server `4096` using owner-only credential (`0600`); verification and 28 mock routing checks passed, session-list verification confirmed | PASS |
| Owner TUI session migration | Owner session migrated (export/import) to the system server | PASS |
| Telegram binding | `/resume` bound private chat to the same migrated session (durable switch marker plus `Resumed` reply); mode remains default `pult` | PASS |
| Model, permissions, hardening, voice | Model unchanged (`opencode-go/deepseek-v4.1-flash`); no `--auto`; 10-rule OpenCode permission baseline unchanged; hardening unchanged; voice disabled/postponed with no `[voice]` | PASS |

## Pilot manual smoke

Pre-cutover pilot run with the local bridge stopped and `ghost-linkd` active:

| Check | Observed | Status |
| --- | --- | --- |
| Default mode and commands | `/status` reported default `pult`; `/new`; `/alias`/`/aliases`/`/unalias`; `/resume`; `/mode` all exercised | PASS |
| Synthetic prompt delivery | Synthetic prompt `PILOT_OK` final answer delivered via the durable outbox | PASS |
| Bounded reverse mirror | Mirrored with signature; no echo mirror; no assistant mirror; switch markers observed | PASS |
| Schema and metadata | Schema 10 and v10 table checks passed; legacy attachment decode checks passed; attachment metadata rows 7; base64-data-URL patterns 0 | PASS |
| Queue/outbox state | Active runs 0; outbox pending/sending 0 | PASS |

P1.5 manual mirror smoke and P1.6 alias/marker pilot checks were completed in this P1.7
pilot window.

## Fallback safeguards and smoke (operational issue #132)

The owner-local fallback script remains outside the repository, disabled and without
autostart. It was updated per ADR-0007 §8 with backups stored outside the repository.

| Check | Observed | Status |
| --- | --- | --- |
| Loopback mock tests | 16 loopback mock tests passed | PASS |
| Active-daemon refusal | Exited 3 with static warning; daemon PID/state unchanged | PASS |
| Inactive-daemon path | Acquired its own lock, cleared scoped Telegram menu, sent static fallback-active warning, started forwarder/poller | PASS |
| Stop and restore | Fallback stopped; daemon graceful stop recorded `clean_shutdown=1` and menu cleared; daemon restarted cleanly with 16 commands registered and no crash notice | PASS |

Caveats and follow-ups:

- **Best-effort lock check:** the daemon lock-file check is best-effort under OS isolation;
  service/process detection covers a live daemon.
- **Fallback target configuration:** the owner-local fallback script's own OpenCode
  service/session configuration still targets the retired legacy local port and must be
  re-pointed to `4096` or retired before relying on fallback. Keep the primary daemon active
  meanwhile.

## Reboot smoke

After reboot, both system services were enabled and active, the owner bridge remained
inactive and disabled, and the health checks passed:

| Check | Observed | Status |
| --- | --- | --- |
| Owner health check (`scripts/health-check.py --mode cutover --skip-db`) | All 5 PASS: `opencode_service`, `ghost_linkd_service`, `bridge_service`, `single_poller`, `opencode_health` | PASS |
| Privileged health check (`scripts/health-check.py --mode cutover --skip-bridge --db /var/lib/ghostlink/ghost-link.db`) | All PASS: services, `opencode_health`, `db_readonly`, `db_schema` 10, `db_v10_tables`, `db_quick_check` ok, `db_clean_shutdown` consistent, `db_active_runs` 0, `db_outbox` pending/sending 0, `db_attachment_metadata` rows 7 / base64-data-URL 0 | PASS |
| First boot start | Start at 16:45:05 failed with Telegram request send error before network ready; systemd `Restart=on-failure` restarted 5 s later (`NRestarts=1`) | Note |
| Second start | Clean startup; registered 16 commands; lifecycle logged clean-shutdown startup with `restart_notices=0`; no crash notice | PASS |
| Journal and poll checks | Filtered journal afterwards had no WARN/ERROR/leaks (static lines only); poll batches `rejected=0`/`rate_limited=0` | PASS |

## Rollback readiness

| Check | Observed | Status |
| --- | --- | --- |
| Pre-v10 backup | Verified schema-9 pre-v10 backup exists read-only with `integrity_check`/`quick_check` ok | PASS |
| Procedure and tooling | Rollback procedure and health-check `--expected-schema 9` documented/tested | PASS |
| Destructive rollback rehearsal | **Not executed** in production (would discard post-backup data) | Not rehearsed |

## Limits and follow-ups

- **Operational issues #132/#133:** fallback safeguards (#132) and owner TUI wrapper routing to
  `4096` (#133, 28 mock routing checks and session-list verification) are recorded here; the
  accompanying docs-only report PR may close these operational issues once docs are merged.
- **P1.8 security gate pending:** final I1–I15 security gate with sanitized repo/host
  evidence has not been completed; do not claim cutover security closure.
- **P2.1–P2.3 pending:** `ProtectHome=read-only` symlink edge-case verification,
  `systemd-inhibit` honest-denial policy confirmation, and docs/health-check cleanup/retire
  of the guarded fallback remain future work.
- **Fallback legacy-target configuration:** re-point the owner-local fallback script's
  OpenCode target to `4096` or retire the fallback before relying on it; keep the primary
  daemon active meanwhile.
- **Best-effort lock check:** fallback lock-file checking is best-effort under OS isolation;
  live service/process detection is the effective guard.
- **Destructive rollback not rehearsed:** only backup verification, procedure, and
  `--expected-schema 9` tooling were verified; restoring the backup in production would
  discard post-backup data.
- **Voice remains disabled/postponed:** no `[voice]` configuration; no voice live gate.
- **Model and hardening unchanged:** model remains `opencode-go/deepseek-v4.1-flash`, no
  `--auto`, 10-rule OpenCode baseline and hardening unchanged; no full production-readiness
  claim.

## Related documents

- [Isolation and sandbox](../isolation.md) — OS users, unit hardening, provisioning, and repeat
  checks.
- [Operator runbook](../runbook.md) — cutover, health checks, fallback safeguards, and rollback.
- [Security model](../security.md) — invariants I1–I15 and threat controls.
- [Configuration](../configuration.md) — schema v10, config sections, and health-check options.
- [Roadmap](../roadmap.md) — phase status and remaining P1/P2 work.
- [ADR-0007: Single-poller architecture and TUI bridge absorption](../adr/0007-single-poller-and-bridge-absorption.md)
  — single-poller plan, fallback safeguards, and phased status.
- [Media albums and PDF deploy and live verification](2027-01-02-media-albums-pdf-live.md) —
  earlier P0.1 media deployment report.
