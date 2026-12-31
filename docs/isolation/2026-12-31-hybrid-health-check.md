# Hybrid read-only health check (2026-12-31)

Read-only verification of the hybrid GhostLink deployment using
[`scripts/health-check.py`](../../scripts/health-check.py). Two checks were run: an owner-level
read-only check (services, bridge, OpenCode loopback health; no database) and a privileged read-only
database check from a local admin context. No services were started or stopped, no database was
written, no credentials were read, and no host configuration, installed unit, database content, or
Rust code changed. SQLite was opened only with `mode=ro`.

## Owner read-only host check

```bash
python3 scripts/health-check.py --skip-db
```

```text
[PASS] opencode_service: opencode.service active and enabled
[PASS] ghost_linkd_enabled: ghost-linkd.service disabled
[PASS] bridge_service: ghostlink-telegram-bridge.service active
[PASS] hybrid_pollers: local bridge active; ghost-linkd.service inactive
[PASS] opencode_health: loopback /api/info returned HTTP 401 JSON object
```

Exit code: `0` (5 passed, 0 warnings, 0 failures). The `--json` form was also run as the owner and
produced valid JSON with the same five checks (`ok: true`, `failures: 0`, `warnings: 0`). No
credentials, tokens, IDs, message content, response bodies, paths, or raw exception text appear in
the output.

## Privileged read-only database check

Run from a local admin context with the PR script and the read-only database path:

```bash
python3 scripts/health-check.py --skip-bridge --db /var/lib/ghostlink/ghost-link.db
```

```text
[PASS] opencode_service: opencode.service active and enabled
[PASS] ghost_linkd_enabled: ghost-linkd.service disabled
[SKIP] bridge_service: bridge check skipped
[SKIP] hybrid_pollers: bridge check skipped
[PASS] opencode_health: loopback /api/info returned HTTP 401 JSON object
[PASS] db_readonly: database opened read-only
[PASS] db_schema: schema version 9 matches expected
[PASS] db_quick_check: quick_check ok
[PASS] db_clean_shutdown: clean_shutdown consistent with ghost-linkd.service state
[PASS] db_active_runs: active runs: 0
[PASS] db_outbox: outbox pending/sending: 0
[PASS] db_attachment_metadata: attachment metadata rows: 1; base64/data URL patterns: 0
```

Exit code: `0` (10 passed, 0 warnings, 0 failures, 2 skipped). `bridge_service` and
`hybrid_pollers` were intentionally skipped with `--skip-bridge` for the local admin DB run; the
owner run above covers them. The live database check confirmed schema version 9, `PRAGMA
quick_check` ok, `clean_shutdown` consistent with the disabled/inactive daemon state, active runs
0, outbox pending/sending 0, and attachment metadata rows 1 with 0 base64/data URL patterns. Only
aggregate/static statuses and counts were printed; no IDs, rows, message content, credentials, or
paths appear in the output. SQLite was opened read-only (`mode=ro`); no database writes, service
changes, or host configuration changes were performed.

## Coverage and limits

- Live owner read-only checks: `opencode.service` active+enabled, `ghost-linkd.service`
  disabled+inactive, owner local user bridge active, hybrid single-poller check (local bridge owns
  the bot; daemon inactive), and unauthenticated loopback `/api/info` returning HTTP 401 with a
  JSON object.
- Live privileged read-only database check (local admin context, `mode=ro`): schema 9,
  `PRAGMA quick_check` ok, `clean_shutdown` consistent, aggregate active-run/outbox counts
  (0/0), and attachment metadata row count 1 with 0 base64/data URL patterns.
- Optional `--db` failure and edge cases are covered by `tests/test_health_check.py` using
  temporary SQLite databases: schema version match/mismatch, `PRAGMA quick_check`, `clean_shutdown`
  consistency with daemon state (including `--skip-systemd` acceptance of 0/1), aggregate active-run
  and outbox pending/sending counts (WARN when non-zero), attachment metadata row counts across
  `inbox`/`pending_actions`/`queued_prompts`, failure on case-insensitive `%base64%`,
  `%data:image%`, or `%data:%` patterns, and safe failure for missing, unreadable, or corrupt
  databases without creating a database file.
- SQLite is opened with `file:<path>?mode=ro` only; the script never starts/stops/restarts units,
  writes the database, or prints secrets, IDs, rows, content, response bodies, paths, or raw
  exception text. The privileged check was a read-only verification from a local admin context;
  it did not bypass or weaken hardening and did not change host state. It is operational tooling
  only; no full production-readiness claim is made.
