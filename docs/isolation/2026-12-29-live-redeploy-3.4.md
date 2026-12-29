# Live Phase 3.4 redeploy and startup smoke (2026-12-29)

- **Date:** 2026-12-29
- **Status:** live redeploy to main `33445d4` completed on the target host; SQLite migrated in
  place from schema v3 to v6; startup smoke passed against OpenCode 2.7.0 and the loopback mock
  provider. The temporary smoke stack was stopped afterwards and both units remain **disabled at
  boot**. This is not a full production-readiness or interactive verification claim.
- **Environment:** Linux x86_64 target host with systemd; separate OS users `ghostlink` (daemon)
  and `agent` (OpenCode); OpenCode 2.7.0 on `127.0.0.1:4096`; mock LLM provider on
  `127.0.0.1:14099`; trusted `[projects]` entry configured as `test-app`; the pre-existing
  unrelated OpenCode service on `127.0.0.1:49374` was left untouched.
- **Scope:** build/install of `ghost-linkd` from current `main`, systemd unit update and
  verification, root-only backups, configuration validation, in-place SQLite migration,
  daemon/OpenCode startup smoke, health and authentication checks, sanitized journal review,
  Telegram command-menu check, loopback listener check, state/credential permission check, and
  model-catalog warm-up probing.
- **Credentials/privacy:** no token, password, Basic auth header, allowlist/user ID, owner
  username, owner home path, or raw private chat content is recorded. Raw logs remain outside the
  repository; only sanitized evidence is summarized here. Pre-upgrade artifacts are kept in a
  root-only backup directory outside the repository.

## Deployed artifacts

| Item | Observed |
| --- | --- |
| Source commit | main `33445d4` (Phase 3.4b) |
| Release binary | `ghost-linkd` SHA256 `f7990f16663586330916580b26bbe2190ee485a39dcfe6e8a938768edfd779e3` |
| Installed binary | `/usr/local/bin/ghost-linkd`, `root:root`, mode `0755` |
| Backup | Previous binary, configuration, database, and unit files backed up under a root-only directory before replacement |
| Unit files | Current `deploy/systemd/ghost-linkd.service` and `deploy/systemd/opencode.service` installed under `/etc/systemd/system/`, `root:root`, mode `0644`; `opencode.service` sets `Environment=XDG_CONFIG_HOME=/etc` |
| Validation | `systemd-analyze verify` passed for both units; `ghost-linkd --check-config` passed as `ghostlink` |

## SQLite migration

The pre-upgrade database was schema v3. Starting the updated daemon migrated it in place to schema
v6; all pre-existing rows were preserved.

| Table or check | Pre-upgrade (v3) | Post-start (v6) |
| --- | --- | --- |
| `inbox` | 16 rows, all `done` | Preserved |
| `chat_state` | 1 row with a session | Preserved; `project_name` column present |
| `runs` | 6 rows (5 `done`, 1 `aborted`) | Preserved |
| `pending_actions` | 1 row (`busy_choice`, already consumed) | Preserved; `message_id` and permission/form columns present |
| `pending_forms` | Table absent | Table present, 0 rows |
| `queued_prompts` | 0 rows | 0 rows |
| Active runs | 0 | 0 |
| `PRAGMA quick_check` | `ok` | `ok` |

The new v4/v5/v6 columns and indexes are present (`chat_state.project_name`, `pending_actions`
message ID, permission, and form columns, plus the `pending_forms` table).

## Startup smoke

| Check | Observed | Status |
| --- | --- | --- |
| `opencode.service` | Active; OpenCode 2.7.0 ready | PASS |
| OpenCode authentication | `/api/info` without auth returned HTTP 401; Basic auth returned HTTP 200 JSON with version `2.7.0` | PASS |
| `ghost-linkd.service` | Active as `ghostlink`; stable MainPID for at least 10 seconds; `NRestarts=0`; `Result=success` | PASS |
| OS user separation | Daemon ran as `ghostlink`; OpenCode ran as `agent` | PASS |
| Sanitized startup journal | Expected startup markers present; 0 `WARN`/`ERROR` lines; no token, password, or Basic auth | PASS |
| Telegram command menu | `getMyCommands` included `start`, `help`, `projects`, `project`, `new`, `sessions`, `resume`, `models`, `model`, `status`, `cancel` | PASS |
| Listener scope | Ports `4096` and `14099` bound on loopback only | PASS |
| Unrelated service | Existing real OpenCode service on `127.0.0.1:49374` remained untouched | PASS |
| State/config/credential permissions | Ownership and modes unchanged | PASS |

## Model catalog cold-start behavior

- Immediately after a cold start, before any session existed, OpenCode
  `GET /api/model?types=chat` (and the location-scoped variant) returned 0 models.
- Creating a session triggers provider catalog warm-up. After roughly 0.5–1.2 seconds in tests,
  the catalog returned 10 enabled chat models, including `mockmock/mock-model` and the OpenCode
  free models.
- The temporary smoke session was deleted afterwards.
- Known behavior/limitation: on a fresh OpenCode with no session activity, `/models` can return an
  empty catalog until the first session or provider warm-up. This is OpenCode-side behavior to
  account for during cold-start live checks; no daemon or API change was made in this
  documentation PR.

## Findings and production-readiness notes

- **Temporary stack stopped:** after the smoke the mock OpenCode/`ghost-linkd` stack was stopped;
  no persistent live daemon was left running, and both units remain disabled at boot.
- **Interactive owner-driven live Telegram smoke remains pending:** permission confirmations
  (Once/Always/Deny, Always preview, TTL, sibling clearing), forms/questions (option buttons, free
  text, multi-field, Cancel, TTL), work context (`/projects`/`/project`,
  `/sessions`/`/resume`), and models (`/models`/`/model`, `/status` model line) still require a
  coordinated Telegram window or a separate test token.
- **Mock provider remains configured:** `/etc/opencode/opencode.json` still contains the
  test-only mock provider. Replace it with a real trusted provider while preserving the 10-rule
  permission baseline unchanged before production use.
- **Credentials/rotation and unit enablement remain open decisions:** decide whether to keep or
  rotate the test bot token and OpenCode password (root-only; never print or commit them) and
  whether to enable `ghost-linkd.service` and `opencode.service` at boot.
- **No full production-readiness claim:** this run verified deployment, migration,
  startup/health, command-menu registration, and model catalog warm-up only. Native Stop (Phase
  3.3), streaming/outbox/Phase 4, and Issue #33 (image attachments) remain outside this redeploy.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, provisioning, and repeat checks.
- [Target-host Gate G1 verification](2026-12-29-target-host-verification.md) — Phase 1.2
  isolation evidence and Phase 1.3 live Telegram run.
- [Roadmap](../roadmap.md) — Phase 3.4 status and next phases.
- [Security model](../security.md) — invariants, threat controls, and deployment checklist.
- [Secrets and credentials](../secrets.md) — credential layout, delivery, and rotation.
