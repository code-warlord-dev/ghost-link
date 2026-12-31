# Hybrid read-only health check (2026-12-31)

Read-only verification of the hybrid GhostLink deployment using
[`scripts/health-check.py`](../../scripts/health-check.py) as the owner login user. No services were
started or stopped, no database was opened or modified, no credentials were read, no `sudo`/root
command was run, and no host configuration, installed unit, or Rust code changed.

## Command and read-only host output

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

## Coverage and limits

- Live read-only host checks (owner): `opencode.service` active+enabled, `ghost-linkd.service`
  disabled+inactive, owner local user bridge active, hybrid single-poller check (local bridge owns
  the bot; daemon inactive), and unauthenticated loopback `/api/info` returning HTTP 401 with a
  JSON object.
- Optional `--db` checks are covered by `tests/test_health_check.py` using temporary SQLite
  databases: schema version match/mismatch, `PRAGMA quick_check`, `clean_shutdown` consistency
  with daemon state (including `--skip-systemd` acceptance of 0/1), aggregate active-run and
  outbox pending/sending counts (WARN when non-zero), attachment metadata row counts across
  `inbox`/`pending_actions`/`queued_prompts`, failure on case-insensitive `%base64%`,
  `%data:image%`, or `%data:%` patterns, and safe failure for missing, unreadable, or corrupt
  databases without creating a database file.
- The host database check was **not** run live during this verification: the service-owned
  database is not readable by the owner login user, and this verification did not use `sudo` or
  root. The optional privileged check is documented in the
  [operator runbook](../runbook.md#read-only-hybrid-health-check) and can be run from a local
  console when needed:

```bash
sudo python3 scripts/health-check.py --skip-bridge \
  --db /var/lib/ghostlink/ghost-link.db
```

- SQLite is opened with `file:<path>?mode=ro` only; the script never starts/stops/restarts units,
  writes the database, runs `sudo`, or prints secrets, IDs, rows, content, response bodies, paths,
  or raw exception text. It is operational tooling only; no full production-readiness claim is
  made.
